//! 最小 HTTP/1.1 客户端编解码：只支持请求方需要的 GET 与 POST，响应头由 httparse 解析，同时接受 Content-Length、chunked 与连接关闭三种定界方式
//! Minimal HTTP/1.1 client codec: only the GET and POST needed by the caller, response headers parsed by httparse, accepting Content-Length, chunked and connection-close framing

use std::io::{self, Read};

use crate::error::AttemptError;

/// 响应头允许的最大字节数
/// Maximum number of bytes allowed for response headers
pub(crate) const MAX_HTTP_HEADER_BYTES: usize = 8 * 1024;
/// 响应头允许的最大条数
/// Maximum number of response headers
const MAX_HEADER_COUNT: usize = 64;
/// 单行响应头或 chunk 大小行的最大字节数
/// Maximum bytes for one response header line or chunk-size line
const MAX_LINE_BYTES: usize = 1024;

/// 解析后的 HTTP 响应头与按声明定界读出的响应体
/// Parsed HTTP response head together with the body read according to its framing
#[derive(Debug)]
pub(crate) struct HttpResponse {
    /// HTTP 状态码
    /// HTTP status code
    pub(crate) status: u16,
    /// 小写的 Content-Type，仅在响应携带时存在
    /// Lowercased Content-Type, present only when the response carries one
    pub(crate) content_type: Option<String>,
    /// 响应体字节
    /// Response body bytes
    pub(crate) body: Vec<u8>,
}

/// 编码一条使用 Connection: close 的 HTTP/1.1 请求；主机与目标来自已校验的端点或常量，不含换行
/// Encode an HTTP/1.1 request with Connection: close; host and target come from validated endpoints or constants and contain no line breaks
pub(crate) fn request_bytes(
    method: &str,
    target: &str,
    host: &str,
    content_type: Option<&str>,
    accept: Option<&str>,
    body: &[u8],
) -> Vec<u8> {
    let mut request = Vec::with_capacity(160 + body.len());
    request.extend_from_slice(method.as_bytes());
    request.push(b' ');
    request.extend_from_slice(target.as_bytes());
    request.extend_from_slice(b" HTTP/1.1\r\nHost: ");
    request.extend_from_slice(host.as_bytes());
    request.extend_from_slice(b"\r\n");
    if let Some(content_type) = content_type {
        request.extend_from_slice(b"Content-Type: ");
        request.extend_from_slice(content_type.as_bytes());
        request.extend_from_slice(b"\r\n");
    }
    if let Some(accept) = accept {
        request.extend_from_slice(b"Accept: ");
        request.extend_from_slice(accept.as_bytes());
        request.extend_from_slice(b"\r\n");
    }
    if !body.is_empty() {
        request.extend_from_slice(b"Content-Length: ");
        request.extend_from_slice(body.len().to_string().as_bytes());
        request.extend_from_slice(b"\r\n");
    }
    request.extend_from_slice(b"Connection: close\r\n\r\n");
    request.extend_from_slice(body);
    request
}

