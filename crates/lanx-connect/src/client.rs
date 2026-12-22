//! 探针侧客户端：支持 tcp://、ws://、wss://、http://、https://；先认证后上报，HTTP(S) 每次上报新建连接
//! Probe-side client: supports tcp://, ws://, wss://, http:// and https://; authenticates before reporting and opens a fresh connection per HTTP(S) report

use std::fmt;
use std::io::{self, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use lanx_proto::{AGENT_ID_HEADER, Ack, AgentReport, ClientMessage, ServerMessage, ServiceAction};

use crate::endpoint::{Endpoint, Scheme, parse_endpoint};
use crate::error::{ConnectError, io_error};
use crate::frame;
use crate::http;
use crate::transport::{ConnIo, Stream, TimedTcp, deadline_after};
use crate::ws::{self, WsMessage, WsMessageReader};
use crate::{
    HARD_MAX_MESSAGE_BYTES, MAX_HTTP_RESPONSE_BODY_BYTES, MAX_HTTP_RESPONSE_HEADER_BYTES,
    MAX_SERVER_MESSAGE_BYTES, PRE_AUTH_MAX_MESSAGE_BYTES,
};

/// 客户端连接参数，token 在 Debug 输出中固定显示为 `<redacted>`
/// Client connection options; the token is shown as `<redacted>` in Debug output
#[derive(Clone)]
pub struct ClientOptions {
    /// 探针的 agent_id，必须符合 `lanx_proto::is_valid_agent_id`
    /// Agent id of the probe, which must satisfy `lanx_proto::is_valid_agent_id`
    pub agent_id: String,
    /// 认证 token，必须符合 `lanx_proto::is_valid_token`
    /// Authentication token, which must satisfy `lanx_proto::is_valid_token`
    pub token: String,
    /// 单次操作（建连与认证、一次上报往返或一次 HTTP 请求）的绝对总期限
    /// Absolute total deadline for one operation (connect and authentication, one report round trip or one HTTP request)
    pub timeout: Duration,
    /// Some 时只信任该 CA 的 PEM 证书，None 时使用 webpki-roots
    /// When Some, trust only this CA PEM certificate; when None, use webpki-roots
    pub ca_cert_pem: Option<Vec<u8>>,
}

/// 一次成功上报的确认内容：服务端时间、最新探测动作列表与修订号
/// Acknowledgement of one successful report: server time, latest probe actions and their revision
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportAck {
    /// 服务端处理时刻的 Unix 毫秒时间戳
    /// Unix timestamp in milliseconds when the server handled the report
    pub server_time_ms: u64,
    /// 服务端当前启用的探测动作，空列表表示没有配置
    /// Probe actions currently enabled on the server; an empty list means none are configured
    pub actions: Vec<ServiceAction>,
    /// 探测动作列表的修订号，客户端据此判断是否需要替换本地动作
    /// Revision of the action list, used by the client to decide whether to replace its local actions
    pub actions_revision: u64,
    /// 服务端下发的可选上报间隔（秒）；Agent 未在本地覆写时生效
    /// Optional report interval in seconds pushed by the server; applies when not overridden locally
    pub report_interval_seconds: Option<u64>,
    /// 服务端计算的本轮下次上报延迟（毫秒）；Agent 未在本地覆写时仅用于本轮休眠
    /// Server-computed delay in milliseconds before the next report; used only for the current sleep when not overridden locally
    pub next_report_delay_ms: Option<u64>,
}

impl fmt::Debug for ClientOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientOptions")
            .field("agent_id", &self.agent_id)
            .field("token", &"<redacted>")
            .field("timeout", &self.timeout)
            .field(
                "ca_cert_pem",
                &self.ca_cert_pem.as_ref().map(|pem| pem.len()),
            )
            .finish()
    }
}

/// 连接层客户端；TCP 与 WebSocket 保持长连接，HTTP(S) 每次上报新建连接
/// Connection layer client; TCP and WebSocket keep a long connection, while HTTP(S) opens a fresh connection for every report
pub struct Client {
    endpoint: Endpoint,
    options: ClientOptions,
    connection: Option<ConnIo>,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("endpoint", &self.endpoint)
            .field("agent_id", &self.options.agent_id)
            .field("connected", &self.connection.is_some())
            .finish()
    }
}

impl Client {
    /// 创建客户端；TCP 与 WebSocket 立即建连并完成认证，HTTP(S) 只解析并保存端点
    /// Create a client; TCP and WebSocket connect and authenticate immediately, while HTTP(S) only parses and stores the endpoint
    pub fn connect(server_url: &str, options: &ClientOptions) -> Result<Self, ConnectError> {
        let endpoint = parse_endpoint(server_url)?;
        validate_client_options(options)?;
        if endpoint.scheme().is_tls() && !cfg!(feature = "tls") {
            return Err(ConnectError::TlsNotEnabled);
        }
        let mut client = Self {
            endpoint,
            options: options.clone(),
            connection: None,
        };
        if !client.endpoint.scheme().is_http() {
            client.establish()?;
        }
        Ok(client)
    }

    /// 发送一份上报，只有服务端确认 `ok == true` 时才返回确认内容
    /// Send one report; returns the acknowledgement content only when the server acknowledgement carries `ok == true`
    pub fn send_report(&mut self, report: &AgentReport) -> Result<ReportAck, ConnectError> {
        match self.endpoint.scheme() {
            Scheme::Http | Scheme::Https => self.send_report_http(report),
            Scheme::Tcp => self.send_report_tcp(report),
            Scheme::Ws | Scheme::Wss => self.send_report_ws(report),
        }
    }

    /// 重新建连并重新认证；HTTP(S) 没有持久连接，直接返回 Ok
    /// Reconnect and authenticate again; HTTP(S) has no persistent connection and returns Ok directly
    pub fn reconnect(&mut self) -> Result<(), ConnectError> {
        match self.endpoint.scheme() {
            Scheme::Http | Scheme::Https => {
                self.connection = None;
                Ok(())
            }
            _ => self.establish(),
        }
    }

    /// 建立长连接、完成 WebSocket 握手（如适用）并认证
    /// Open the long connection, perform the WebSocket handshake when applicable and authenticate
    fn establish(&mut self) -> Result<(), ConnectError> {
        self.connection = None;
        let deadline = deadline_after(self.options.timeout);
        let stream = self.open_stream(deadline)?;
        let mut io = ConnIo::new(stream);
        io.set_deadline(Some(deadline));
        match self.endpoint.scheme() {
            Scheme::Tcp => self.authenticate_tcp(&mut io)?,
            Scheme::Ws | Scheme::Wss => {
                let key = ws::generate_client_key()?;
                ws::write_client_handshake(
                    &mut io,
                    &self.endpoint.authority(),
                    self.endpoint.path(),
                    &key,
                )
                .map_err(|error| io_error(&error, "failed to write the websocket handshake"))?;
                let head = http::read_head(&mut io, &[], MAX_HTTP_RESPONSE_HEADER_BYTES).map_err(
                    |error| {
                        http::head_error_to_connect(error, "failed to read the websocket handshake")
                    },
                )?;
                let response = http::parse_response_head(&head)
                    .map_err(|_| ConnectError::Protocol("invalid websocket handshake response"))?;
                ws::validate_server_handshake(&response, &ws::accept_key_for(&key))?;
                self.authenticate_ws(&mut io)?;
            }
            Scheme::Http | Scheme::Https => return Ok(()),
        }
        self.connection = Some(io);
        Ok(())
    }

