//! HTTP/1.1 报文解析与构造：严格头部校验、固定上限、拒绝冲突的 Content-Length 与 Transfer-Encoding
//! HTTP/1.1 message parsing and construction: strict header validation, fixed limits and rejection of conflicting Content-Length and Transfer-Encoding

use std::fmt;
use std::io::{self, Read, Write};

use crate::error::{ConnectError, io_error};

/// 健康检查响应体的固定 JSON
/// Fixed JSON body of the health check response
pub(crate) const HEALTH_BODY: &str = "{\"ok\":true,\"service\":\"lanx-server\"}";

/// HTTP App 回调要写出的响应
/// Response to write from the HTTP app callback
pub struct HttpResponse {
    /// 状态码，未知状态码的原因短语写为 Status
    /// Status code; unknown codes use Status as the reason phrase
    pub status: u16,
    /// Content-Type 字段值，含非法字符时回退为 application/octet-stream
    /// Value of the Content-Type field; values with invalid characters fall back to application/octet-stream
    pub content_type: String,
    /// 额外响应头，名称与值在写出前校验，非法项被忽略
    /// Extra response headers whose names and values are validated before writing; invalid entries are ignored
    pub headers: Vec<(String, String)>,
    /// 响应正文
    /// Response body
    pub body: Vec<u8>,
    /// 响应写出结束后执行的释放回调
    /// Release callback run after the response has been written
    release: Option<Box<dyn FnOnce() + Send>>,
}

impl fmt::Debug for HttpResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpResponse")
            .field("status", &self.status)
            .field("content_type", &self.content_type)
            .field("headers", &self.headers)
            .field("body", &self.body)
            .field("has_release", &self.release.is_some())
            .finish()
    }
}

impl HttpResponse {
    /// 创建带状态码、内容类型与正文的响应，初始没有额外响应头与释放回调
    /// Create a response with a status code, content type and body, initially without extra headers or a release callback
    pub fn new(status: u16, content_type: impl Into<String>, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            content_type: content_type.into(),
            headers: Vec::new(),
            body: body.into(),
            release: None,
        }
    }

    /// 追加一条额外响应头并返回自身
    /// Append one extra response header and return the response
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// 设置响应写完或写出失败后执行的释放回调，后一次调用会替换先前的回调
    /// Set a release callback run after the response write finishes or fails; a later call replaces the previous callback
    pub fn with_release<F: FnOnce() + Send + 'static>(mut self, release: F) -> Self {
        self.release = Some(Box::new(release));
        self
    }
}

/// 单个请求或响应允许的最大头部条数
/// Maximum number of header entries allowed in one request or response
const MAX_HEADER_COUNT: usize = 128;

/// 单个请求或响应目标的最大长度
/// Maximum length of a request or response target
const MAX_TARGET_LEN: usize = 2048;

/// 单个头部值的最大长度
/// Maximum length of one header value
const MAX_HEADER_VALUE_LEN: usize = 8192;

/// 头部读取失败的原因
/// Reasons a head read can fail
#[derive(Debug)]
pub(crate) enum HeadError {
    /// 对端在完整头部到达前关闭连接
    /// Peer closed the connection before a complete head arrived
    Eof,
    /// 头部超过读取上限
    /// Head exceeds the read limit
    TooLarge,
    /// 底层 I/O 错误
    /// Underlying I/O error
    Io(io::Error),
}

/// 把头部读取错误转换为对外的连接错误，不携带对端数据
/// Convert a head read error into a public connection error without peer data
pub(crate) fn head_error_to_connect(error: HeadError, context: &'static str) -> ConnectError {
    match error {
        HeadError::Eof => ConnectError::Io("connection closed before a complete http head"),
        HeadError::TooLarge => ConnectError::Protocol("http head exceeds the size limit"),
        HeadError::Io(error) => io_error(&error, context),
    }
}