/// 读取并解析一条 HTTP 响应，响应体超过约定上限或使用了不支持的编码与定界方式时返回 InvalidResponse
/// Read and parse one HTTP response, returning InvalidResponse when the body exceeds the agreed limit or uses unsupported encodings or framing
pub(crate) fn read_response<R: Read>(
    reader: &mut R,
    max_body: usize,
) -> Result<HttpResponse, AttemptError> {
    let mut buffer: Vec<u8> = Vec::with_capacity(1024);
    let header_end = loop {
        if let Some(position) = find_header_end(&buffer) {
            break position + 4;
        }
        if buffer.len() >= MAX_HTTP_HEADER_BYTES {
            return Err(AttemptError::InvalidResponse);
        }
        let mut chunk = [0u8; 512];
        let read = read_some(reader, &mut chunk)?;
        if read == 0 {
            return Err(AttemptError::InvalidResponse);
        }
        buffer.extend_from_slice(&chunk[..read]);
    };
    if header_end - 4 > MAX_HTTP_HEADER_BYTES {
        return Err(AttemptError::InvalidResponse);
    }
    let header_bytes = &buffer[..header_end];
    let mut header_storage = [httparse::EMPTY_HEADER; MAX_HEADER_COUNT];
    let mut parsed = httparse::Response::new(&mut header_storage);
    match parsed.parse(header_bytes) {
        Ok(httparse::Status::Complete(consumed)) if consumed == header_end => {}
        _ => return Err(AttemptError::InvalidResponse),
    }
    let status = parsed.code.ok_or(AttemptError::InvalidResponse)?;
    if status < 200 {
        return Err(AttemptError::InvalidResponse);
    }

    let mut content_length: Option<usize> = None;
    let mut chunked = false;
    let mut transfer_encoding_seen = false;
    let mut content_type = None;
    for header in parsed.headers.iter() {
        let name = header.name;
        if name.eq_ignore_ascii_case("content-length") {
            if content_length.is_some() {
                return Err(AttemptError::InvalidResponse);
            }
            let value = std::str::from_utf8(header.value)
                .map_err(|_| AttemptError::InvalidResponse)?
                .trim();
            if value.is_empty()
                || value.len() > 18
                || !value.bytes().all(|byte| byte.is_ascii_digit())
            {
                return Err(AttemptError::InvalidResponse);
            }
            let length: usize = value.parse().map_err(|_| AttemptError::InvalidResponse)?;
            if length > max_body {
                return Err(AttemptError::InvalidResponse);
            }
            content_length = Some(length);
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            if transfer_encoding_seen {
                return Err(AttemptError::InvalidResponse);
            }
            transfer_encoding_seen = true;
            let value = std::str::from_utf8(header.value)
                .map_err(|_| AttemptError::InvalidResponse)?
                .trim();
            if value.eq_ignore_ascii_case("chunked") {
                chunked = true;
            } else if !value.eq_ignore_ascii_case("identity") {
                return Err(AttemptError::InvalidResponse);
            }
        } else if name.eq_ignore_ascii_case("content-type") {
            let value = std::str::from_utf8(header.value)
                .map_err(|_| AttemptError::InvalidResponse)?
                .trim();
            if value.is_empty() {
                return Err(AttemptError::InvalidResponse);
            }
            content_type = Some(value.to_ascii_lowercase());
        } else if name.eq_ignore_ascii_case("content-encoding") {
            let value = std::str::from_utf8(header.value)
                .map_err(|_| AttemptError::InvalidResponse)?
                .trim();
            if !value.eq_ignore_ascii_case("identity") {
                return Err(AttemptError::InvalidResponse);
            }
        }
    }
    if chunked && content_length.is_some() {
        return Err(AttemptError::InvalidResponse);
    }
    let leftover = &buffer[header_end..];
    let body = if chunked {
        read_chunked_body(reader, leftover, max_body)?
    } else if let Some(length) = content_length {
        let mut body = Vec::with_capacity(length);
        let mut body_buffer = BodyBuffer::new(reader, leftover);
        body_buffer.read_exact_append(length, &mut body, max_body)?;
        body
    } else {
        let mut body = Vec::new();
        let mut body_buffer = BodyBuffer::new(reader, leftover);
        body_buffer.read_to_end_limited(&mut body, max_body)?;
        body
    };
    Ok(HttpResponse {
        status,
        content_type,
        body,
    })
}

/// 在缓冲中查找响应头结束标记
/// Find the end-of-header marker in the buffer
fn find_header_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}

/// 读取 chunked 响应体，限制 chunk 大小行长度、trailer 数量与解码后的总长度
/// Read a chunked body, limiting chunk-size line length, trailer count and decoded total length
fn read_chunked_body<R: Read>(
    reader: &mut R,
    leftover: &[u8],
    max_body: usize,
) -> Result<Vec<u8>, AttemptError> {
    let mut buffer = BodyBuffer::new(reader, leftover);
    let mut body = Vec::new();
    let mut trailers = 0usize;
    loop {
        let line = buffer.read_line(MAX_LINE_BYTES)?;
        let size_part = line.split(|byte| *byte == b';').next().unwrap_or(&[]);
        let size_part = trim_ascii(size_part);
        if size_part.is_empty()
            || size_part.len() > 16
            || !size_part.iter().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(AttemptError::InvalidResponse);
        }
        let size_text =
            std::str::from_utf8(size_part).map_err(|_| AttemptError::InvalidResponse)?;
        let size =
            usize::from_str_radix(size_text, 16).map_err(|_| AttemptError::InvalidResponse)?;
        if size == 0 {
            loop {
                let trailer = buffer.read_line(MAX_LINE_BYTES)?;
                if trailer.is_empty() {
                    break;
                }
                trailers += 1;
                if trailers > MAX_HEADER_COUNT {
                    return Err(AttemptError::InvalidResponse);
                }
            }
            break;
        }
        buffer.read_exact_append(size, &mut body, max_body)?;
        let mut terminator = Vec::with_capacity(2);
        buffer.read_exact_append(2, &mut terminator, 2)?;
        if terminator != b"\r\n" {
            return Err(AttemptError::InvalidResponse);
        }
    }
    Ok(body)
}