    /// 在给定绝对截止时间内建立底层流，TLS 方案在此完成证书与主机名校验
    /// Open the underlying stream within the given absolute deadline; TLS schemes perform certificate and hostname verification here
    fn open_stream(&self, deadline: Instant) -> Result<Stream, ConnectError> {
        let tcp = connect_tcp(&self.endpoint, deadline)?;
        if self.endpoint.is_tls() {
            #[cfg(feature = "tls")]
            {
                let config = crate::tls::client_config(self.options.ca_cert_pem.as_deref())?;
                return crate::tls::connect(tcp, self.endpoint.host(), config);
            }
            #[cfg(not(feature = "tls"))]
            {
                let _ = tcp;
                return Err(ConnectError::TlsNotEnabled);
            }
        }
        Ok(Stream::plain_timed(tcp))
    }

    /// 在 TCP 长连接上发送 Auth 并校验服务端回应
    /// Send Auth on the TCP long connection and validate the server response
    fn authenticate_tcp(&self, io: &mut ConnIo) -> Result<(), ConnectError> {
        let auth = ClientMessage::auth_with_version(
            self.options.agent_id.clone(),
            self.options.token.clone(),
            lanx_proto::version(),
        );
        let payload = frame::encode_client_message(&auth, PRE_AUTH_MAX_MESSAGE_BYTES)?;
        frame::write_frame(io, &payload, PRE_AUTH_MAX_MESSAGE_BYTES)?;
        let response =
            frame::read_frame(io, None, PRE_AUTH_MAX_MESSAGE_BYTES).map_err(|error| {
                error.into_connect_error("failed to read the authentication response")
            })?;
        match frame::decode_server_message(&response)? {
            ServerMessage::Auth(ack) if ack.ok => Ok(()),
            ServerMessage::Auth(_) => Err(ConnectError::AuthRejected),
            ServerMessage::Error { .. } => Err(ConnectError::Protocol("server reported an error")),
            ServerMessage::Ack(_) => {
                Err(ConnectError::Protocol("unexpected authentication response"))
            }
        }
    }

    /// 完成 WebSocket 升级后发送 Auth 并处理穿插的 Ping/Pong
    /// After the WebSocket upgrade, send Auth and handle interleaved Ping/Pong frames
    fn authenticate_ws(&self, io: &mut ConnIo) -> Result<(), ConnectError> {
        let auth = ClientMessage::auth_with_version(
            self.options.agent_id.clone(),
            self.options.token.clone(),
            lanx_proto::version(),
        );
        let payload = frame::encode_client_message(&auth, PRE_AUTH_MAX_MESSAGE_BYTES)?;
        ws::write_ws_frame(io, true, ws::opcode::TEXT, &payload, true)
            .map_err(|error| error.into_connect_error("failed to write a websocket frame"))?;
        let mut reader = WsMessageReader::new(PRE_AUTH_MAX_MESSAGE_BYTES);
        loop {
            match reader
                .read_message(io, false, None)
                .map_err(|error| error.into_connect_error("failed to read a websocket frame"))?
            {
                (WsMessage::Text(data), _guard) => {
                    return match frame::decode_server_message(&data)? {
                        ServerMessage::Auth(ack) if ack.ok => Ok(()),
                        ServerMessage::Auth(_) => Err(ConnectError::AuthRejected),
                        ServerMessage::Error { .. } => {
                            Err(ConnectError::Protocol("server reported an error"))
                        }
                        ServerMessage::Ack(_) => {
                            Err(ConnectError::Protocol("unexpected authentication response"))
                        }
                    };
                }
                (WsMessage::Ping(payload), _guard) => {
                    ws::write_ws_frame(io, true, ws::opcode::PONG, &payload, true).map_err(
                        |error| error.into_connect_error("failed to write a websocket frame"),
                    )?;
                }
                (WsMessage::Pong(_), _guard) => {}
                (WsMessage::Close(_), _guard) => {
                    let _ = ws::write_ws_frame(
                        io,
                        true,
                        ws::opcode::CLOSE,
                        &ws::close_payload(1000),
                        true,
                    );
                    return Err(ConnectError::Protocol(
                        "server closed the connection during authentication",
                    ));
                }
            }
        }
    }

    /// 在 TCP 长连接上发送上报并等待 Ack，连接级错误会使当前连接失效
    /// Send a report on the TCP long connection and wait for Ack; connection-level errors invalidate the current connection
    fn send_report_tcp(&mut self, report: &AgentReport) -> Result<ReportAck, ConnectError> {
        let deadline = deadline_after(self.options.timeout);
        let payload = frame::encode_client_message(
            &ClientMessage::report(report.clone()),
            HARD_MAX_MESSAGE_BYTES,
        )?;
        let outcome = match self.connection.as_mut() {
            Some(io) => {
                io.set_deadline(Some(deadline));
                exchange_tcp(io, &payload)
            }
            None => return Err(ConnectError::NotConnected),
        };
        if let Err(error) = &outcome
            && error.breaks_connection()
        {
            self.connection = None;
        }
        outcome
    }

    /// 在 WebSocket 长连接上发送上报并等待 Ack，连接级错误会使当前连接失效
    /// Send a report on the WebSocket long connection and wait for Ack; connection-level errors invalidate the current connection
    fn send_report_ws(&mut self, report: &AgentReport) -> Result<ReportAck, ConnectError> {
        let deadline = deadline_after(self.options.timeout);
        let payload = frame::encode_client_message(
            &ClientMessage::report(report.clone()),
            HARD_MAX_MESSAGE_BYTES,
        )?;
        let outcome = match self.connection.as_mut() {
            Some(io) => {
                io.set_deadline(Some(deadline));
                exchange_ws(io, &payload)
            }
            None => return Err(ConnectError::NotConnected),
        };
        if let Err(error) = &outcome
            && error.breaks_connection()
        {
            self.connection = None;
        }
        outcome
    }