/// 读取一个以空行结束的 HTTP 头部，initial 为已经读出的前缀字节，总长度不超过 max
/// Read an HTTP head terminated by an empty line; initial holds already read prefix bytes and the total length stays within max
pub(crate) fn read_head<R: Read>(
    reader: &mut R,
    initial: &[u8],
    max: usize,
) -> Result<Vec<u8>, HeadError> {
    let mut head = Vec::with_capacity(512);
    head.extend_from_slice(initial);
    if head.len() > max {
        return Err(HeadError::TooLarge);
    }
    if head.ends_with(b"\r\n\r\n") {
        return Ok(head);
    }
    let mut byte = [0u8; 1];
    loop {
        match reader.read(&mut byte) {
            Ok(0) => return Err(HeadError::Eof),
            Ok(_) => {
                head.push(byte[0]);
                if head.len() > max {
                    return Err(HeadError::TooLarge);
                }
                if head.ends_with(b"\r\n\r\n") {
                    return Ok(head);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(HeadError::Io(error)),
        }
    }
}

/// 保存规范化为小写名称与去空白值的头部集合
/// Header collection storing normalized lowercase names and whitespace-trimmed values
#[derive(Debug, Clone, Default)]
pub(crate) struct Headers {
    entries: Vec<(String, String)>,
}

impl Headers {
    /// 按名称（ASCII 大小写不敏感）返回全部头部值
    /// Return all header values for a name (ASCII case-insensitive)
    pub(crate) fn values<'a>(&'a self, name: &str) -> impl Iterator<Item = &'a str> + 'a {
        let wanted = name.to_ascii_lowercase();
        self.entries
            .iter()
            .filter(move |(entry_name, _)| *entry_name == wanted)
            .map(|(_, value)| value.as_str())
    }

    /// 统计名称匹配的头部条数
    /// Count header entries with a matching name
    pub(crate) fn count(&self, name: &str) -> usize {
        self.values(name).count()
    }

    /// 返回名称匹配的第一条头部值
    /// Return the first header value with a matching name
    pub(crate) fn first(&self, name: &str) -> Option<&str> {
        self.values(name).next()
    }

    /// 判断名称匹配的头部中是否有任一个逗号分隔 token 与目标相等（ASCII 大小写不敏感）
    /// Check whether any comma-separated token in matching headers equals the target (ASCII case-insensitive)
    pub(crate) fn contains_token(&self, name: &str, token: &str) -> bool {
        self.values(name).any(|value| {
            value
                .split(',')
                .any(|part| part.trim().eq_ignore_ascii_case(token))
        })
    }

    /// 按原始顺序返回全部头部，供 HTTP App 读取
    /// Return all headers in their original order for the HTTP app to read
    pub(crate) fn entries(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
    }

    /// 追加一条已校验的头部
    /// Append one validated header entry
    fn push(&mut self, name: String, value: String) {
        self.entries.push((name, value));
    }
}

/// 解析后的 HTTP 请求头
/// Parsed HTTP request head
#[derive(Debug, Clone)]
pub(crate) struct RequestHead {
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) query: Option<String>,
    pub(crate) headers: Headers,
}

/// 解析后的 HTTP 响应头
/// Parsed HTTP response head
#[derive(Debug, Clone)]
pub(crate) struct ResponseHead {
    pub(crate) status: u16,
    pub(crate) headers: Headers,
}

/// HTTP 头部解析失败的原因
/// Reasons HTTP head parsing can fail
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ParseError {
    /// 报文格式非法
    /// Message format is invalid
    BadRequest,
    /// HTTP 版本不是 1.1
    /// HTTP version is not 1.1
    VersionNotSupported,
}

/// 判断字节是否为 HTTP token 允许的字符
/// Check whether a byte is allowed in an HTTP token
fn is_token_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'-'
                | b'.'
                | b'^'
                | b'_'
                | b'`'
                | b'|'
                | b'~'
        )
}

/// 判断头部名称是否为非空 token
/// Check whether a header name is a non-empty token
pub(crate) fn is_valid_header_name(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(is_token_byte)
}

/// 判断头部值是否只含可见 ASCII、空格与水平制表符
/// Check whether a header value contains only visible ASCII, spaces and horizontal tabs
pub(crate) fn is_valid_header_value(value: &str) -> bool {
    value
        .bytes()
        .all(|byte| byte == b'\t' || (0x20..=0x7e).contains(&byte))
}

/// 解析若干头部行，拒绝空行、折叠行、非法名称与含控制字符或非 ASCII 的值
/// Parse header lines, rejecting empty lines, folded lines, invalid names and values with control or non-ASCII bytes
fn parse_header_lines<'a>(lines: impl Iterator<Item = &'a str>) -> Result<Headers, ParseError> {
    let mut headers = Headers::default();
    for line in lines {
        if headers.entries.len() >= MAX_HEADER_COUNT || line.is_empty() {
            return Err(ParseError::BadRequest);
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            return Err(ParseError::BadRequest);
        }
        let (name, value) = line.split_once(':').ok_or(ParseError::BadRequest)?;
        if name.is_empty() || name.len() > 64 || !name.bytes().all(is_token_byte) {
            return Err(ParseError::BadRequest);
        }
        let value = value.trim_matches(|character| character == ' ' || character == '\t');
        if value.len() > MAX_HEADER_VALUE_LEN {
            return Err(ParseError::BadRequest);
        }
        if !value
            .bytes()
            .all(|byte| byte == b'\t' || (0x20..=0x7e).contains(&byte))
        {
            return Err(ParseError::BadRequest);
        }
        headers.push(name.to_ascii_lowercase(), value.to_owned());
    }
    Ok(headers)
}

