//! RFC 6455 WebSocket 自研实现：握手校验、帧编解码、分片重组与上限控制
//! Self-written RFC 6455 WebSocket implementation: handshake validation, frame codec, fragment reassembly and limit enforcement

use std::io::{self, Read, Write};
use std::sync::Arc;

use crate::budget::InflightBudget;
use crate::error::{ConnectError, io_error};
use crate::http::{RequestHead, ResponseHead};

/// RFC 6455 规定的握手 GUID
/// Handshake GUID defined by RFC 6455
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// WebSocket 消息分片数量上限，超过后按协议违规处理
/// Limit on WebSocket message fragments; exceeding it is treated as a protocol violation
const MAX_FRAGMENTS: usize = 65_536;

/// Base64 字母表
/// Base64 alphabet
const BASE64_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// WebSocket 帧操作码常量
/// WebSocket frame opcode constants
pub(crate) mod opcode {
    /// 继续帧
    /// Continuation frame
    pub(crate) const CONTINUATION: u8 = 0x0;
    /// 文本帧
    /// Text frame
    pub(crate) const TEXT: u8 = 0x1;
    /// 二进制帧
    /// Binary frame
    pub(crate) const BINARY: u8 = 0x2;
    /// 关闭帧
    /// Close frame
    pub(crate) const CLOSE: u8 = 0x8;
    /// Ping 帧
    /// Ping frame
    pub(crate) const PING: u8 = 0x9;
    /// Pong 帧
    /// Pong frame
    pub(crate) const PONG: u8 = 0xA;
}

/// WebSocket 读写与握手错误
/// WebSocket read, write and handshake errors
#[derive(Debug)]
pub(crate) enum WsError {
    /// 对端关闭连接或帧不完整
    /// Peer closed the connection or a frame ended early
    Eof,
    /// 底层 I/O 错误
    /// Underlying I/O error
    Io(io::Error),
    /// 协议违规，参数为静态说明
    /// Protocol violation with a static description
    Protocol(&'static str),
    /// 文本或二进制消息不是合法 UTF-8
    /// A text or binary message is not valid UTF-8
    InvalidUtf8,
    /// 收到二进制数据帧；业务只使用文本消息，按不支持的数据类型处理
    /// A binary data frame was received; the business protocol only uses text messages, so it is treated as an unsupported data type
    BinaryNotSupported,
    /// 声明长度或重组后的消息超过上限
    /// Declared length or reassembled message exceeds the limit
    TooLarge,
    /// 占用全局在途预算失败
    /// Reserving the global in-flight budget failed
    OverBudget,
    /// 系统随机源失败
    /// System random source failed
    Random,
}

impl WsError {
    /// 把 WebSocket 错误转换为对外的连接错误，只保留静态说明
    /// Convert a WebSocket error into a public connection error with static descriptions only
    pub(crate) fn into_connect_error(self, context: &'static str) -> ConnectError {
        match self {
            WsError::Eof => ConnectError::Io("connection closed by peer"),
            WsError::Io(error) => io_error(&error, context),
            WsError::Protocol(reason) => ConnectError::Protocol(reason),
            WsError::InvalidUtf8 => ConnectError::Protocol("invalid utf8 in a websocket message"),
            WsError::BinaryNotSupported => {
                ConnectError::Protocol("binary websocket messages are not supported")
            }
            WsError::TooLarge => ConnectError::MessageTooLarge,
            WsError::OverBudget => {
                ConnectError::Protocol("websocket message exceeds the in-flight budget")
            }
            WsError::Random => ConnectError::Io("secure random source failed"),
        }
    }
}

/// 服务端握手校验失败的原因
/// Reasons server handshake validation can fail
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ServerHandshakeError {
    /// 握手报文缺少必需头部或格式非法
    /// Handshake request misses a required header or is malformed
    BadRequest,
    /// 仅支持 WebSocket 版本 13
    /// Only WebSocket version 13 is supported
    VersionUnsupported,
}

/// 计算 Sec-WebSocket-Key 对应的 Sec-WebSocket-Accept 值
/// Compute the Sec-WebSocket-Accept value for a Sec-WebSocket-Key
pub(crate) fn accept_key_for(client_key: &str) -> String {
    let mut input = Vec::with_capacity(client_key.len() + WS_GUID.len());
    input.extend_from_slice(client_key.as_bytes());
    input.extend_from_slice(WS_GUID.as_bytes());
    base64_encode(&sha1(&input))
}

/// 生成 16 字节随机数并编码为客户端握手用的 Sec-WebSocket-Key
/// Generate 16 random bytes and encode them as the Sec-WebSocket-Key for a client handshake
pub(crate) fn generate_client_key() -> Result<String, ConnectError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| ConnectError::Io("secure random source failed"))?;
    Ok(base64_encode(&bytes))
}