    /// 通过 HTTP(S) POST 上报，每次新建连接并读取 Ack 响应
    /// Report through an HTTP(S) POST, opening a fresh connection and reading the Ack response each time
    fn send_report_http(&self, report: &AgentReport) -> Result<ReportAck, ConnectError> {
        let deadline = deadline_after(self.options.timeout);
        let body = frame::encode_report(report, HARD_MAX_MESSAGE_BYTES)?;
        let stream = self.open_stream(deadline)?;
        let mut io = ConnIo::new(stream);
        io.set_deadline(Some(deadline));
        let mut request = String::with_capacity(256);
        request.push_str("POST ");
        request.push_str(self.endpoint.path());
        request.push_str(" HTTP/1.1\r\nHost: ");
        request.push_str(&self.endpoint.authority());
        request.push_str("\r\nAuthorization: ");
        request.push_str(&lanx_proto::bearer_header_value(&self.options.token));
        request.push_str("\r\n");
        request.push_str(AGENT_ID_HEADER);
        request.push_str(": ");
        request.push_str(&self.options.agent_id);
        request.push_str("\r\n");
        request.push_str(lanx_proto::AGENT_VERSION_HEADER);
        request.push_str(": ");
        request.push_str(lanx_proto::version());
        request.push_str("\r\nContent-Type: application/json\r\nContent-Length: ");
        request.push_str(&body.len().to_string());
        request.push_str("\r\nConnection: close\r\n\r\n");
        io.write_all(request.as_bytes())
            .and_then(|_| io.write_all(&body))
            .and_then(|_| io.flush())
            .map_err(|error| io_error(&error, "failed to write the http request"))?;
        let head =
            http::read_head(&mut io, &[], MAX_HTTP_RESPONSE_HEADER_BYTES).map_err(|error| {
                http::head_error_to_connect(error, "failed to read the http response")
            })?;
        let response = http::parse_response_head(&head)
            .map_err(|_| ConnectError::Protocol("invalid http response"))?;
        let body =
            http::read_response_body(&mut io, &response.headers, MAX_HTTP_RESPONSE_BODY_BYTES)?;
        if (200..300).contains(&response.status) {
            let ack: Ack = serde_json::from_slice(&body)
                .map_err(|_| ConnectError::Protocol("invalid server acknowledgement"))?;
            report_ack_from_ack(ack)
        } else if response.status == 401 {
            Err(ConnectError::AuthRejected)
        } else {
            Err(ConnectError::ReportRejected)
        }
    }
}

/// 校验客户端参数：agent_id 与 token 规则、超时非零
/// Validate client options: agent_id and token rules and a non-zero timeout
fn validate_client_options(options: &ClientOptions) -> Result<(), ConnectError> {
    if !lanx_proto::is_valid_agent_id(&options.agent_id) {
        return Err(ConnectError::InvalidOptions(
            "agent_id has an invalid format",
        ));
    }
    if !lanx_proto::is_valid_token(&options.token) {
        return Err(ConnectError::InvalidOptions(
            "token does not satisfy the token rules",
        ));
    }
    if options.timeout.is_zero() {
        return Err(ConnectError::InvalidOptions(
            "timeout must be greater than zero",
        ));
    }
    Ok(())
}

/// 在绝对截止时间内解析服务端地址并逐个尝试连接，成功时返回已附带截止时间的流
/// Resolve the server address and try each address in turn within the absolute deadline, returning a stream that already carries the deadline
fn connect_tcp(endpoint: &Endpoint, deadline: Instant) -> Result<TimedTcp, ConnectError> {
    let addresses: Vec<SocketAddr> = (endpoint.host(), endpoint.port())
        .to_socket_addrs()
        .map_err(|_| ConnectError::Io("failed to resolve the server address"))?
        .collect();
    if addresses.is_empty() {
        return Err(ConnectError::Io("server address resolved to no addresses"));
    }
    let mut timed_out = false;
    for address in addresses {
        let Some(remaining) = deadline
            .checked_duration_since(Instant::now())
            .filter(|remaining| !remaining.is_zero())
        else {
            timed_out = true;
            break;
        };
        match TcpStream::connect_timeout(&address, remaining) {
            Ok(stream) => {
                let _ = stream.set_nodelay(true);
                let mut timed = TimedTcp::new(stream);
                timed.set_deadline(Some(deadline));
                return Ok(timed);
            }
            Err(error) => {
                timed_out = matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                );
            }
        }
    }
    if timed_out || Instant::now() >= deadline {
        Err(ConnectError::Timeout("connection timed out"))
    } else {
        Err(ConnectError::Io("failed to connect to the server"))
    }
}

/// 在 TCP 长连接上完成一次上报与 Ack 交换
/// Perform one report and Ack exchange on a TCP long connection
fn exchange_tcp(io: &mut ConnIo, payload: &[u8]) -> Result<ReportAck, ConnectError> {
    frame::write_frame(io, payload, HARD_MAX_MESSAGE_BYTES)?;
    let response = frame::read_frame(io, None, MAX_SERVER_MESSAGE_BYTES)
        .map_err(|error| error.into_connect_error("failed to read the report acknowledgement"))?;
    match frame::decode_server_message(&response)? {
        ServerMessage::Ack(ack) => report_ack_from_ack(ack),
        ServerMessage::Error { .. } => Err(ConnectError::Protocol("server reported an error")),
        ServerMessage::Auth(_) => Err(ConnectError::Protocol("unexpected authentication message")),
    }
}

/// 把协议层确认转换为上报结果：`ok == false` 视为拒绝，成功时校验动作列表
/// Convert a protocol acknowledgement into a report result: `ok == false` is a rejection, and a success validates the action list
fn report_ack_from_ack(ack: Ack) -> Result<ReportAck, ConnectError> {
    if !ack.ok {
        return Err(ConnectError::ReportRejected);
    }
    ack.validate()
        .map_err(|_| ConnectError::Protocol("invalid server acknowledgement"))?;
    Ok(ReportAck {
        server_time_ms: ack.server_time_ms,
        actions: ack.actions,
        actions_revision: ack.actions_revision,
        report_interval_seconds: ack.report_interval_seconds,
        next_report_delay_ms: ack.next_report_delay_ms,
    })
}