/// 解析 HTTP 请求头，只接受 HTTP/1.1 与以斜杠开头的 origin-form 目标，并把路径与原始查询串分开保存
/// Parse an HTTP request head, accepting only HTTP/1.1 and origin-form targets starting with a slash, storing the path and raw query separately
pub(crate) fn parse_request_head(bytes: &[u8]) -> Result<RequestHead, ParseError> {
    let text = std::str::from_utf8(bytes).map_err(|_| ParseError::BadRequest)?;
    let body = text
        .strip_suffix("\r\n\r\n")
        .ok_or(ParseError::BadRequest)?;
    let mut lines = body.split("\r\n");
    let request_line = lines.next().ok_or(ParseError::BadRequest)?;
    let mut parts = request_line.split(' ');
    let method = parts
        .next()
        .filter(|part| !part.is_empty())
        .ok_or(ParseError::BadRequest)?;
    let target = parts
        .next()
        .filter(|part| !part.is_empty())
        .ok_or(ParseError::BadRequest)?;
    let version = parts
        .next()
        .filter(|part| !part.is_empty())
        .ok_or(ParseError::BadRequest)?;
    if parts.next().is_some() {
        return Err(ParseError::BadRequest);
    }
    if method.len() > 16 || !method.bytes().all(is_token_byte) {
        return Err(ParseError::BadRequest);
    }
    if !version.starts_with("HTTP/") {
        return Err(ParseError::BadRequest);
    }
    if version != "HTTP/1.1" {
        return Err(ParseError::VersionNotSupported);
    }
    if target.len() > MAX_TARGET_LEN || !target.starts_with('/') {
        return Err(ParseError::BadRequest);
    }
    if !target.bytes().all(|byte| (0x21..=0x7e).contains(&byte)) {
        return Err(ParseError::BadRequest);
    }
    if target.contains('#') || target.contains('\\') {
        return Err(ParseError::BadRequest);
    }
    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path.to_owned(), Some(query.to_owned())),
        None => (target.to_owned(), None),
    };
    let headers = parse_header_lines(lines)?;
    Ok(RequestHead {
        method: method.to_owned(),
        path,
        query,
        headers,
    })
}

/// 解析 HTTP 响应头，只接受 HTTP/1.1 与三位状态码
/// Parse an HTTP response head, accepting only HTTP/1.1 and a three-digit status code
pub(crate) fn parse_response_head(bytes: &[u8]) -> Result<ResponseHead, ParseError> {
    let text = std::str::from_utf8(bytes).map_err(|_| ParseError::BadRequest)?;
    let body = text
        .strip_suffix("\r\n\r\n")
        .ok_or(ParseError::BadRequest)?;
    let mut lines = body.split("\r\n");
    let status_line = lines.next().ok_or(ParseError::BadRequest)?;
    let mut parts = status_line.splitn(3, ' ');
    let version = parts.next().ok_or(ParseError::BadRequest)?;
    let code = parts.next().ok_or(ParseError::BadRequest)?;
    let reason = parts.next().unwrap_or("");
    if version != "HTTP/1.1" {
        return Err(ParseError::BadRequest);
    }
    if code.len() != 3 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(ParseError::BadRequest);
    }
    let status: u16 = code.parse().map_err(|_| ParseError::BadRequest)?;
    if !(100..=599).contains(&status) {
        return Err(ParseError::BadRequest);
    }
    if !reason
        .bytes()
        .all(|byte| byte == b'\t' || (0x20..=0x7e).contains(&byte))
    {
        return Err(ParseError::BadRequest);
    }
    let headers = parse_header_lines(lines)?;
    Ok(ResponseHead { status, headers })
}

/// 解析 Content-Length 值，只接受十进制数字且不溢出 u64
/// Parse a Content-Length value, accepting only decimal digits without u64 overflow
pub(crate) fn parse_content_length(value: &str) -> Option<u64> {
    if value.is_empty() || value.len() > 19 || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse::<u64>().ok()
}

/// 状态码对应的原因短语
/// Reason phrase for a status code
pub(crate) fn status_text(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        101 => "Switching Protocols",
        102 => "Processing",
        103 => "Early Hints",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        203 => "Non-Authoritative Information",
        204 => "No Content",
        205 => "Reset Content",
        206 => "Partial Content",
        207 => "Multi-Status",
        208 => "Already Reported",
        226 => "IM Used",
        300 => "Multiple Choices",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        305 => "Use Proxy",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        407 => "Proxy Authentication Required",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        412 => "Precondition Failed",
        413 => "Payload Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        416 => "Range Not Satisfiable",
        417 => "Expectation Failed",
        418 => "I'm a teapot",
        421 => "Misdirected Request",
        422 => "Unprocessable Entity",
        423 => "Locked",
        424 => "Failed Dependency",
        425 => "Too Early",
        426 => "Upgrade Required",
        428 => "Precondition Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        451 => "Unavailable For Legal Reasons",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        506 => "Variant Also Negotiates",
        507 => "Insufficient Storage",
        508 => "Loop Detected",
        510 => "Not Extended",
        511 => "Network Authentication Required",
        _ => "Status",
    }
}

