//! Lanx 的连接层，提供自研长度前缀消息帧、HTTP/1.1、WebSocket 与可选 TLS 传输
//! 所有网络输入都按不可信数据处理，读取带固定上限与超时，鉴权先于上报处理
//!
//! Connection layer for Lanx, providing self-written length-prefixed message frames, HTTP/1.1, WebSocket and optional TLS transport
//! All network input is treated as untrusted, reads carry fixed limits and timeouts, and authentication runs before report handling

#![forbid(unsafe_code)]

mod async_io;
mod budget;
mod client;
mod endpoint;
mod error;
mod frame;
mod http;
mod server;
#[cfg(feature = "tls")]
mod tls;
mod transport;
mod ws;

#[cfg(test)]
mod test_support;

pub use client::{Client, ClientOptions, ReportAck};
pub use endpoint::{Endpoint, Scheme, parse_endpoint};
pub use error::ConnectError;
#[cfg(feature = "tls")]
pub use server::serve_tls;
#[cfg(feature = "tls")]
pub use server::serve_tls_until;
#[cfg(feature = "tls")]
pub use server::serve_tls_with_app;
#[cfg(feature = "tls")]
pub use server::serve_tls_with_app_resolver;
#[cfg(feature = "tls")]
pub use server::serve_tls_with_resolver_until;
pub use server::{
    AuthFn, HttpAppFn, HttpRequest, HttpResponse, ReportFn, ServerOptions, serve_plain,
    serve_plain_until, serve_plain_with_app,
};
#[cfg(feature = "tls")]
pub use tls::ReloadableCertResolver;

/// 认证后单条消息的硬上限（4 MiB），超过该值的声明在读取正文前被拒绝
/// Hard cap for one post-authentication message (4 MiB); larger declarations are rejected before reading the body
pub const HARD_MAX_MESSAGE_BYTES: usize = 4 * 1024 * 1024;

/// 认证后单条消息的默认上限（1 MiB）
/// Default limit for one post-authentication message (1 MiB)
pub const DEFAULT_MAX_MESSAGE_BYTES: usize = 1024 * 1024;

/// 认证前 TCP 帧、WebSocket 消息与 HTTP 请求头的固定上限（16 KiB）
/// Fixed limit for pre-authentication TCP frames, WebSocket messages and HTTP request heads (16 KiB)
pub const PRE_AUTH_MAX_MESSAGE_BYTES: usize = 16 * 1024;

/// 全局在途字节预算的默认值（64 MiB）
/// Default global in-flight byte budget (64 MiB)
pub const DEFAULT_MAX_INFLIGHT_BYTES: usize = 64 * 1024 * 1024;

/// 全局在途字节预算的硬上限（1 GiB）
/// Hard cap of the global in-flight byte budget (1 GiB)
pub const HARD_MAX_INFLIGHT_BYTES: usize = 1024 * 1024 * 1024;

/// HTTP 请求头与 WebSocket 握手请求头的读取上限（16 KiB）
/// Read limit for HTTP request heads and WebSocket handshake request heads (16 KiB)
pub const MAX_HTTP_HEADER_BYTES: usize = 16 * 1024;

/// 客户端读取 HTTP 响应头与 WebSocket 握手响应头的上限（8 KiB）
/// Limit for HTTP response heads and WebSocket handshake response heads read by the client (8 KiB)
pub const MAX_HTTP_RESPONSE_HEADER_BYTES: usize = 8 * 1024;

/// 客户端读取 HTTP 响应正文的上限（512 KiB），覆盖携带最多 256 条动作的上报确认
/// Limit for HTTP response bodies read by the client (512 KiB), covering report acknowledgements carrying up to 256 actions
pub const MAX_HTTP_RESPONSE_BODY_BYTES: usize = 512 * 1024;

/// 客户端读取服务端 TCP 帧或 WebSocket 消息的上限（512 KiB），覆盖携带最多 256 条动作的上报确认
/// Limit for server TCP frames or WebSocket messages read by the client (512 KiB), covering report acknowledgements carrying up to 256 actions
pub const MAX_SERVER_MESSAGE_BYTES: usize = 512 * 1024;

/// 默认 TCP 监听排队上限（backlog），缓解高并发突发建连时的 RST 拒连（尤其在 Windows 上）
/// Default TCP listen backlog to absorb high-concurrency connect bursts without RST refusals (especially on Windows)
pub const DEFAULT_LISTEN_BACKLOG: i32 = 4096;

/// 绑定 TCP 监听套接字并设置较大的连接排队上限，兼容 IPv4 与 IPv6
/// Bind a TCP listener with a larger accept backlog for both IPv4 and IPv6
pub fn bind_listener(address: std::net::SocketAddr) -> std::io::Result<std::net::TcpListener> {
    let domain = if address.is_ipv4() {
        socket2::Domain::IPV4
    } else {
        socket2::Domain::IPV6
    };
    let socket = socket2::Socket::new(domain, socket2::Type::STREAM, Some(socket2::Protocol::TCP))?;
    #[cfg(unix)]
    socket.set_reuse_address(true)?;
    #[cfg(windows)]
    socket.set_reuse_address(false)?;
    if address.is_ipv6() {
        let _ = socket.set_only_v6(true);
    }
    socket.bind(&address.into())?;
    socket.listen(DEFAULT_LISTEN_BACKLOG)?;
    Ok(socket.into())
}

/// 读取当前 Unix 毫秒时间戳，系统时钟早于纪元时返回 0
/// Read the current Unix timestamp in milliseconds; returns 0 when the clock is before the epoch
pub(crate) fn now_ms() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};

    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(duration) => u64::try_from(duration.as_millis()).unwrap_or(u64::MAX),
        Err(_) => 0,
    }
}