/// 在 WebSocket 长连接上完成一次上报与 Ack 交换，期间回应 Ping 并忽略 Pong
/// Perform one report and Ack exchange on a WebSocket long connection, answering Ping and ignoring Pong
fn exchange_ws(io: &mut ConnIo, payload: &[u8]) -> Result<ReportAck, ConnectError> {
    ws::write_ws_frame(io, true, ws::opcode::TEXT, payload, true)
        .map_err(|error| error.into_connect_error("failed to write a websocket frame"))?;
    let mut reader = WsMessageReader::new(MAX_SERVER_MESSAGE_BYTES);
    loop {
        match reader
            .read_message(io, false, None)
            .map_err(|error| error.into_connect_error("failed to read a websocket frame"))?
        {
            (WsMessage::Text(data), _guard) => {
                return match frame::decode_server_message(&data)? {
                    ServerMessage::Ack(ack) => report_ack_from_ack(ack),
                    ServerMessage::Error { .. } => {
                        Err(ConnectError::Protocol("server reported an error"))
                    }
                    ServerMessage::Auth(_) => {
                        Err(ConnectError::Protocol("unexpected authentication message"))
                    }
                };
            }
            (WsMessage::Ping(payload), _guard) => {
                ws::write_ws_frame(io, true, ws::opcode::PONG, &payload, true).map_err(
                    |error| error.into_connect_error("failed to write a websocket frame"),
                )?;
            }
            (WsMessage::Pong(_), _guard) => {}
            (WsMessage::Close(_), _guard) => {
                let _ =
                    ws::write_ws_frame(io, true, ws::opcode::CLOSE, &ws::close_payload(1000), true);
                return Err(ConnectError::Protocol("server closed the connection"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::net::{TcpListener, TcpStream};
    use std::thread;
    use std::time::Instant;

    use crate::MAX_HTTP_HEADER_BYTES;
    use crate::test_support::valid_token;

    fn options(agent_id: &str, token: &str) -> ClientOptions {
        ClientOptions {
            agent_id: agent_id.to_owned(),
            token: token.to_owned(),
            timeout: Duration::from_secs(3),
            ca_cert_pem: None,
        }
    }

    #[test]
    fn debug_redacts_token_and_options_are_validated() {
        let token = valid_token();
        let options = options("example-agent-01", &token);
        let rendered = format!("{options:?}");
        assert!(rendered.contains("example-agent-01"));
        assert!(rendered.contains("<redacted>"));
        assert!(!rendered.contains(&token));

        let mut short_token = options.clone();
        short_token.token = "example-token".to_owned();
        let error = Client::connect("http://127.0.0.1:1", &short_token).unwrap_err();
        assert!(matches!(error, ConnectError::InvalidOptions(_)));
        assert!(!error.to_string().contains("example-token"));

        let mut bad_agent = options.clone();
        bad_agent.agent_id = "example agent".to_owned();
        assert!(matches!(
            Client::connect("http://127.0.0.1:1", &bad_agent).unwrap_err(),
            ConnectError::InvalidOptions(_)
        ));

        let mut bad_token = options.clone();
        bad_token.token = format!("{} ", valid_token());
        let error = Client::connect("http://127.0.0.1:1", &bad_token).unwrap_err();
        assert!(matches!(error, ConnectError::InvalidOptions(_)));
        assert!(!error.to_string().contains(&valid_token()));

        let mut zero_timeout = options;
        zero_timeout.timeout = Duration::ZERO;
        assert!(matches!(
            Client::connect("http://127.0.0.1:1", &zero_timeout).unwrap_err(),
            ConnectError::InvalidOptions(_)
        ));
    }

    /// 启动一个只完成握手的假 WebSocket 服务端，行为由 after_handshake 决定
    /// Start a fake WebSocket server that only performs the handshake; behavior is decided by after_handshake
    fn spawn_fake_ws_server<F>(after_handshake: F) -> u16
    where
        F: FnOnce(&mut ConnIo) + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake server");
        let port = listener.local_addr().expect("fake server address").port();
        thread::spawn(move || {
            let (tcp, _) = listener.accept().expect("accept fake client");
            let _ = tcp.set_read_timeout(Some(Duration::from_secs(3)));
            let _ = tcp.set_write_timeout(Some(Duration::from_secs(3)));
            let mut io = ConnIo::new(Stream::plain(tcp));
            let head =
                http::read_head(&mut io, &[], MAX_HTTP_HEADER_BYTES).expect("read handshake head");
            let request = http::parse_request_head(&head).expect("parse handshake head");
            let key = request
                .headers
                .first("sec-websocket-key")
                .expect("handshake key")
                .to_owned();
            let accept = ws::accept_key_for(&key);
            ws::write_server_handshake(&mut io, &accept).expect("write handshake response");
            after_handshake(&mut io);
        });
        port
    }

    #[test]
    fn client_rejects_masked_server_frame_and_wrong_accept() {
        let port = spawn_fake_ws_server(|io| {
            let _ = ws::write_ws_frame(io, true, ws::opcode::TEXT, b"{}", true);
            let mut sink = [0u8; 1024];
            while matches!(io.read(&mut sink), Ok(read) if read > 0) {}
        });
        let url = format!("ws://127.0.0.1:{port}/");
        let error =
            Client::connect(&url, &options("example-agent-01", &valid_token())).unwrap_err();
        assert_eq!(error, ConnectError::Protocol("invalid masking"));

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind bad accept server");
        let port = listener.local_addr().expect("bad accept address").port();
        thread::spawn(move || {
            let (tcp, _) = listener.accept().expect("accept client");
            let mut io = ConnIo::new(Stream::plain(tcp));
            let _ =
                http::read_head(&mut io, &[], MAX_HTTP_HEADER_BYTES).expect("read handshake head");
            let response = "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: AAAAAAAAAAAAAAAAAAAAAAAAAAA=\r\n\r\n";
            let _ = io.write_all(response.as_bytes());
            let _ = io.flush();
        });
        let url = format!("ws://127.0.0.1:{port}/");
        let error =
            Client::connect(&url, &options("example-agent-01", &valid_token())).unwrap_err();
        assert_eq!(
            error,
            ConnectError::Protocol("websocket handshake accept value does not match")
        );
    }

    #[test]
    fn client_answers_ping_and_accepts_ack() {
        let port = spawn_fake_ws_server(|io| {
            let (_, auth_payload) =
                ws::read_ws_frame(io, true, PRE_AUTH_MAX_MESSAGE_BYTES).expect("read auth frame");
            let auth = frame::decode_client_message(&auth_payload).expect("decode auth");
            assert!(matches!(auth, ClientMessage::Auth { .. }));

            ws::write_ws_frame(io, true, ws::opcode::PING, b"example-ping", false)
                .expect("write ping");
            let (header, pong) =
                ws::read_ws_frame(io, true, PRE_AUTH_MAX_MESSAGE_BYTES).expect("read pong");
            assert_eq!(header.opcode, ws::opcode::PONG);
            assert!(header.masked);
            assert_eq!(pong, b"example-ping");

            let ack = ServerMessage::Auth(Ack::ok(1_700_000_000_000));
            let ack_payload = frame::encode_server_message(&ack, 1024).expect("encode auth ack");
            ws::write_ws_frame(io, true, ws::opcode::TEXT, &ack_payload, false)
                .expect("write auth ack");

            let (_, report_payload) =
                ws::read_ws_frame(io, true, HARD_MAX_MESSAGE_BYTES).expect("read report frame");
            let report_message =
                frame::decode_client_message(&report_payload).expect("decode report");
            assert!(matches!(report_message, ClientMessage::Report { .. }));

            ws::write_ws_frame(io, true, ws::opcode::PING, b"example-ping", false)
                .expect("write ping");
            let (header, pong) =
                ws::read_ws_frame(io, true, PRE_AUTH_MAX_MESSAGE_BYTES).expect("read pong");
            assert_eq!(header.opcode, ws::opcode::PONG);
            assert_eq!(pong, b"example-ping");

            let ack = ServerMessage::Ack(Ack::ok(1_700_000_000_000));
            let ack_payload = frame::encode_server_message(&ack, 1024).expect("encode ack");
            ws::write_ws_frame(io, true, ws::opcode::TEXT, &ack_payload, false).expect("write ack");
        });
        let url = format!("ws://127.0.0.1:{port}/");
        let mut client = Client::connect(&url, &options("example-agent-01", &valid_token()))
            .expect("connect fake ws server");
        let report = crate::test_support::sample_report("example-agent-01");
        client
            .send_report(&report)
            .expect("report accepted by fake server");
    }

    #[test]
    fn http_connect_is_lazy_and_does_not_contact_the_server() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind placeholder listener");
        let address = listener.local_addr().expect("placeholder address");
        drop(listener);
        let started = Instant::now();
        let mut client = Client::connect(
            &format!("http://{address}"),
            &options("example-agent-01", &valid_token()),
        )
        .expect("http connect only parses the endpoint");
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(matches!(client.reconnect(), Ok(())));
        let error = client
            .send_report(&crate::test_support::sample_report("example-agent-01"))
            .unwrap_err();
        assert!(
            matches!(error, ConnectError::Io(_) | ConnectError::Timeout(_)),
            "unexpected error: {error:?}"
        );
    }

    #[test]
    fn client_rejects_oversized_or_binary_server_websocket_frames() {
        let port = spawn_fake_ws_server(|io| {
            let _ =
                ws::read_ws_frame(io, true, PRE_AUTH_MAX_MESSAGE_BYTES).expect("read auth frame");
            let ack = ServerMessage::Auth(Ack::ok(1_700_000_000_000));
            let ack_payload = frame::encode_server_message(&ack, 1024).expect("encode auth ack");
            ws::write_ws_frame(io, true, ws::opcode::TEXT, &ack_payload, false)
                .expect("write auth ack");
            let _ = ws::read_ws_frame(io, true, HARD_MAX_MESSAGE_BYTES).expect("read report frame");
            let declared = (MAX_SERVER_MESSAGE_BYTES + 1) as u64;
            let mut header = vec![0x81u8, 127];
            header.extend_from_slice(&declared.to_be_bytes());
            let _ = io.write_all(&header);
            let _ = io.flush();
            let mut sink = [0u8; 256];
            while matches!(io.read(&mut sink), Ok(read) if read > 0) {}
        });
        let mut client = Client::connect(
            &format!("ws://127.0.0.1:{port}/"),
            &options("example-agent-01", &valid_token()),
        )
        .expect("connect fake ws server");
        let error = client
            .send_report(&crate::test_support::sample_report("example-agent-01"))
            .expect_err("oversized server frame must fail");
        assert_eq!(error, ConnectError::MessageTooLarge);
        assert_eq!(
            client
                .send_report(&crate::test_support::sample_report("example-agent-01"))
                .unwrap_err(),
            ConnectError::NotConnected
        );

        let port = spawn_fake_ws_server(|io| {
            let _ = ws::write_ws_frame(io, true, ws::opcode::BINARY, b"{}", false);
            let mut sink = [0u8; 1024];
            while matches!(io.read(&mut sink), Ok(read) if read > 0) {}
        });
        let error = Client::connect(
            &format!("ws://127.0.0.1:{port}/"),
            &options("example-agent-01", &valid_token()),
        )
        .unwrap_err();
        assert_eq!(
            error,
            ConnectError::Protocol("binary websocket messages are not supported")
        );
    }

    fn spawn_raw_server<F>(handler: F) -> u16
    where
        F: FnOnce(TcpStream) + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind raw fake server");
        let port = listener
            .local_addr()
            .expect("raw fake server address")
            .port();
        thread::spawn(move || {
            if let Ok((tcp, _)) = listener.accept() {
                let _ = tcp.set_read_timeout(Some(Duration::from_secs(3)));
                let _ = tcp.set_write_timeout(Some(Duration::from_secs(3)));
                handler(tcp);
            }
        });
        port
    }

    fn options_with_timeout(agent_id: &str, token: &str, timeout: Duration) -> ClientOptions {
        let mut client_options = options(agent_id, token);
        client_options.timeout = timeout;
        client_options
    }

    fn read_http_request(io: &mut ConnIo) {
        let head = http::read_head(io, &[], MAX_HTTP_HEADER_BYTES).expect("read request head");
        let request = http::parse_request_head(&head).expect("parse request head");
        let length = request
            .headers
            .first("content-length")
            .and_then(http::parse_content_length)
            .unwrap_or(0) as usize;
        let mut body = vec![0u8; length];
        if length > 0 {
            io.read_exact(&mut body).expect("read request body");
        }
    }

    fn write_http_ack(io: &mut ConnIo, payload: &[u8]) {
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            payload.len()
        );
        let _ = io
            .write_all(head.as_bytes())
            .and_then(|_| io.write_all(payload))
            .and_then(|_| io.flush());
    }

    #[test]
    fn client_times_out_on_a_slow_http_response() {
        let timeout = Duration::from_millis(200);
        let port = spawn_raw_server(|tcp| {
            let mut io = ConnIo::new(Stream::plain(tcp));
            let head =
                http::read_head(&mut io, &[], MAX_HTTP_HEADER_BYTES).expect("read request head");
            let request = http::parse_request_head(&head).expect("parse request head");
            let length = request
                .headers
                .first("content-length")
                .and_then(http::parse_content_length)
                .unwrap_or(0) as usize;
            let mut body = vec![0u8; length];
            if length > 0 {
                let _ = io.read_exact(&mut body);
            }
            let response_head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 50\r\nConnection: close\r\n\r\n";
            if io
                .write_all(response_head.as_bytes())
                .and_then(|_| io.flush())
                .is_err()
            {
                return;
            }
            for _ in 0..6 {
                if io.write_all(b"x").and_then(|_| io.flush()).is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(80));
            }
        });
        let mut client = Client::connect(
            &format!("http://127.0.0.1:{port}"),
            &options_with_timeout("example-agent-01", &valid_token(), timeout),
        )
        .expect("http connect is lazy");
        let started = Instant::now();
        let error = client
            .send_report(&crate::test_support::sample_report("example-agent-01"))
            .expect_err("slow http response must time out");
        let elapsed = started.elapsed();
        eprintln!("slow http response: {error:?} after {elapsed:?}");
        assert!(
            matches!(error, ConnectError::Timeout(_)),
            "unexpected error: {error:?}"
        );
        assert!(
            elapsed >= Duration::from_millis(150),
            "timed out too early: {elapsed:?}"
        );
        assert!(
            elapsed < Duration::from_millis(600),
            "the absolute deadline must bound the whole http request, took {elapsed:?}"
        );
    }

    #[test]
    fn client_times_out_on_a_slow_tcp_response() {
        let timeout = Duration::from_millis(200);
        let port = spawn_raw_server(|mut tcp| {
            let auth = frame::read_frame(&mut tcp, None, PRE_AUTH_MAX_MESSAGE_BYTES)
                .expect("read auth frame");
            let _ = frame::decode_client_message(&auth).expect("decode auth");
            let ack = ServerMessage::Auth(Ack::ok(1_700_000_000_000));
            let payload = frame::encode_server_message(&ack, 1024).expect("encode auth ack");
            frame::write_frame(&mut tcp, &payload, 1024).expect("write auth ack");
            let report = frame::read_frame(&mut tcp, None, HARD_MAX_MESSAGE_BYTES)
                .expect("read report frame");
            let _ = frame::decode_client_message(&report).expect("decode report");
            let _ = tcp.write_all(&50u32.to_be_bytes());
            let _ = tcp.flush();
            for _ in 0..6 {
                if tcp.write_all(b"x").and_then(|_| tcp.flush()).is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(80));
            }
        });
        let mut client = Client::connect(
            &format!("tcp://127.0.0.1:{port}"),
            &options_with_timeout("example-agent-01", &valid_token(), timeout),
        )
        .expect("tcp connect");
        let started = Instant::now();
        let error = client
            .send_report(&crate::test_support::sample_report("example-agent-01"))
            .expect_err("slow tcp response must time out");
        let elapsed = started.elapsed();
        eprintln!("slow tcp response: {error:?} after {elapsed:?}");
        assert!(
            matches!(error, ConnectError::Timeout(_)),
            "unexpected error: {error:?}"
        );
        assert!(
            elapsed >= Duration::from_millis(150),
            "timed out too early: {elapsed:?}"
        );
        assert!(
            elapsed < Duration::from_millis(600),
            "the absolute deadline must bound the whole report round trip, took {elapsed:?}"
        );
        assert_eq!(
            client
                .send_report(&crate::test_support::sample_report("example-agent-01"))
                .unwrap_err(),
            ConnectError::NotConnected
        );
    }

    #[test]
    fn client_times_out_on_a_slow_websocket_response() {
        let timeout = Duration::from_millis(200);
        let port = spawn_raw_server(|tcp| {
            let mut io = ConnIo::new(Stream::plain(tcp));
            let head = http::read_head(&mut io, &[], MAX_HTTP_HEADER_BYTES)
                .expect("read ws handshake head");
            let request = http::parse_request_head(&head).expect("parse ws handshake head");
            let key = request
                .headers
                .first("sec-websocket-key")
                .expect("handshake key")
                .to_owned();
            ws::write_server_handshake(&mut io, &ws::accept_key_for(&key))
                .expect("write ws handshake");
            let _ = ws::read_ws_frame(&mut io, true, PRE_AUTH_MAX_MESSAGE_BYTES)
                .expect("read auth frame");
            let ack = ServerMessage::Auth(Ack::ok(1_700_000_000_000));
            let ack_payload = frame::encode_server_message(&ack, 1024).expect("encode auth ack");
            ws::write_ws_frame(&mut io, true, ws::opcode::TEXT, &ack_payload, false)
                .expect("write auth ack");
            let _ = ws::read_ws_frame(&mut io, true, HARD_MAX_MESSAGE_BYTES)
                .expect("read report frame");
            let _ = io.write_all(&[0x81, 50]);
            let _ = io.flush();
            for _ in 0..6 {
                if io.write_all(b"x").and_then(|_| io.flush()).is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(80));
            }
        });
        let mut client = Client::connect(
            &format!("ws://127.0.0.1:{port}/"),
            &options_with_timeout("example-agent-01", &valid_token(), timeout),
        )
        .expect("ws connect");
        let started = Instant::now();
        let error = client
            .send_report(&crate::test_support::sample_report("example-agent-01"))
            .expect_err("slow ws response must time out");
        let elapsed = started.elapsed();
        eprintln!("slow ws response: {error:?} after {elapsed:?}");
        assert!(
            matches!(error, ConnectError::Timeout(_)),
            "unexpected error: {error:?}"
        );
        assert!(
            elapsed >= Duration::from_millis(150),
            "timed out too early: {elapsed:?}"
        );
        assert!(
            elapsed < Duration::from_millis(600),
            "the absolute deadline must bound the whole websocket round trip, took {elapsed:?}"
        );
    }

    #[test]
    fn client_times_out_on_a_slow_tcp_auth_response() {
        let timeout = Duration::from_millis(200);
        let port = spawn_raw_server(|mut tcp| {
            let auth = frame::read_frame(&mut tcp, None, PRE_AUTH_MAX_MESSAGE_BYTES)
                .expect("read auth frame");
            let _ = frame::decode_client_message(&auth).expect("decode auth");
            let _ = tcp.write_all(&50u32.to_be_bytes());
            let _ = tcp.flush();
            for _ in 0..6 {
                if tcp.write_all(b"x").and_then(|_| tcp.flush()).is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(80));
            }
        });
        let started = Instant::now();
        let error = Client::connect(
            &format!("tcp://127.0.0.1:{port}"),
            &options_with_timeout("example-agent-01", &valid_token(), timeout),
        )
        .expect_err("slow auth response must time out");
        let elapsed = started.elapsed();
        eprintln!("slow tcp auth response: {error:?} after {elapsed:?}");
        assert!(
            matches!(error, ConnectError::Timeout(_)),
            "unexpected error: {error:?}"
        );
        assert!(
            elapsed >= Duration::from_millis(150),
            "timed out too early: {elapsed:?}"
        );
        assert!(
            elapsed < Duration::from_millis(600),
            "the absolute deadline must cover connect and authentication, took {elapsed:?}"
        );
    }

    #[test]
    fn client_times_out_on_a_slow_websocket_handshake() {
        let timeout = Duration::from_millis(200);
        let port = spawn_raw_server(|tcp| {
            let mut io = ConnIo::new(Stream::plain(tcp));
            let _ =
                http::read_head(&mut io, &[], MAX_HTTP_HEADER_BYTES).expect("read handshake head");
            for byte in b"HTTP/1.1 101" {
                if io.write_all(&[*byte]).and_then(|_| io.flush()).is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(80));
            }
        });
        let started = Instant::now();
        let error = Client::connect(
            &format!("ws://127.0.0.1:{port}/"),
            &options_with_timeout("example-agent-01", &valid_token(), timeout),
        )
        .expect_err("slow websocket handshake must time out");
        let elapsed = started.elapsed();
        eprintln!("slow ws handshake: {error:?} after {elapsed:?}");
        assert!(
            matches!(error, ConnectError::Timeout(_)),
            "unexpected error: {error:?}"
        );
        assert!(
            elapsed >= Duration::from_millis(150),
            "timed out too early: {elapsed:?}"
        );
        assert!(
            elapsed < Duration::from_millis(600),
            "the absolute deadline must cover connect, the handshake and authentication, took {elapsed:?}"
        );
    }

    #[test]
    fn client_returns_actions_from_http_ack() {
        let actions = vec![
            crate::test_support::example_action("example-service-01"),
            crate::test_support::example_action("example-service-02"),
        ];
        let expected = ReportAck {
            server_time_ms: 1_700_000_000_000,
            actions: actions.clone(),
            actions_revision: 7,
            report_interval_seconds: None,
            next_report_delay_ms: None,
        };
        let port = spawn_raw_server({
            let actions = actions.clone();
            move |tcp| {
                let mut io = ConnIo::new(Stream::plain(tcp));
                read_http_request(&mut io);
                let ack = Ack::ok_with_actions(1_700_000_000_000, actions, 7);
                write_http_ack(&mut io, &serde_json::to_vec(&ack).expect("encode ack"));
            }
        });
        let mut client = Client::connect(
            &format!("http://127.0.0.1:{port}"),
            &options("example-agent-01", &valid_token()),
        )
        .expect("http connect is lazy");
        let received = client
            .send_report(&crate::test_support::sample_report("example-agent-01"))
            .expect("report accepted");
        assert_eq!(received, expected);
    }

    #[test]
    fn client_returns_actions_from_tcp_and_ws_ack() {
        let actions = vec![
            crate::test_support::example_action("example-service-01"),
            crate::test_support::example_action("example-service-02"),
        ];
        let expected = ReportAck {
            server_time_ms: 1_700_000_000_000,
            actions: actions.clone(),
            actions_revision: 7,
            report_interval_seconds: None,
            next_report_delay_ms: None,
        };

        let port = spawn_raw_server({
            let actions = actions.clone();
            move |mut tcp| {
                let _ = frame::read_frame(&mut tcp, None, PRE_AUTH_MAX_MESSAGE_BYTES)
                    .expect("read auth frame");
                let auth_ack = ServerMessage::Auth(Ack::ok(1_700_000_000_000));
                let payload = frame::encode_server_message(&auth_ack, 1024).expect("encode auth");
                frame::write_frame(&mut tcp, &payload, 1024).expect("write auth ack");
                let _ = frame::read_frame(&mut tcp, None, HARD_MAX_MESSAGE_BYTES)
                    .expect("read report frame");
                let ack = ServerMessage::Ack(Ack::ok_with_actions(1_700_000_000_000, actions, 7));
                let payload = frame::encode_server_message(&ack, 4096).expect("encode ack");
                frame::write_frame(&mut tcp, &payload, 4096).expect("write report ack");
            }
        });
        let mut tcp_client = Client::connect(
            &format!("tcp://127.0.0.1:{port}"),
            &options("example-agent-01", &valid_token()),
        )
        .expect("tcp connect");
        assert_eq!(
            tcp_client
                .send_report(&crate::test_support::sample_report("example-agent-01"))
                .expect("tcp report accepted"),
            expected
        );

        let port = spawn_fake_ws_server({
            let actions = actions.clone();
            move |io| {
                let _ = ws::read_ws_frame(io, true, PRE_AUTH_MAX_MESSAGE_BYTES)
                    .expect("read auth frame");
                let auth_ack = ServerMessage::Auth(Ack::ok(1_700_000_000_000));
                let payload = frame::encode_server_message(&auth_ack, 1024).expect("encode auth");
                ws::write_ws_frame(io, true, ws::opcode::TEXT, &payload, false)
                    .expect("write auth ack");
                let _ =
                    ws::read_ws_frame(io, true, HARD_MAX_MESSAGE_BYTES).expect("read report frame");
                let ack = ServerMessage::Ack(Ack::ok_with_actions(1_700_000_000_000, actions, 7));
                let payload = frame::encode_server_message(&ack, 4096).expect("encode ack");
                ws::write_ws_frame(io, true, ws::opcode::TEXT, &payload, false)
                    .expect("write report ack");
            }
        });
        let mut ws_client = Client::connect(
            &format!("ws://127.0.0.1:{port}/"),
            &options("example-agent-01", &valid_token()),
        )
        .expect("ws connect");
        assert_eq!(
            ws_client
                .send_report(&crate::test_support::sample_report("example-agent-01"))
                .expect("ws report accepted"),
            expected
        );
    }

    #[test]
    fn client_accepts_legacy_ack_json_without_actions() {
        let port = spawn_raw_server(|tcp| {
            let mut io = ConnIo::new(Stream::plain(tcp));
            read_http_request(&mut io);
            let legacy = br#"{"ok":true,"server_time_ms":1700000000000}"#;
            write_http_ack(&mut io, legacy);
        });
        let mut client = Client::connect(
            &format!("http://127.0.0.1:{port}"),
            &options("example-agent-01", &valid_token()),
        )
        .expect("http connect is lazy");
        let received = client
            .send_report(&crate::test_support::sample_report("example-agent-01"))
            .expect("legacy acknowledgement accepted");
        assert_eq!(
            received,
            ReportAck {
                server_time_ms: 1_700_000_000_000,
                actions: Vec::new(),
                actions_revision: 0,
                report_interval_seconds: None,
                next_report_delay_ms: None,
            }
        );
    }

    #[test]
    fn client_rejects_ok_false_and_invalid_actions_in_acks() {
        let port = spawn_raw_server(|tcp| {
            let mut io = ConnIo::new(Stream::plain(tcp));
            read_http_request(&mut io);
            let ack = Ack::err(1_700_000_000_000, "example rejected");
            write_http_ack(&mut io, &serde_json::to_vec(&ack).expect("encode ack"));
        });
        let mut client = Client::connect(
            &format!("http://127.0.0.1:{port}"),
            &options("example-agent-01", &valid_token()),
        )
        .expect("http connect is lazy");
        assert_eq!(
            client
                .send_report(&crate::test_support::sample_report("example-agent-01"))
                .unwrap_err(),
            ConnectError::ReportRejected
        );

        let port = spawn_raw_server(|tcp| {
            let mut io = ConnIo::new(Stream::plain(tcp));
            read_http_request(&mut io);
            let mut action = crate::test_support::example_action("example-service-01");
            action.kind = "ftp".to_owned();
            let ack = Ack::ok_with_actions(1_700_000_000_000, vec![action], 1);
            write_http_ack(&mut io, &serde_json::to_vec(&ack).expect("encode ack"));
        });
        let mut client = Client::connect(
            &format!("http://127.0.0.1:{port}"),
            &options("example-agent-01", &valid_token()),
        )
        .expect("http connect is lazy");
        assert_eq!(
            client
                .send_report(&crate::test_support::sample_report("example-agent-01"))
                .unwrap_err(),
            ConnectError::Protocol("invalid server acknowledgement")
        );

        let port = spawn_raw_server(|mut tcp| {
            let _ =
                frame::read_frame(&mut tcp, None, PRE_AUTH_MAX_MESSAGE_BYTES).expect("read auth");
            let auth_ack = ServerMessage::Auth(Ack::ok(1_700_000_000_000));
            let payload = frame::encode_server_message(&auth_ack, 1024).expect("encode auth");
            frame::write_frame(&mut tcp, &payload, 1024).expect("write auth ack");
            for _ in 0..2 {
                let _ =
                    frame::read_frame(&mut tcp, None, HARD_MAX_MESSAGE_BYTES).expect("read report");
                let ack = ServerMessage::Ack(Ack::err(1_700_000_000_000, "example rejected"));
                let payload = frame::encode_server_message(&ack, 1024).expect("encode ack");
                frame::write_frame(&mut tcp, &payload, 1024).expect("write ack");
            }
        });
        let mut tcp_client = Client::connect(
            &format!("tcp://127.0.0.1:{port}"),
            &options("example-agent-01", &valid_token()),
        )
        .expect("tcp connect");
        for _ in 0..2 {
            assert_eq!(
                tcp_client
                    .send_report(&crate::test_support::sample_report("example-agent-01"))
                    .unwrap_err(),
                ConnectError::ReportRejected
            );
        }

        let port = spawn_raw_server(|mut tcp| {
            let _ =
                frame::read_frame(&mut tcp, None, PRE_AUTH_MAX_MESSAGE_BYTES).expect("read auth");
            let auth_ack = ServerMessage::Auth(Ack::ok(1_700_000_000_000));
            let payload = frame::encode_server_message(&auth_ack, 1024).expect("encode auth");
            frame::write_frame(&mut tcp, &payload, 1024).expect("write auth ack");
            let _ = frame::read_frame(&mut tcp, None, HARD_MAX_MESSAGE_BYTES)
                .expect("read report frame");
            let actions = vec![
                crate::test_support::example_action("example-service-01");
                lanx_proto::MAX_SERVICE_ACTIONS + 1
            ];
            let ack = ServerMessage::Ack(Ack::ok_with_actions(1_700_000_000_000, actions, 1));
            let payload = frame::encode_server_message(&ack, MAX_SERVER_MESSAGE_BYTES)
                .expect("encode oversized actions ack");
            frame::write_frame(&mut tcp, &payload, MAX_SERVER_MESSAGE_BYTES)
                .expect("write oversized actions ack");
        });
        let mut tcp_client = Client::connect(
            &format!("tcp://127.0.0.1:{port}"),
            &options("example-agent-01", &valid_token()),
        )
        .expect("tcp connect");
        assert_eq!(
            tcp_client
                .send_report(&crate::test_support::sample_report("example-agent-01"))
                .unwrap_err(),
            ConnectError::Protocol("invalid server acknowledgement")
        );
        assert_eq!(
            tcp_client
                .send_report(&crate::test_support::sample_report("example-agent-01"))
                .unwrap_err(),
            ConnectError::NotConnected
        );
    }

    #[test]
    fn max_actions_ack_fits_response_budgets() {
        use lanx_proto::{
            MAX_SERVICE_ACTIONS, MAX_SERVICE_ID_LEN, MAX_SERVICE_INTERVAL_SECONDS,
            MAX_SERVICE_NAME_LEN, MAX_SERVICE_TARGET_LEN, MAX_SERVICE_TIMEOUT_MS,
        };
        let action = ServiceAction {
            id: "a".repeat(MAX_SERVICE_ID_LEN),
            name: "\"".repeat(MAX_SERVICE_NAME_LEN),
            kind: "https".to_owned(),
            target: "\\".repeat(MAX_SERVICE_TARGET_LEN),
            interval_seconds: MAX_SERVICE_INTERVAL_SECONDS,
            timeout_ms: MAX_SERVICE_TIMEOUT_MS,
        };
        let actions = vec![action; MAX_SERVICE_ACTIONS];
        let ack = Ack::ok_with_actions(1_700_000_000_000, actions.clone(), 9);
        ack.validate()
            .expect("max-size ack must satisfy protocol validation");
        let http_payload = serde_json::to_vec(&ack).expect("encode http ack");
        let frame_payload = serde_json::to_vec(&ServerMessage::Ack(ack)).expect("encode frame ack");
        assert!(
            http_payload.len() > 64 * 1024,
            "worst-case ack must exceed the old 64 KiB budget"
        );
        assert!(
            http_payload.len() <= MAX_HTTP_RESPONSE_BODY_BYTES,
            "http ack of {} bytes must fit the response budget",
            http_payload.len()
        );
        assert!(
            frame_payload.len() <= MAX_SERVER_MESSAGE_BYTES,
            "frame ack of {} bytes must fit the server message budget",
            frame_payload.len()
        );
        let expected = ReportAck {
            server_time_ms: 1_700_000_000_000,
            actions,
            actions_revision: 9,
            report_interval_seconds: None,
            next_report_delay_ms: None,
        };

        let port = spawn_raw_server({
            let http_payload = http_payload.clone();
            move |tcp| {
                let mut io = ConnIo::new(Stream::plain(tcp));
                read_http_request(&mut io);
                write_http_ack(&mut io, &http_payload);
            }
        });
        let mut client = Client::connect(
            &format!("http://127.0.0.1:{port}"),
            &options("example-agent-01", &valid_token()),
        )
        .expect("http connect is lazy");
        assert_eq!(
            client
                .send_report(&crate::test_support::sample_report("example-agent-01"))
                .expect("max-size http ack accepted"),
            expected
        );

        let port = spawn_raw_server({
            let frame_payload = frame_payload.clone();
            move |mut tcp| {
                let _ = frame::read_frame(&mut tcp, None, PRE_AUTH_MAX_MESSAGE_BYTES)
                    .expect("read auth frame");
                let auth_ack = ServerMessage::Auth(Ack::ok(1_700_000_000_000));
                let payload = frame::encode_server_message(&auth_ack, 1024).expect("encode auth");
                frame::write_frame(&mut tcp, &payload, 1024).expect("write auth ack");
                let _ = frame::read_frame(&mut tcp, None, HARD_MAX_MESSAGE_BYTES)
                    .expect("read report frame");
                frame::write_frame(&mut tcp, &frame_payload, MAX_SERVER_MESSAGE_BYTES)
                    .expect("write max-size report ack");
            }
        });
        let mut client = Client::connect(
            &format!("tcp://127.0.0.1:{port}"),
            &options("example-agent-01", &valid_token()),
        )
        .expect("tcp connect");
        assert_eq!(
            client
                .send_report(&crate::test_support::sample_report("example-agent-01"))
                .expect("max-size tcp ack accepted"),
            expected
        );
    }
}