/// 格式化带 JSON 正文与固定 `Connection: close` 的 HTTP 响应头
/// Format an HTTP response head with JSON content type and a fixed `Connection: close`
pub(crate) fn format_http_response_head(
    status: u16,
    body_len: usize,
    extra_headers: &[(&str, &str)],
) -> String {
    let mut head = String::with_capacity(160);
    head.push_str("HTTP/1.1 ");
    head.push_str(&status.to_string());
    head.push(' ');
    head.push_str(status_text(status));
    head.push_str("\r\nContent-Type: application/json\r\nContent-Length: ");
    head.push_str(&body_len.to_string());
    head.push_str("\r\nConnection: close\r\n");
    for (name, value) in extra_headers {
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    head
}

/// 写出一条带 JSON 正文的 HTTP 响应，固定 `Connection: close` 并刷新
/// Write an HTTP response with a JSON body and a fixed `Connection: close`, then flush
pub(crate) fn write_http_response<W: Write>(
    writer: &mut W,
    status: u16,
    body: &[u8],
    extra_headers: &[(&str, &str)],
) -> io::Result<()> {
    let head = format_http_response_head(status, body.len(), extra_headers);
    writer.write_all(head.as_bytes())?;
    writer.write_all(body)?;
    writer.flush()
}

/// 判断响应头名称是否由连接层保留并统一写出
/// Tell whether a response header name is reserved and written by the connection layer
fn is_reserved_response_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "content-type" | "content-length" | "connection" | "transfer-encoding"
    )
}

/// 写出结束时执行释放回调的守卫，Drop 时调用一次持有的闭包
/// Guard that runs the release callback once when dropped at the end of writing
pub(crate) struct ReleaseOnDrop(Option<Box<dyn FnOnce() + Send>>);

impl ReleaseOnDrop {
    pub(crate) fn new(release: Option<Box<dyn FnOnce() + Send>>) -> Self {
        Self(release)
    }
}

impl Drop for ReleaseOnDrop {
    fn drop(&mut self) {
        if let Some(release) = self.0.take() {
            release();
        }
    }
}