/// 写出客户端 WebSocket 握手请求
/// Write a client WebSocket handshake request
pub(crate) fn write_client_handshake<W: Write>(
    writer: &mut W,
    host: &str,
    path: &str,
    key: &str,
) -> io::Result<()> {
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    writer.write_all(request.as_bytes())?;
    writer.flush()
}

/// 写出服务端 101 握手响应
/// Write the server 101 handshake response
pub(crate) fn write_server_handshake<W: Write>(
    writer: &mut W,
    accept: &str,
) -> Result<(), WsError> {
    let response = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    writer.write_all(response.as_bytes()).map_err(WsError::Io)?;
    writer.flush().map_err(WsError::Io)
}

/// 校验客户端握手请求，成功时返回写回响应所需的 Sec-WebSocket-Accept 值
/// Validate a client handshake request, returning the Sec-WebSocket-Accept value needed for the response on success
pub(crate) fn server_handshake_accept(
    request: &RequestHead,
) -> Result<String, ServerHandshakeError> {
    if request.method != "GET" {
        return Err(ServerHandshakeError::BadRequest);
    }
    if request.headers.count("host") != 1 {
        return Err(ServerHandshakeError::BadRequest);
    }
    if !request.headers.contains_token("upgrade", "websocket") {
        return Err(ServerHandshakeError::BadRequest);
    }
    if !request.headers.contains_token("connection", "upgrade") {
        return Err(ServerHandshakeError::BadRequest);
    }
    if request.headers.count("sec-websocket-version") != 1 {
        return Err(ServerHandshakeError::BadRequest);
    }
    match request.headers.first("sec-websocket-version") {
        Some("13") => {}
        _ => return Err(ServerHandshakeError::VersionUnsupported),
    }
    if request.headers.count("sec-websocket-key") != 1 {
        return Err(ServerHandshakeError::BadRequest);
    }
    let key = request.headers.first("sec-websocket-key").unwrap_or("");
    if key.len() > 64 {
        return Err(ServerHandshakeError::BadRequest);
    }
    let decoded = base64_decode(key).ok_or(ServerHandshakeError::BadRequest)?;
    if decoded.len() != 16 {
        return Err(ServerHandshakeError::BadRequest);
    }
    if base64_encode(&decoded) != key {
        return Err(ServerHandshakeError::BadRequest);
    }
    Ok(accept_key_for(key))
}

/// 校验服务端握手响应，包括 101 状态、升级头与 Sec-WebSocket-Accept 值
/// Validate a server handshake response, including the 101 status, upgrade headers and Sec-WebSocket-Accept value
pub(crate) fn validate_server_handshake(
    response: &ResponseHead,
    expected_accept: &str,
) -> Result<(), ConnectError> {
    if response.status != 101 {
        return Err(ConnectError::Protocol("websocket handshake was rejected"));
    }
    if !response.headers.contains_token("upgrade", "websocket") {
        return Err(ConnectError::Protocol(
            "websocket handshake is missing the upgrade header",
        ));
    }
    if !response.headers.contains_token("connection", "upgrade") {
        return Err(ConnectError::Protocol(
            "websocket handshake is missing the connection upgrade token",
        ));
    }
    if response.headers.count("sec-websocket-accept") != 1 {
        return Err(ConnectError::Protocol(
            "websocket handshake has an invalid accept header",
        ));
    }
    match response.headers.first("sec-websocket-accept") {
        Some(accept) if accept == expected_accept => Ok(()),
        _ => Err(ConnectError::Protocol(
            "websocket handshake accept value does not match",
        )),
    }
}

/// WebSocket 帧头解析结果
/// Parsed WebSocket frame header
#[derive(Debug, Clone, Copy)]
pub(crate) struct WsFrameHeader {
    pub(crate) fin: bool,
    pub(crate) opcode: u8,
    pub(crate) masked: bool,
    pub(crate) payload_len: usize,
}