/// 去掉字节切片首尾的 ASCII 空白
/// Trim ASCII whitespace from both ends of a byte slice
fn trim_ascii(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|byte| !byte.is_ascii_whitespace())
        .map_or(start, |index| index + 1);
    &bytes[start..end]
}

/// 从底层流读取一次，处理中断信号并把超时类错误归类为 Timeout
/// Read once from the underlying stream, retrying on interruption and classifying timeout-like errors as Timeout
fn read_some<R: Read>(reader: &mut R, buffer: &mut [u8]) -> Result<usize, AttemptError> {
    loop {
        match reader.read(buffer) {
            Ok(read) => return Ok(read),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) =>
            {
                return Err(AttemptError::Timeout);
            }
            Err(_) => return Err(AttemptError::Failed),
        }
    }
}

/// 响应体读取缓冲，先消费响应头之后已读入的字节，再按需从底层流补充
/// Response body read buffer that consumes bytes already read after the headers before pulling more from the stream
struct BodyBuffer<'a, R: Read> {
    reader: &'a mut R,
    data: Vec<u8>,
    start: usize,
}

impl<'a, R: Read> BodyBuffer<'a, R> {
    /// 用响应头之后的剩余字节初始化缓冲
    /// Initialize the buffer with the leftover bytes after the headers
    fn new(reader: &'a mut R, leftover: &[u8]) -> Self {
        Self {
            reader,
            data: leftover.to_vec(),
            start: 0,
        }
    }

    /// 补充一段新字节并返回读取长度，0 表示底层流已结束
    /// Pull another block of bytes and return its length, with 0 meaning the underlying stream reached its end
    fn pull(&mut self) -> Result<usize, AttemptError> {
        let mut chunk = [0u8; 4096];
        let read = read_some(self.reader, &mut chunk)?;
        if read > 0 {
            self.data.extend_from_slice(&chunk[..read]);
        }
        Ok(read)
    }

    /// 丢弃已消费的前缀，避免缓冲持续增长
    /// Drop the already consumed prefix so the buffer does not grow without bound
    fn compact(&mut self) {
        if self.start > 0 {
            self.data.drain(..self.start);
            self.start = 0;
        }
    }

    /// 读取固定字节数并追加到输出，总长度超过 max_total 时拒绝
    /// Read a fixed number of bytes and append them to the output, rejecting when the total would exceed max_total
    fn read_exact_append(
        &mut self,
        mut remaining: usize,
        out: &mut Vec<u8>,
        max_total: usize,
    ) -> Result<(), AttemptError> {
        if out.len().saturating_add(remaining) > max_total {
            return Err(AttemptError::InvalidResponse);
        }
        while remaining > 0 {
            if self.start < self.data.len() {
                let take = remaining.min(self.data.len() - self.start);
                out.extend_from_slice(&self.data[self.start..self.start + take]);
                self.start += take;
                remaining -= take;
            } else {
                self.data.clear();
                self.start = 0;
                let read = self.pull()?;
                if read == 0 {
                    return Err(AttemptError::InvalidResponse);
                }
            }
        }
        Ok(())
    }

    /// 读取到流结束，超过 max_total 时拒绝
    /// Read until the stream ends, rejecting when the total would exceed max_total
    fn read_to_end_limited(
        &mut self,
        out: &mut Vec<u8>,
        max_total: usize,
    ) -> Result<(), AttemptError> {
        if self.start < self.data.len() {
            let available = &self.data[self.start..];
            if out.len().saturating_add(available.len()) > max_total {
                return Err(AttemptError::InvalidResponse);
            }
            out.extend_from_slice(available);
            self.start = self.data.len();
        }
        loop {
            self.data.clear();
            self.start = 0;
            let read = self.pull()?;
            if read == 0 {
                return Ok(());
            }
            if out.len().saturating_add(read) > max_total {
                return Err(AttemptError::InvalidResponse);
            }
            out.extend_from_slice(&self.data[self.start..]);
            self.start = self.data.len();
        }
    }