/// 写出 HTTP App 的响应：状态行、受校验的额外头、固定连接头与正文，写完后释放响应持有的回调
/// Write an HTTP app response: the status line, validated extra headers, fixed connection headers and the body, releasing the callback held by the response once writing ends
/// 格式化 HTTP App 响应头，保留并统一写出 `Content-Type` / `Content-Length` / `Connection: close`
/// Format an HTTP app response head, normalizing reserved headers and writing `Connection: close`
pub(crate) fn format_app_response_head(
    status: u16,
    content_type: &str,
    headers: &[(String, String)],
    body_len: usize,
) -> String {
    let content_type = if is_valid_header_value(content_type) {
        content_type
    } else {
        "application/octet-stream"
    };
    let mut head = String::with_capacity(160);
    head.push_str("HTTP/1.1 ");
    head.push_str(&status.to_string());
    head.push(' ');
    head.push_str(status_text(status));
    head.push_str("\r\nContent-Type: ");
    head.push_str(content_type);
    head.push_str("\r\nContent-Length: ");
    head.push_str(&body_len.to_string());
    head.push_str("\r\nConnection: close\r\n");
    for (name, value) in headers {
        if !is_valid_header_name(name) || !is_valid_header_value(value) {
            continue;
        }
        if is_reserved_response_header(name) {
            continue;
        }
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    head
}

/// HTTP App 响应拆解后的各字段，供异步写出路径按顺序发送响应头、正文并释放回调
/// Fields of an HTTP App response after disassembly, used by the async writer to send headers, body and release hook in order
pub(crate) struct HttpResponseParts {
    pub(crate) status: u16,
    pub(crate) content_type: String,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Vec<u8>,
    pub(crate) release: Option<Box<dyn FnOnce() + Send>>,
}

impl HttpResponse {
    pub(crate) fn into_parts(self) -> HttpResponseParts {
        HttpResponseParts {
            status: self.status,
            content_type: self.content_type,
            headers: self.headers,
            body: self.body,
            release: self.release,
        }
    }
}

#[cfg(test)]
pub(crate) fn write_app_response<W: Write>(
    writer: &mut W,
    response: HttpResponse,
) -> io::Result<()> {
    let HttpResponse {
        status,
        content_type,
        headers,
        body,
        release,
    } = response;
    // 守卫在函数返回或提前出错时释放，成功路径上位于所有写入与刷新之后
    // The guard drops when the function returns or exits early on an error; on success it runs after every write and flush
    let _release = ReleaseOnDrop(release);
    let head = format_app_response_head(status, &content_type, &headers, body.len());
    writer.write_all(head.as_bytes())?;
    writer.write_all(&body)?;
    writer.flush()?;
    Ok(())
}

/// 读取响应正文；只支持 Content-Length 或连接关闭界定，拒绝 Transfer-Encoding，正文不超过 max
/// Read a response body delimited by Content-Length or connection close; Transfer-Encoding is rejected and the body stays within max
pub(crate) fn read_response_body<R: Read>(
    reader: &mut R,
    headers: &Headers,
    max: usize,
) -> Result<Vec<u8>, ConnectError> {
    if headers.count("transfer-encoding") > 0 {
        return Err(ConnectError::Protocol("transfer-encoding is not supported"));
    }
    let length_count = headers.count("content-length");
    if length_count > 1 {
        return Err(ConnectError::Protocol("conflicting content-length headers"));
    }
    if length_count == 1 {
        let Some(value) = headers.first("content-length") else {
            return Err(ConnectError::Protocol("invalid content-length header"));
        };
        let length = parse_content_length(value)
            .ok_or(ConnectError::Protocol("invalid content-length header"))?;
        if length > max as u64 {
            return Err(ConnectError::MessageTooLarge);
        }
        let length = usize::try_from(length).map_err(|_| ConnectError::MessageTooLarge)?;
        let mut body = vec![0u8; length];
        if length > 0 {
            reader
                .read_exact(&mut body)
                .map_err(|error| io_error(&error, "failed to read http response body"))?;
        }
        return Ok(body);
    }
    let mut body = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => {
                if body.len().saturating_add(read) > max {
                    return Err(ConnectError::MessageTooLarge);
                }
                body.extend_from_slice(&chunk[..read]);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(io_error(&error, "failed to read http response body")),
        }
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    fn request(text: &str) -> Result<RequestHead, ParseError> {
        parse_request_head(text.as_bytes())
    }

    #[test]
    fn parses_post_request_with_headers() {
        let head = request(
            "POST /api/v1/report HTTP/1.1\r\nHost: example.com\r\nAuthorization: Bearer example-token\r\nX-Lanx-Agent-Id: example-agent-01\r\nContent-Type: application/json\r\nContent-Length: 12\r\n\r\n",
        )
        .expect("parse valid request");
        assert_eq!(head.method, "POST");
        assert_eq!(head.path, lanx_proto::REPORT_PATH);
        assert_eq!(head.headers.count("host"), 1);
        assert_eq!(head.headers.first("content-length"), Some("12"));
        assert_eq!(
            head.headers.first("x-lanx-agent-id"),
            Some("example-agent-01"),
            "header lookup is case-insensitive"
        );
        assert_eq!(
            head.headers.first(lanx_proto::AGENT_ID_HEADER),
            Some("example-agent-01")
        );
    }

    #[test]
    fn parses_header_tokens_case_insensitively() {
        let head = request(
            "GET / HTTP/1.1\r\nHost: example.com\r\nConnection: keep-alive, Upgrade\r\nUpgrade: WebSocket\r\n\r\n",
        )
        .expect("parse request");
        assert!(head.headers.contains_token("connection", "upgrade"));
        assert!(head.headers.contains_token("upgrade", "websocket"));
        assert!(!head.headers.contains_token("upgrade", "h2c"));
    }

    #[test]
    fn rejects_injection_and_malformed_lines() {
        let cases = [
            "GET / HTTP/1.1\r\nHost: example.com\r\nX-Test: example\rvalue\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: example.com\r\nX-Test: example\nvalue\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: example.com\r\nX-Test: example\r\n continuation\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: example.com\r\nBad Name: example\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: example.com\r\nNoColon\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: example.com\r\n: empty-name\r\n\r\n",
            "GET  / HTTP/1.1\r\nHost: example.com\r\n\r\n",
            "GET / HTTP/1.1 extra\r\nHost: example.com\r\n\r\n",
            "GET /a b HTTP/1.1\r\nHost: example.com\r\n\r\n",
            "GET http://example.com/ HTTP/1.1\r\nHost: example.com\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: example.com\r\nX-Test: caf\u{e9}\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: example.com\r\nX-Test: \u{7f}\r\n\r\n",
        ];
        for case in cases {
            assert!(request(case).is_err(), "expected rejection for {case:?}");
        }
    }

    #[test]
    fn rejects_wrong_version_and_non_http_lines() {
        assert!(matches!(
            request("GET / HTTP/1.0\r\nHost: example.com\r\n\r\n"),
            Err(ParseError::VersionNotSupported)
        ));
        assert!(matches!(
            request("GET / HTTP/2.0\r\nHost: example.com\r\n\r\n"),
            Err(ParseError::VersionNotSupported)
        ));
        assert!(matches!(
            request("GET / NOTHTTP/1.1\r\nHost: example.com\r\n\r\n"),
            Err(ParseError::BadRequest)
        ));
        assert!(matches!(
            request("garbage\r\n\r\n"),
            Err(ParseError::BadRequest)
        ));
        assert!(matches!(
            request("GET / HTTP/1.1\r\nHost: example.com\r\n"),
            Err(ParseError::BadRequest)
        ));
    }

    #[test]
    fn rejects_too_many_headers() {
        let mut text = String::from("GET / HTTP/1.1\r\nHost: example.com\r\n");
        for index in 0..MAX_HEADER_COUNT {
            text.push_str(&format!("X-Example-{index}: example\r\n"));
        }
        text.push_str("\r\n");
        assert!(matches!(request(&text), Err(ParseError::BadRequest)));
    }

    #[test]
    fn read_head_enforces_limit_and_keeps_remainder() {
        let mut data = Vec::new();
        data.extend_from_slice(b"GET / HTTP/1.1\r\nHost: example.com\r\n\r\nBODY");
        let mut reader = std::io::BufReader::new(data.as_slice());
        let head = read_head(&mut reader, &[], 1024).expect("read head");
        assert_eq!(&head[..4], b"GET ");
        assert!(head.ends_with(b"\r\n\r\n"));
        let mut remainder = [0u8; 4];
        reader
            .read_exact(&mut remainder)
            .expect("read buffered remainder");
        assert_eq!(&remainder, b"BODY");

        let mut endless: &[u8] = b"GET / HTTP/1.1\r\nHost: example.com\r\n";
        assert!(matches!(
            read_head(&mut endless, &[], 8),
            Err(HeadError::TooLarge)
        ));
        let mut eof: &[u8] = b"";
        assert!(matches!(
            read_head(&mut eof, &[], 1024),
            Err(HeadError::Eof)
        ));
    }

    #[test]
    fn parses_content_length_strictly() {
        assert_eq!(parse_content_length("0"), Some(0));
        assert_eq!(parse_content_length("12345"), Some(12345));
        assert_eq!(parse_content_length(""), None);
        assert_eq!(parse_content_length("+1"), None);
        assert_eq!(parse_content_length("-1"), None);
        assert_eq!(parse_content_length("1 2"), None);
        assert_eq!(parse_content_length("abc"), None);
        assert_eq!(parse_content_length("99999999999999999999"), None);
        assert_eq!(parse_content_length(" 1"), None);
    }

    #[test]
    fn parses_response_head_and_rejects_bad_status() {
        let head = parse_response_head(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n")
            .expect("parse response");
        assert_eq!(head.status, 200);
        assert_eq!(head.headers.first("content-length"), Some("2"));
        assert!(parse_response_head(b"HTTP/1.1 20 OK\r\n\r\n").is_err());
        assert!(parse_response_head(b"HTTP/1.0 200 OK\r\n\r\n").is_err());
        assert!(parse_response_head(b"HTTP/1.1 700 OK\r\n\r\n").is_err());
        assert!(parse_response_head(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n").is_err());
    }

    #[test]
    fn response_body_reader_enforces_limits_and_rejects_te() {
        let headers = Headers {
            entries: vec![("content-length".to_owned(), "5".to_owned())],
        };
        let mut data: &[u8] = b"helloextra";
        assert_eq!(
            read_response_body(&mut data, &headers, 5).expect("read body"),
            b"hello"
        );
        let mut reader: &[u8] = b"helloextra";
        assert_eq!(
            read_response_body(&mut reader, &headers, 4).unwrap_err(),
            ConnectError::MessageTooLarge
        );
        let mut short: &[u8] = b"hel";
        assert!(read_response_body(&mut short, &headers, 5).is_err());

        let te = Headers {
            entries: vec![
                ("transfer-encoding".to_owned(), "chunked".to_owned()),
                ("content-length".to_owned(), "5".to_owned()),
            ],
        };
        let mut reader: &[u8] = b"hello";
        assert_eq!(
            read_response_body(&mut reader, &te, 100).unwrap_err(),
            ConnectError::Protocol("transfer-encoding is not supported")
        );

        let duplicate = Headers {
            entries: vec![
                ("content-length".to_owned(), "5".to_owned()),
                ("content-length".to_owned(), "5".to_owned()),
            ],
        };
        let mut reader: &[u8] = b"hello";
        assert_eq!(
            read_response_body(&mut reader, &duplicate, 100).unwrap_err(),
            ConnectError::Protocol("conflicting content-length headers")
        );

        let empty = Headers::default();
        let mut reader: &[u8] = b"body";
        assert_eq!(
            read_response_body(&mut reader, &empty, 100).expect("read to eof"),
            b"body"
        );
    }

    #[test]
    fn response_writer_sets_required_headers() {
        let mut output = Vec::new();
        write_http_response(&mut output, 405, b"{}", &[("Allow", "GET")]).expect("write response");
        let text = String::from_utf8(output).expect("utf8 response");
        assert!(text.starts_with("HTTP/1.1 405 Method Not Allowed\r\n"));
        assert!(text.contains("Content-Type: application/json\r\n"));
        assert!(text.contains("Content-Length: 2\r\n"));
        assert!(text.contains("Connection: close\r\n"));
        assert!(text.contains("Allow: GET\r\n"));
        assert!(text.ends_with("\r\n\r\n{}"));
    }

    #[test]
    fn parses_query_separately_from_path() {
        let head = parse_request_head(
            b"GET /api/v1/agents/example-agent-01/history?limit=120&example=1 HTTP/1.1\r\nHost: example\r\nX-Example: one\r\nX-Example: two\r\n\r\n",
        )
        .expect("parse request with query");
        assert_eq!(head.path, "/api/v1/agents/example-agent-01/history");
        assert_eq!(head.query.as_deref(), Some("limit=120&example=1"));
        let entries: Vec<(&str, &str)> = head.headers.entries().collect();
        assert!(entries.contains(&("x-example", "one")));
        assert!(entries.contains(&("x-example", "two")));

        let empty = request("GET /example? HTTP/1.1\r\nHost: example\r\n\r\n")
            .expect("parse request with an empty query");
        assert_eq!(empty.query.as_deref(), Some(""));

        let nested = request("GET /example?first=1?second=2 HTTP/1.1\r\nHost: example\r\n\r\n")
            .expect("parse request with a question mark inside the query");
        assert_eq!(nested.path, "/example");
        assert_eq!(nested.query.as_deref(), Some("first=1?second=2"));

        let plain =
            request("GET /example HTTP/1.1\r\nHost: example\r\n\r\n").expect("parse plain request");
        assert_eq!(plain.path, "/example");
        assert_eq!(plain.query, None);
    }

    #[test]
    fn status_phrases_cover_standard_codes_and_unknown_values() {
        assert_eq!(status_text(200), "OK");
        assert_eq!(status_text(201), "Created");
        assert_eq!(status_text(404), "Not Found");
        assert_eq!(status_text(418), "I'm a teapot");
        assert_eq!(status_text(503), "Service Unavailable");
        assert_eq!(status_text(599), "Status");
        assert_eq!(status_text(0), "Status");
    }

    #[test]
    fn app_response_writer_filters_headers_and_keeps_cookies() {
        let headers = vec![
            ("X-Example".to_owned(), "example".to_owned()),
            ("X-Bad\r\nX-Injected".to_owned(), "example".to_owned()),
            ("Bad Name".to_owned(), "example".to_owned()),
            (
                "X-CRLF".to_owned(),
                "example\r\nX-Injected: example".to_owned(),
            ),
            ("Content-Length".to_owned(), "999".to_owned()),
            ("Connection".to_owned(), "keep-alive".to_owned()),
            ("Transfer-Encoding".to_owned(), "chunked".to_owned()),
            ("Content-Type".to_owned(), "text/plain".to_owned()),
            (
                "Set-Cookie".to_owned(),
                "lanx_session=example-one; Path=/; HttpOnly".to_owned(),
            ),
            (
                "Set-Cookie".to_owned(),
                "lanx_session=example-two; Path=/; HttpOnly".to_owned(),
            ),
        ];
        let mut response = HttpResponse::new(201, "application/json", b"{\"ok\":true}".to_vec());
        response.headers = headers;
        let mut output = Vec::new();
        write_app_response(&mut output, response).expect("write app response");
        let text = String::from_utf8(output).expect("utf8 response");
        assert!(text.starts_with("HTTP/1.1 201 Created\r\n"));
        assert!(text.contains("Content-Type: application/json\r\n"));
        assert!(text.contains("Content-Length: 11\r\n"));
        assert!(text.contains("Connection: close\r\n"));
        assert!(text.contains("X-Example: example\r\n"));
        assert!(!text.contains("X-Bad"));
        assert!(!text.contains("Bad Name"));
        assert!(!text.contains("X-CRLF"));
        assert!(!text.contains("X-Injected"));
        assert!(!text.contains("999"));
        assert!(!text.contains("keep-alive"));
        assert!(!text.contains("chunked"));
        assert_eq!(text.matches("Set-Cookie: ").count(), 2);
        assert!(text.ends_with("\r\n\r\n{\"ok\":true}"));
    }

    #[test]
    fn app_response_writer_sanitizes_status_and_content_type() {
        let mut output = Vec::new();
        write_app_response(
            &mut output,
            HttpResponse::new(
                599,
                "text/plain\r\nX-Injected: example",
                b"example".to_vec(),
            ),
        )
        .expect("write app response");
        let text = String::from_utf8(output).expect("utf8 response");
        assert!(text.starts_with("HTTP/1.1 599 Status\r\n"));
        assert!(text.contains("Content-Type: application/octet-stream\r\n"));
        assert!(!text.contains("X-Injected"));

        let mut output = Vec::new();
        write_app_response(
            &mut output,
            HttpResponse::new(999, "text/plain", b"example".to_vec()),
        )
        .expect("write app response with an out-of-range status");
        let text = String::from_utf8(output).expect("utf8 response");
        assert!(text.starts_with("HTTP/1.1 999 Status\r\n"));
    }

    #[test]
    fn app_response_release_runs_after_a_successful_write_once() {
        let released = Arc::new(AtomicBool::new(false));
        let calls = Arc::new(AtomicUsize::new(0));
        let release_released = Arc::clone(&released);
        let release_calls = Arc::clone(&calls);
        let response = HttpResponse::new(200, "text/plain", b"example".to_vec())
            .with_header("X-Example", "example")
            .with_release(move || {
                release_released.store(true, Ordering::SeqCst);
                release_calls.fetch_add(1, Ordering::SeqCst);
            })
            .with_header("X-Second", "example");

        struct ObservingWriter<'a> {
            output: Vec<u8>,
            released: &'a AtomicBool,
            calls: &'a AtomicUsize,
        }

        impl Write for ObservingWriter<'_> {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                assert!(
                    !self.released.load(Ordering::SeqCst),
                    "the release hook must not run before a write finishes"
                );
                assert_eq!(self.calls.load(Ordering::SeqCst), 0);
                self.output.extend_from_slice(buf);
                Ok(buf.len())
            }

            fn flush(&mut self) -> io::Result<()> {
                assert!(
                    !self.released.load(Ordering::SeqCst),
                    "the release hook must not run before flush finishes"
                );
                assert_eq!(self.calls.load(Ordering::SeqCst), 0);
                Ok(())
            }
        }

        let mut writer = ObservingWriter {
            output: Vec::new(),
            released: &released,
            calls: &calls,
        };
        write_app_response(&mut writer, response).expect("write response with a release hook");
        assert!(
            released.load(Ordering::SeqCst),
            "the release hook must run after the response has been written"
        );
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "the release hook must run exactly once"
        );
        let text = String::from_utf8(writer.output).expect("utf8 response");
        assert!(text.ends_with("\r\n\r\nexample"));
        assert!(text.contains("X-Example: example\r\n"));
        assert!(text.contains("X-Second: example\r\n"));
    }

    #[test]
    fn app_response_release_runs_after_a_failed_write_once() {
        struct FailingWriter {
            allowed_writes: usize,
            fail_flush: bool,
        }

        impl Write for FailingWriter {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                if self.allowed_writes == 0 {
                    return Err(io::Error::other("example write failure"));
                }
                self.allowed_writes -= 1;
                Ok(buf.len())
            }

            fn flush(&mut self) -> io::Result<()> {
                if self.fail_flush {
                    Err(io::Error::other("example flush failure"))
                } else {
                    Ok(())
                }
            }
        }

        let cases = [
            (0, false, "head write failure"),
            (1, false, "body write failure"),
            (2, true, "flush failure"),
        ];
        for (allowed_writes, fail_flush, label) in cases {
            let released = Arc::new(AtomicBool::new(false));
            let calls = Arc::new(AtomicUsize::new(0));
            let release_released = Arc::clone(&released);
            let release_calls = Arc::clone(&calls);
            let response =
                HttpResponse::new(200, "text/plain", b"example".to_vec()).with_release(move || {
                    release_released.store(true, Ordering::SeqCst);
                    release_calls.fetch_add(1, Ordering::SeqCst);
                });
            let mut writer = FailingWriter {
                allowed_writes,
                fail_flush,
            };
            let error = write_app_response(&mut writer, response).expect_err(label);
            assert_eq!(error.kind(), io::ErrorKind::Other, "{label}");
            assert!(
                released.load(Ordering::SeqCst),
                "the release hook must run after a write failure: {label}"
            );
            assert_eq!(
                calls.load(Ordering::SeqCst),
                1,
                "the release hook must run exactly once after a write failure: {label}"
            );
        }
    }
}