/// 读取并校验 WebSocket 帧头（含扩展长度），数据帧声明长度超过 max_payload 时在读取正文前拒绝
/// Read and validate a WebSocket frame header (including extended length); data frame declarations above max_payload are rejected before reading the body
pub(crate) fn read_ws_frame_header<R: Read>(
    reader: &mut R,
    expect_masked: bool,
    max_payload: usize,
) -> Result<WsFrameHeader, WsError> {
    let mut header = [0u8; 2];
    read_exact_ws(reader, &mut header)?;
    let fin = header[0] & 0x80 != 0;
    if header[0] & 0x70 != 0 {
        return Err(WsError::Protocol("reserved bits are set"));
    }
    let opcode = header[0] & 0x0f;
    let is_control = matches!(opcode, opcode::CLOSE | opcode::PING | opcode::PONG);
    if !matches!(
        opcode,
        opcode::CONTINUATION
            | opcode::TEXT
            | opcode::BINARY
            | opcode::CLOSE
            | opcode::PING
            | opcode::PONG
    ) {
        return Err(WsError::Protocol("reserved opcode"));
    }
    let masked = header[1] & 0x80 != 0;
    let length_code = header[1] & 0x7f;
    if masked != expect_masked {
        return Err(WsError::Protocol("invalid masking"));
    }
    if is_control {
        if !fin {
            return Err(WsError::Protocol("fragmented control frame"));
        }
        if length_code > 125 {
            return Err(WsError::Protocol("control frame payload is too large"));
        }
    }
    let payload_len: u64 = match length_code {
        0..=125 => u64::from(length_code),
        126 => {
            let mut extended = [0u8; 2];
            read_exact_ws(reader, &mut extended)?;
            let length = u64::from(u16::from_be_bytes(extended));
            if length < 126 {
                return Err(WsError::Protocol("non-minimal payload length"));
            }
            length
        }
        _ => {
            let mut extended = [0u8; 8];
            read_exact_ws(reader, &mut extended)?;
            let length = u64::from_be_bytes(extended);
            if length & 0x8000_0000_0000_0000 != 0 {
                return Err(WsError::Protocol("invalid 64-bit payload length"));
            }
            if length < 65_536 {
                return Err(WsError::Protocol("non-minimal payload length"));
            }
            length
        }
    };
    if !is_control && payload_len > max_payload as u64 {
        return Err(WsError::TooLarge);
    }
    let payload_len = usize::try_from(payload_len).map_err(|_| WsError::TooLarge)?;
    Ok(WsFrameHeader {
        fin,
        opcode,
        masked,
        payload_len,
    })
}

/// 读取帧头声明的掩码键与帧体，掩码帧按掩码键还原
/// Read the mask key and payload declared by a frame header; masked frames are unmasked with the key
pub(crate) fn read_ws_frame_payload<R: Read>(
    reader: &mut R,
    header: &WsFrameHeader,
) -> Result<Vec<u8>, WsError> {
    let mask = if header.masked {
        let mut key = [0u8; 4];
        read_exact_ws(reader, &mut key)?;
        Some(key)
    } else {
        None
    };
    let mut payload = vec![0u8; header.payload_len];
    if header.payload_len > 0 {
        read_exact_ws(reader, &mut payload)?;
    }
    if let Some(key) = mask {
        for (index, byte) in payload.iter_mut().enumerate() {
            *byte ^= key[index % 4];
        }
    }
    Ok(payload)
}

/// 读取一帧完整帧，供测试与帧级断言使用
/// Read one complete frame, used by tests and frame-level assertions
#[cfg(test)]
pub(crate) fn read_ws_frame<R: Read>(
    reader: &mut R,
    expect_masked: bool,
    max_payload: usize,
) -> Result<(WsFrameHeader, Vec<u8>), WsError> {
    let header = read_ws_frame_header(reader, expect_masked, max_payload)?;
    let payload = read_ws_frame_payload(reader, &header)?;
    Ok((header, payload))
}

/// 写出一帧 WebSocket 帧，客户端方向必须掩码且每次生成新的随机掩码键
/// Write one WebSocket frame; the client direction is masked and every frame gets a fresh random mask key
pub(crate) fn write_ws_frame<W: Write>(
    writer: &mut W,
    fin: bool,
    opcode: u8,
    payload: &[u8],
    mask: bool,
) -> Result<(), WsError> {
    let mut header = [0u8; 14];
    header[0] = if fin { 0x80 } else { 0 } | (opcode & 0x0f);
    let mask_bit = if mask { 0x80 } else { 0 };
    let mut header_len = 2;
    if payload.len() < 126 {
        header[1] = mask_bit | payload.len() as u8;
    } else if payload.len() <= 0xffff {
        header[1] = mask_bit | 126;
        header[2..4].copy_from_slice(&(payload.len() as u16).to_be_bytes());
        header_len = 4;
    } else {
        header[1] = mask_bit | 127;
        header[2..10].copy_from_slice(&(payload.len() as u64).to_be_bytes());
        header_len = 10;
    }
    if mask {
        let mut key = [0u8; 4];
        getrandom::fill(&mut key).map_err(|_| WsError::Random)?;
        header[header_len..header_len + 4].copy_from_slice(&key);
        header_len += 4;
        writer
            .write_all(&header[..header_len])
            .map_err(WsError::Io)?;
        let mut chunk = [0u8; 4096];
        let mut offset = 0;
        while offset < payload.len() {
            let take = (payload.len() - offset).min(chunk.len());
            for (index, byte) in payload[offset..offset + take].iter().enumerate() {
                chunk[index] = byte ^ key[(offset + index) % 4];
            }
            writer.write_all(&chunk[..take]).map_err(WsError::Io)?;
            offset += take;
        }
    } else {
        writer
            .write_all(&header[..header_len])
            .map_err(WsError::Io)?;
        writer.write_all(payload).map_err(WsError::Io)?;
    }
    writer.flush().map_err(WsError::Io)
}