    /// 读取以 CRLF 结尾的一行，返回不含 CRLF 的内容，超过 max_len 或未到行尾就结束时报错
    /// Read one CRLF-terminated line and return it without the CRLF, failing when it exceeds max_len or the stream ends mid-line
    fn read_line(&mut self, max_len: usize) -> Result<Vec<u8>, AttemptError> {
        loop {
            if let Some(offset) = self.data[self.start..]
                .windows(2)
                .position(|window| window == b"\r\n")
            {
                if offset > max_len {
                    return Err(AttemptError::InvalidResponse);
                }
                let line = self.data[self.start..self.start + offset].to_vec();
                self.start += offset + 2;
                return Ok(line);
            }
            if self.data.len() - self.start > max_len + 1 {
                return Err(AttemptError::InvalidResponse);
            }
            self.compact();
            let read = self.pull()?;
            if read == 0 {
                return Err(AttemptError::InvalidResponse);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn encodes_get_and_post_requests_with_minimal_headers() {
        let get = request_bytes(
            "GET",
            "/cdn-cgi/trace",
            "trace.example.test",
            None,
            Some("text/plain"),
            &[],
        );
        let text = String::from_utf8(get).unwrap();
        assert!(text.starts_with("GET /cdn-cgi/trace HTTP/1.1\r\n"));
        assert!(text.contains("Host: trace.example.test\r\n"));
        assert!(text.contains("Accept: text/plain\r\n"));
        assert!(text.contains("Connection: close\r\n\r\n"));
        assert!(!text.contains("Content-Length"));
        assert!(!text.contains("Content-Type"));

        let post = request_bytes(
            "POST",
            "/dns-query",
            "192.0.2.53",
            Some("application/dns-message"),
            Some("application/dns-message"),
            &[1, 2, 3],
        );
        let text = String::from_utf8(post.clone()).unwrap();
        assert!(text.starts_with("POST /dns-query HTTP/1.1\r\n"));
        assert!(text.contains("Content-Type: application/dns-message\r\n"));
        assert!(text.contains("Accept: application/dns-message\r\n"));
        assert!(text.contains("Content-Length: 3\r\n"));
        assert!(text.contains("Connection: close\r\n\r\n"));
        assert_eq!(&post[post.len() - 3..], &[1, 2, 3]);
    }

    #[test]
    fn reads_content_length_response_and_keeps_extra_bytes_out_of_body() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Type: application/dns-message\r\nContent-Length: 4\r\n\r\nabcd";
        let mut reader = Cursor::new(raw.as_slice());
        let response = read_response(&mut reader, 64).expect("response parses");
        assert_eq!(response.status, 200);
        assert_eq!(
            response.content_type.as_deref(),
            Some("application/dns-message")
        );
        assert_eq!(response.body, b"abcd");
    }

    #[test]
    fn reads_connection_close_and_chunked_responses() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nline=value\n";
        let mut reader = Cursor::new(raw.as_slice());
        let response = read_response(&mut reader, 64).expect("eof body parses");
        assert_eq!(response.body, b"line=value\n");

        let raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5;ext=1\r\nhello\r\n6\r\n world\r\n0\r\nX-Trailer: one\r\n\r\n";
        let mut reader = Cursor::new(raw.as_slice());
        let response = read_response(&mut reader, 64).expect("chunked body parses");
        assert_eq!(response.body, b"hello world");
    }

    #[test]
    fn rejects_malformed_unsupported_or_oversized_responses() {
        let cases: [(&[u8], usize); 8] = [
            (b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nabc", 64),
            (b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Length: 2\r\n\r\nab", 64),
            (b"HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip\r\n\r\nab", 64),
            (b"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: 2\r\n\r\nab", 64),
            (b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Length: 2\r\n\r\n2\r\nab\r\n0\r\n\r\n", 64),
            (b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nab", 64),
            (b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nab", 1),
            (b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n\r\n", 64),
        ];
        for (raw, max_body) in cases {
            let mut reader = Cursor::new(raw);
            let result = read_response(&mut reader, max_body);
            assert!(
                result.is_err(),
                "accepted {:?}",
                String::from_utf8_lossy(raw)
            );
        }

        let mut reader = Cursor::new(&b"HTTP/1.1 200 OK\r\nX: y\r\n"[..]);
        assert!(read_response(&mut reader, 64).is_err());

        let mut reader = Cursor::new(&b"not a response"[..]);
        assert!(read_response(&mut reader, 64).is_err());
    }

    #[test]
    fn maps_timeouts_to_timeout_failure() {
        struct TimingOut;
        impl Read for TimingOut {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::new(io::ErrorKind::TimedOut, "deadline"))
            }
        }
        let mut reader = TimingOut;
        assert_eq!(
            read_response(&mut reader, 64).unwrap_err(),
            AttemptError::Timeout
        );
    }
}