/// 一条完整的 WebSocket 消息或控制帧
/// One complete WebSocket message or control frame
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum WsMessage {
    /// 完整文本消息
    /// Complete text message
    Text(Vec<u8>),
    /// Ping 负载
    /// Ping payload
    Ping(Vec<u8>),
    /// Pong 负载
    /// Pong payload
    Pong(Vec<u8>),
    /// 已校验的 Close 负载
    /// Validated Close payload
    Close(Vec<u8>),
}

/// 分片重组状态
/// Fragment reassembly state
struct FragmentState {
    buffer: Vec<u8>,
    guard: Option<crate::budget::InflightGuard>,
    frames: usize,
}

/// 逐条读取 WebSocket 消息并按上限重组分片，控制帧可穿插在分片之间
/// Read WebSocket messages one at a time and reassemble fragments within the limit; control frames may interleave between fragments
pub(crate) struct WsMessageReader {
    max_message_bytes: usize,
    fragmented: Option<FragmentState>,
}

impl WsMessageReader {
    /// 创建消息读取器，max_message_bytes 为单条完整消息的上限
    /// Create a message reader; max_message_bytes is the limit for one complete message
    pub(crate) fn new(max_message_bytes: usize) -> Self {
        Self {
            max_message_bytes,
            fragmented: None,
        }
    }

    /// 判断是否已开始读取一条分片消息但尚未读完；控制帧穿插返回后仍为 true
    /// Tell whether a fragmented message has started but not finished; stays true after an interleaved control frame returns
    pub(crate) fn is_message_in_progress(&self) -> bool {
        self.fragmented.is_some()
    }

    /// 读取下一条完整消息或控制帧，并返回消息的预算守卫；数据消息的守卫由调用方持有到处理结束，控制帧的守卫已释放
    /// Read the next complete message or control frame and return the message budget guard; data message guards stay with the caller until processing ends, while control frame guards are already released
    pub(crate) fn read_message<R: Read>(
        &mut self,
        reader: &mut R,
        expect_masked: bool,
        budget: Option<&Arc<InflightBudget>>,
    ) -> Result<(WsMessage, Option<crate::budget::InflightGuard>), WsError> {
        loop {
            let frame_limit = match &self.fragmented {
                Some(state) => self.max_message_bytes.saturating_sub(state.buffer.len()),
                None => self.max_message_bytes,
            };
            let header = read_ws_frame_header(reader, expect_masked, frame_limit)?;
            match header.opcode {
                opcode::PING | opcode::PONG | opcode::CLOSE => {
                    let guard = reserve_for_message(budget, header.payload_len)?;
                    let payload = read_ws_frame_payload(reader, &header)?;
                    drop(guard);
                    match header.opcode {
                        opcode::PING => return Ok((WsMessage::Ping(payload), None)),
                        opcode::PONG => return Ok((WsMessage::Pong(payload), None)),
                        _ => {
                            validate_close_payload(&payload)?;
                            return Ok((WsMessage::Close(payload), None));
                        }
                    }
                }
                opcode::BINARY => return Err(WsError::BinaryNotSupported),
                opcode::TEXT => {
                    if self.fragmented.is_some() {
                        return Err(WsError::Protocol(
                            "new data frame during a fragmented message",
                        ));
                    }
                    let guard = reserve_for_message(budget, header.payload_len)?;
                    let payload = read_ws_frame_payload(reader, &header)?;
                    if header.fin {
                        validate_utf8(&payload)?;
                        return Ok((WsMessage::Text(payload), guard));
                    }
                    self.fragmented = Some(FragmentState {
                        buffer: payload,
                        guard,
                        frames: 1,
                    });
                }
                opcode::CONTINUATION => {
                    let Some(state) = self.fragmented.as_mut() else {
                        return Err(WsError::Protocol(
                            "continuation frame without a started message",
                        ));
                    };
                    if state.frames >= MAX_FRAGMENTS {
                        return Err(WsError::Protocol("too many fragments"));
                    }
                    let extra_reservation = header
                        .payload_len
                        .checked_mul(2)
                        .ok_or(WsError::OverBudget)?;
                    if let Some(guard) = state.guard.as_mut()
                        && !guard.grow(extra_reservation)
                    {
                        return Err(WsError::OverBudget);
                    }
                    let payload = read_ws_frame_payload(reader, &header)?;
                    state.buffer.extend_from_slice(&payload);
                    state.frames += 1;
                    if header.fin {
                        let Some(state) = self.fragmented.take() else {
                            return Err(WsError::Protocol("missing fragmented message state"));
                        };
                        validate_utf8(&state.buffer)?;
                        return Ok((WsMessage::Text(state.buffer), state.guard));
                    }
                }
                _ => return Err(WsError::Protocol("reserved opcode")),
            }
        }
    }
}

/// 按声明长度计算预留量并占用在途预算，未提供预算时返回 None
/// Compute the reservation from the declared length and reserve in-flight budget, returning None when no budget is supplied
fn reserve_for_message(
    budget: Option<&Arc<InflightBudget>>,
    declared_len: usize,
) -> Result<Option<crate::budget::InflightGuard>, WsError> {
    match budget {
        Some(budget) => {
            let bytes = InflightBudget::reservation_for(declared_len).ok_or(WsError::OverBudget)?;
            budget
                .try_reserve(bytes)
                .map(Some)
                .ok_or(WsError::OverBudget)
        }
        None => Ok(None),
    }
}

/// 校验完整文本或二进制消息为合法 UTF-8
/// Validate that a complete text or binary message is valid UTF-8
fn validate_utf8(payload: &[u8]) -> Result<(), WsError> {
    std::str::from_utf8(payload)
        .map(|_| ())
        .map_err(|_| WsError::InvalidUtf8)
}

/// 判断关闭状态码是否允许出现在 Close 帧中
/// Check whether a close status code is allowed in a Close frame
fn valid_close_code(code: u16) -> bool {
    matches!(code, 1000..=1003 | 1007..=1014 | 3000..=4999)
}

/// 校验 Close 帧负载：长度不为 1，状态码合法，原因文本为合法 UTF-8
/// Validate a Close frame payload: length is not 1, the status code is allowed and the reason text is valid UTF-8
fn validate_close_payload(payload: &[u8]) -> Result<(), WsError> {
    match payload.len() {
        0 => Ok(()),
        1 => Err(WsError::Protocol(
            "close frame payload has an invalid length",
        )),
        _ => {
            let code = u16::from_be_bytes([payload[0], payload[1]]);
            if !valid_close_code(code) {
                return Err(WsError::Protocol(
                    "close frame carries an invalid status code",
                ));
            }
            std::str::from_utf8(&payload[2..])
                .map(|_| ())
                .map_err(|_| WsError::InvalidUtf8)
        }
    }
}

/// 构造两字节 Close 负载
/// Build a two-byte Close payload
pub(crate) fn close_payload(code: u16) -> [u8; 2] {
    code.to_be_bytes()
}

/// 尽力发送一条带状态码的 Close 帧，写失败被忽略
/// Best-effort send of a Close frame with a status code; write failures are ignored
pub(crate) fn send_close<W: Write>(writer: &mut W, code: u16, mask: bool) {
    let payload = close_payload(code);
    let _ = write_ws_frame(writer, true, opcode::CLOSE, &payload, mask);
}

/// 读取精确长度的字节，对端提前关闭映射为 Eof
/// Read exactly the requested bytes, mapping early peer closure to Eof
fn read_exact_ws<R: Read>(reader: &mut R, buffer: &mut [u8]) -> Result<(), WsError> {
    match reader.read_exact(buffer) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Err(WsError::Eof),
        Err(error) => Err(WsError::Io(error)),
    }
}

/// 自研 SHA-1（RFC 3174），用于 Sec-WebSocket-Accept 计算
/// Self-written SHA-1 (RFC 3174), used for Sec-WebSocket-Accept computation
pub(crate) fn sha1(data: &[u8]) -> [u8; 20] {
    let mut state: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    for block in message.as_chunks::<64>().0 {
        let mut words = [0u32; 80];
        for (index, word) in block.as_chunks::<4>().0.iter().enumerate() {
            words[index] = u32::from_be_bytes(*word);
        }
        for index in 16..80 {
            words[index] =
                (words[index - 3] ^ words[index - 8] ^ words[index - 14] ^ words[index - 16])
                    .rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) =
            (state[0], state[1], state[2], state[3], state[4]);
        for (index, &word) in words.iter().enumerate() {
            let (function, constant) = match index {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(function)
                .wrapping_add(e)
                .wrapping_add(constant)
                .wrapping_add(word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
    }
    let mut digest = [0u8; 20];
    for (index, word) in state.iter().enumerate() {
        digest[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    digest
}

/// 自研标准 Base64 编码（带填充）
/// Self-written standard Base64 encoding with padding
pub(crate) fn base64_encode(data: &[u8]) -> String {
    let mut output = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let first = u32::from(chunk[0]);
        let second = chunk.get(1).map(|byte| u32::from(*byte)).unwrap_or(0);
        let third = chunk.get(2).map(|byte| u32::from(*byte)).unwrap_or(0);
        let combined = (first << 16) | (second << 8) | third;
        output.push(BASE64_ALPHABET[((combined >> 18) & 0x3f) as usize] as char);
        output.push(BASE64_ALPHABET[((combined >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            output.push(BASE64_ALPHABET[((combined >> 6) & 0x3f) as usize] as char);
        } else {
            output.push('=');
        }
        if chunk.len() > 2 {
            output.push(BASE64_ALPHABET[(combined & 0x3f) as usize] as char);
        } else {
            output.push('=');
        }
    }
    output
}

/// 单个 Base64 字符的 6 位值
/// 6-bit value of one Base64 character
fn base64_value(byte: u8) -> Option<u32> {
    match byte {
        b'A'..=b'Z' => Some(u32::from(byte - b'A')),
        b'a'..=b'z' => Some(u32::from(byte - b'a') + 26),
        b'0'..=b'9' => Some(u32::from(byte - b'0') + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// 自研严格 Base64 解码，拒绝非规范填充与末尾非零填充位，失败返回 None
/// Self-written strict Base64 decoding, rejecting non-canonical padding and non-zero trailing bits, returning None on failure
pub(crate) fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let bytes = input.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let chunk_count = bytes.len() / 4;
    let mut output = Vec::with_capacity(chunk_count * 3);
    for (chunk_index, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
        let is_last = chunk_index + 1 == chunk_count;
        let mut values = [0u32; 4];
        let mut padding = 0usize;
        for (index, &byte) in chunk.iter().enumerate() {
            if byte == b'=' {
                if !is_last || index < 2 {
                    return None;
                }
                padding += 1;
                values[index] = 0;
            } else {
                if padding > 0 {
                    return None;
                }
                values[index] = base64_value(byte)?;
            }
        }
        if padding == 1 && values[2] & 0x03 != 0 {
            return None;
        }
        if padding == 2 && values[1] & 0x0f != 0 {
            return None;
        }
        let combined = (values[0] << 18) | (values[1] << 12) | (values[2] << 6) | values[3];
        output.push(((combined >> 16) & 0xff) as u8);
        if padding < 2 {
            output.push(((combined >> 8) & 0xff) as u8);
        }
        if padding < 1 {
            output.push((combined & 0xff) as u8);
        }
    }
    Some(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_matches_standard_vectors() {
        assert_eq!(hex(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(
            hex(&sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            hex(&sha1(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
        assert_eq!(
            hex(&sha1(b"The quick brown fox jumps over the lazy dog")),
            "2fd4e1c67a2d28fced849ee1bb76e7391b93eb12"
        );
    }

    #[test]
    fn base64_matches_standard_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foob"), "Zm9vYg==");
        assert_eq!(base64_encode(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_decode("Zm9vYmFy").expect("decode"), b"foobar");
        assert_eq!(base64_decode("Zg==").expect("decode"), b"f");
        assert_eq!(base64_decode("").expect("decode empty"), b"");
    }

    #[test]
    fn base64_rejects_malformed_input() {
        for case in [
            "Zg",
            "Zg=",
            "Z===",
            "=Zg=",
            "Zg==Zg==",
            "Zg=A",
            "Zz==",
            "Zm9=",
            "****",
            "Zm9vYmFy\n",
        ] {
            assert!(
                base64_decode(case).is_none(),
                "expected rejection for {case:?}"
            );
        }
    }

    #[test]
    fn accept_key_matches_rfc6455_example() {
        assert_eq!(
            accept_key_for("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn frames_roundtrip_with_mask_and_without() {
        let mut wire = Vec::new();
        write_ws_frame(&mut wire, true, opcode::TEXT, b"example", true)
            .expect("write masked frame");
        let (header, payload) =
            read_ws_frame(&mut wire.as_slice(), true, 64).expect("read masked frame");
        assert!(header.masked);
        assert!(header.fin);
        assert_eq!(header.opcode, opcode::TEXT);
        assert_eq!(payload, b"example");

        let mut wire = Vec::new();
        write_ws_frame(&mut wire, false, opcode::BINARY, &[0u8; 300], false)
            .expect("write unmasked frame");
        let (header, payload) =
            read_ws_frame(&mut wire.as_slice(), false, 1024).expect("read unmasked frame");
        assert!(!header.masked);
        assert!(!header.fin);
        assert_eq!(header.opcode, opcode::BINARY);
        assert_eq!(payload.len(), 300);
    }

    #[test]
    fn frame_length_encodings_roundtrip() {
        for length in [0usize, 125, 126, 65535, 65536, 70_000] {
            let payload = vec![0x5a; length];
            let mut wire = Vec::new();
            write_ws_frame(&mut wire, true, opcode::BINARY, &payload, true).expect("write frame");
            let (_, decoded) =
                read_ws_frame(&mut wire.as_slice(), true, 100_000).expect("read frame");
            assert_eq!(decoded, payload);
        }
    }

    #[test]
    fn rejects_invalid_mask_reserved_bits_opcode_and_control_rules() {
        // 设置 RSV1 位
        // RSV1 set
        let mut wire = vec![0xC1, 0x80, 0, 0, 0, 0];
        assert!(matches!(
            read_ws_frame(&mut wire.as_slice(), true, 64),
            Err(WsError::Protocol("reserved bits are set"))
        ));
        wire[0] = 0x81;
        // 需要掩码的帧却没有设置掩码位
        // Unmasked frame where masking is expected
        wire[1] = 0x00;
        assert!(matches!(
            read_ws_frame(&mut wire.as_slice(), true, 64),
            Err(WsError::Protocol("invalid masking"))
        ));
        let wire = vec![0x81, 0x80, 0, 0, 0, 0];
        assert!(matches!(
            read_ws_frame(&mut wire.as_slice(), false, 64),
            Err(WsError::Protocol("invalid masking"))
        ));
        let wire = vec![0x83, 0x80, 0, 0, 0, 0];
        assert!(matches!(
            read_ws_frame(&mut wire.as_slice(), true, 64),
            Err(WsError::Protocol("reserved opcode"))
        ));
        let wire = vec![0x09, 0x80, 0, 0, 0, 0];
        assert!(matches!(
            read_ws_frame(&mut wire.as_slice(), true, 64),
            Err(WsError::Protocol("fragmented control frame"))
        ));
        let wire = vec![0x89, 0x80 | 126, 0, 126, 0, 0, 0, 0];
        assert!(matches!(
            read_ws_frame(&mut wire.as_slice(), true, 64),
            Err(WsError::Protocol("control frame payload is too large"))
        ));
    }

    #[test]
    fn rejects_non_minimal_and_oversized_lengths() {
        let wire = vec![0x82, 0x80 | 126, 0, 125, 0, 0, 0, 0];
        assert!(matches!(
            read_ws_frame(&mut wire.as_slice(), true, 64),
            Err(WsError::Protocol("non-minimal payload length"))
        ));
        let wire = vec![0x82, 0x80 | 126, 0, 126, 0, 0, 0, 0];
        assert!(matches!(
            read_ws_frame(&mut wire.as_slice(), true, 125),
            Err(WsError::TooLarge)
        ));
        let wire = vec![0x82, 0x80 | 127, 0x80, 0, 0, 0, 0, 0, 0, 0];
        assert!(matches!(
            read_ws_frame(&mut wire.as_slice(), true, usize::MAX / 2),
            Err(WsError::Protocol("invalid 64-bit payload length"))
        ));
        let wire = vec![0x82, 0x80 | 127, 0, 0, 0, 0, 0, 0, 0, 100];
        assert!(matches!(
            read_ws_frame(&mut wire.as_slice(), true, usize::MAX / 2),
            Err(WsError::Protocol("non-minimal payload length"))
        ));
    }

    #[test]
    fn message_reader_reassembles_fragments_with_interleaved_ping() {
        let mut wire = Vec::new();
        let json = br#"{"type":"auth","agent_id":"example-agent-01","token":"example-token"}"#;
        let split = 10;
        write_ws_frame(&mut wire, false, opcode::TEXT, &json[..split], true)
            .expect("first fragment");
        write_ws_frame(&mut wire, true, opcode::PING, b"example-ping", true).expect("ping frame");
        write_ws_frame(&mut wire, true, opcode::CONTINUATION, &json[split..], true)
            .expect("final fragment");
        let mut reader = WsMessageReader::new(1024);
        let mut input = wire.as_slice();
        let (ping, ping_guard) = reader
            .read_message(&mut input, true, None)
            .expect("read ping");
        assert_eq!(ping, WsMessage::Ping(b"example-ping".to_vec()));
        assert!(ping_guard.is_none());
        let (text, text_guard) = reader
            .read_message(&mut input, true, None)
            .expect("read text");
        assert_eq!(text, WsMessage::Text(json.to_vec()));
        assert!(text_guard.is_none());
    }

    #[test]
    fn message_reader_rejects_invalid_fragmentation_and_utf8() {
        let mut wire = Vec::new();
        write_ws_frame(&mut wire, true, opcode::CONTINUATION, b"{}", true)
            .expect("unexpected continuation");
        let mut reader = WsMessageReader::new(1024);
        assert!(matches!(
            reader.read_message(&mut wire.as_slice(), true, None),
            Err(WsError::Protocol(
                "continuation frame without a started message"
            ))
        ));

        let mut wire = Vec::new();
        write_ws_frame(&mut wire, false, opcode::TEXT, b"a", true).expect("open fragment");
        write_ws_frame(&mut wire, true, opcode::TEXT, b"b", true).expect("nested data frame");
        let mut reader = WsMessageReader::new(1024);
        assert!(matches!(
            reader.read_message(&mut wire.as_slice(), true, None),
            Err(WsError::Protocol(
                "new data frame during a fragmented message"
            ))
        ));

        let mut wire = Vec::new();
        write_ws_frame(&mut wire, false, opcode::TEXT, b"a", true).expect("open fragment");
        write_ws_frame(&mut wire, true, opcode::PING, b"p", true).expect("ping");
        let mut reader = WsMessageReader::new(1024);
        let mut input = wire.as_slice();
        assert!(matches!(
            reader.read_message(&mut input, true, None),
            Ok((WsMessage::Ping(_), _))
        ));
        assert!(matches!(
            reader.read_message(&mut input, true, None),
            Err(WsError::Eof)
        ));

        let mut wire = Vec::new();
        write_ws_frame(&mut wire, true, opcode::TEXT, &[0xff, 0xfe], true).expect("invalid utf8");
        let mut reader = WsMessageReader::new(4096);
        assert!(matches!(
            reader.read_message(&mut wire.as_slice(), true, None),
            Err(WsError::InvalidUtf8)
        ));
    }

    #[test]
    fn message_reader_enforces_total_message_limit() {
        let mut wire = Vec::new();
        write_ws_frame(&mut wire, false, opcode::TEXT, &vec![b'a'; 600], false)
            .expect("first fragment");
        write_ws_frame(
            &mut wire,
            true,
            opcode::CONTINUATION,
            &vec![b'a'; 600],
            false,
        )
        .expect("second fragment");
        let mut reader = WsMessageReader::new(1024);
        assert!(matches!(
            reader.read_message(&mut wire.as_slice(), false, None),
            Err(WsError::TooLarge)
        ));
    }

    #[test]
    fn message_reader_rejects_binary_messages() {
        let mut wire = Vec::new();
        write_ws_frame(&mut wire, true, opcode::BINARY, b"{}", false).expect("binary frame");
        let mut reader = WsMessageReader::new(1024);
        assert!(matches!(
            reader.read_message(&mut wire.as_slice(), false, None),
            Err(WsError::BinaryNotSupported)
        ));
    }

    #[test]
    fn message_reader_reserves_budget_and_releases_it_with_the_guard() {
        let budget = InflightBudget::new(64 * 1024 + 2000);
        let mut wire = Vec::new();
        write_ws_frame(&mut wire, false, opcode::TEXT, &vec![b'a'; 600], false)
            .expect("first fragment");
        write_ws_frame(
            &mut wire,
            true,
            opcode::CONTINUATION,
            &vec![b'a'; 600],
            false,
        )
        .expect("second fragment");
        let mut reader = WsMessageReader::new(4096);
        let mut input = wire.as_slice();
        assert!(matches!(
            reader.read_message(&mut input, false, Some(&budget)),
            Err(WsError::OverBudget)
        ));
        drop(reader);
        assert_eq!(budget.used(), 0);

        let mut wire = Vec::new();
        write_ws_frame(&mut wire, false, opcode::TEXT, &[b'a'; 40], false).expect("first fragment");
        write_ws_frame(&mut wire, true, opcode::CONTINUATION, &[b'b'; 50], false)
            .expect("second fragment");
        let mut reader = WsMessageReader::new(1024);
        let mut expected = vec![b'a'; 40];
        expected.extend_from_slice(&[b'b'; 50]);
        let (message, guard) = reader
            .read_message(&mut wire.as_slice(), false, Some(&budget))
            .expect("within budget");
        assert_eq!(message, WsMessage::Text(expected));
        let guard = guard.expect("data message carries a budget guard");
        assert_eq!(budget.used(), 40 * 2 + 64 * 1024 + 50 * 2);
        drop(guard);
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn close_payload_validation_accepts_and_rejects() {
        assert!(validate_close_payload(&[]).is_ok());
        assert!(validate_close_payload(&1000u16.to_be_bytes()).is_ok());
        assert!(validate_close_payload(&[0x03, 0xe8, b'o', b'k']).is_ok());
        assert!(validate_close_payload(&[0x00]).is_err());
        assert!(validate_close_payload(&1005u16.to_be_bytes()).is_err());
        assert!(validate_close_payload(&999u16.to_be_bytes()).is_err());
        assert!(matches!(
            validate_close_payload(&[0x03, 0xe8, 0xff]),
            Err(WsError::InvalidUtf8)
        ));
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }
}
