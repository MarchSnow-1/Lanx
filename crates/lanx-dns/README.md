# lanx-dns

纯 IP 加密 DNS 解析与 Cloudflare trace 探测库，供 `lanx-agent` 在启动时与每 24 小时刷新时调用
Pure-IP encrypted DNS resolution and Cloudflare trace probe library, called by `lanx-agent` at startup and on its 24-hour refresh

## 给 agent-dev 的接口 / Interface for agent-dev

```rust
use std::time::Duration;

pub struct ResolverEndpoint { /* private */ }
impl ResolverEndpoint {
    /// `https://IP[:port][/path]`、`tls://IP[:port]`、`quic://IP[:port]`；主机不是 IP 字面量时拒绝
    pub fn parse(input: &str) -> Result<Self, EndpointError>;
    pub fn protocol(&self) -> DnsProtocol; // Doh | Dot | Doq
    pub fn ip(&self) -> std::net::IpAddr;
    pub fn port(&self) -> u16;
    pub fn path(&self) -> Option<&str>;    // 仅 DoH 返回路径，默认 /dns-query
}
impl std::str::FromStr for ResolverEndpoint { type Err = EndpointError; }
impl std::fmt::Display for ResolverEndpoint;

pub enum DnsProtocol { Doh, Dot, Doq }
pub const MAX_RESOLVERS: usize = 64;
pub fn default_resolvers() -> Vec<ResolverEndpoint>;
/// 空列表返回内置默认解析器；超过 64 条整体返回 TooMany；任意一项非法时整体返回错误，不静默丢弃
pub fn parse_resolvers(inputs: &[String]) -> Result<Vec<ResolverEndpoint>, EndpointError>;

/// 通过纯 IP 加密 DNS 解析目标域名后连接其地址，GET https://www.cloudflare.com/cdn-cgi/trace
pub fn fetch_cloudflare_trace(
    resolvers: &[ResolverEndpoint],
    timeout: Duration,
) -> Result<TraceInfo, DnsError>;
pub struct TraceInfo {
    pub ip: Option<std::net::IpAddr>, // trace 没有 ip= 行时为 None
    pub region: String,               // 已规范为大写 ASCII 字母或数字，长度 2..=8
}

/// 通用的纯 IP 加密 DNS A/AAAA 解析入口，附带 TTL
pub fn resolve_host(
    host: &str,
    resolvers: &[ResolverEndpoint],
    timeout: Duration,
) -> Result<Vec<ResolvedAddress>, DnsError>;
pub struct ResolvedAddress { pub ip: std::net::IpAddr, pub ttl_seconds: u32 }
```

`lanx-agent` 的 `dns_resolvers: Vec<String>` 可以直接传给 `parse_resolvers`，空列表展开为默认列表；`fetch_cloudflare_trace` 收到空切片时同样使用默认列表
The `dns_resolvers: Vec<String>` of `lanx-agent` can be passed directly to `parse_resolvers`, with an empty list expanding to the defaults; `fetch_cloudflare_trace` also uses the defaults when given an empty slice

`fetch_cloudflare_trace` 无状态：不缓存结果、不保存上次成功值、不读取配置，启动探测、24 小时刷新、缓存与手动 region 覆盖都由调用方实现；`timeout` 是解析与 trace 请求共享的总期限，超过 60 秒时按 60 秒处理，传入 `Duration::ZERO` 会立即返回超时类别
`fetch_cloudflare_trace` is stateless: it keeps no cache, remembers no last success and reads no configuration, so startup probing, 24-hour refresh, caching and manual region override are all implemented by the caller; `timeout` is the total deadline shared by resolution and the trace request, is capped at 60 seconds, and `Duration::ZERO` returns a timeout category immediately

并发行为与取消：所有解析器端点的 A 与 AAAA 查询同时发起，任一有效应答中的地址会立即触发这些 IP 的 trace 请求（继续等待其他解析应答以补全地址族）；已解析出的 IPv4 与 IPv6 地址同时尝试，单次调用最多 32 个 trace 尝试，先返回的有效 trace 结果直接采用并立即返回，无效或失败的应答被忽略；探测返回时（无论成败或超时）置位共享取消标志，其余 worker 在每个连接或协议步骤前检查并尽快退出，不再发送新查询或请求、不再解析或回传结果，调用方不等待它们；阻塞中的 TLS/QUIC 读写无法立即强制中断，受单次尝试期限（最长 4 秒）与总期限约束；`resolve_host` 同样并发发起所有查询并返回最先到达的有效应答（A 或 AAAA 之一）
Concurrency and cancellation: A and AAAA queries to every resolver endpoint are issued at the same time, addresses in any valid answer immediately trigger trace requests for those IPs (other resolution answers are still awaited to complete the address families); resolved IPv4 and IPv6 addresses are tried concurrently with at most 32 trace attempts per call, and the first valid trace result is adopted and returned immediately while invalid or failed answers are ignored; when a probe returns (success, failure or timeout) it sets a shared cancellation flag, and remaining workers check it before each connect or protocol step and exit as soon as possible without sending new queries or requests, parsing further or returning results, while the caller does not wait for them; blocking TLS/QUIC reads and writes cannot be interrupted immediately and are bounded by the per-attempt deadline (at most 4 seconds) and the total deadline; `resolve_host` likewise issues all queries concurrently and returns the first valid answer to arrive (either A or AAAA)

`EndpointError` 与 `DnsError` 都实现 `Display`、`Debug`、`Clone`、`PartialEq`、`Eq`、`std::error::Error`，Display 只输出固定文本，不包含 IP、域名、响应内容或 TLS 细节；`EndpointError` 包含端点格式错误与超限类别 `TooMany`；`DnsError` 的类别为 `InvalidHost`、`ResolutionFailed`、`ResolutionTimeout`、`TraceInvalid`、`TraceConnectFailed`、`TraceTimeout`、`TooManyResolvers`
`EndpointError` and `DnsError` both implement `Display`, `Debug`, `Clone`, `PartialEq`, `Eq` and `std::error::Error`, and Display prints only fixed text without IPs, host names, response content or TLS details; `EndpointError` covers endpoint format errors and the over-limit category `TooMany`; the `DnsError` categories are `InvalidHost`, `ResolutionFailed`, `ResolutionTimeout`, `TraceInvalid`, `TraceConnectFailed`, `TraceTimeout` and `TooManyResolvers`

## 传输与证书校验 / Transports and certificate verification

- DoH：RFC 8484，POST `application/dns-message`，HTTP/1.1，默认路径 `/dns-query`，支持 Content-Length、chunked 与连接关闭三种响应定界
- DoT：RFC 7858，TLS 上的两字节长度前缀
- DoQ：RFC 9250，QUIC 双向流，ALPN `doq`，查询 ID 固定为零；使用 quinn 0.11 与 rustls 0.23
- 三种传输都用 rustls 校验证书链，信任根为内置 webpki-roots，不读取系统证书库；解析器端点以 IP 作为 TLS 服务端名称并按证书 IP SAN 校验，不发送 SNI；trace 请求以目标域名作为 TLS 服务端名称，校验证书 DNS SAN 并发送 SNI；没有关闭校验的开关
- DoH 只实现 HTTP/1.1；仅接受 HTTP/2 或 HTTP/3 的 DoH 端点会在回退中被跳过
- 不进行客户端 DNSSEC 验签，也不把响应中的 AD 位当作验证结论；安全性来自加密传输与证书校验
- 解析器列表为空时使用内置默认列表（28 个端点，在 `MAX_RESOLVERS` 之内）；解析器数量上限为 64，`parse_resolvers` 与公开探测入口对超限输入整体拒绝；所有端点的 A 与 AAAA 查询并发发起，先到有效应答采用，trace 最多 32 个并发地址尝试；不按响应中的 TTL 做缓存，TTL 只随 `resolve_host` 的结果返回并限制在 24 小时以内
- 不调用系统 DNS、hosts 文件或明文 bootstrap：端点解析阶段拒绝主机名，库内所有连接都由 `IpAddr`/`SocketAddr` 构造，DNS 报文解析只使用 hickory-proto 的编解码，没有回退到明文 DNS 的路径

- DoH: RFC 8484, POST `application/dns-message` over HTTP/1.1, default path `/dns-query`, accepting Content-Length, chunked and connection-close response framing
- DoT: RFC 7858, two-byte length prefix over TLS
- DoQ: RFC 9250, QUIC bidirectional streams with ALPN `doq` and query ID fixed to zero, using quinn 0.11 and rustls 0.23
- All three verify the certificate chain through rustls with built-in webpki-roots and do not read the operating system trust store; resolver endpoints use their IP as the TLS server name and are checked against the certificate IP SAN without SNI; trace requests use the target host name as the TLS server name, verify the certificate DNS SAN and send SNI; there is no switch to disable verification
- DoH implements HTTP/1.1 only; DoH endpoints that require only HTTP/2 or HTTP/3 are skipped during fallback
- Client-side DNSSEC validation is not performed and the AD bit in responses is not treated as a validation result; security comes from encrypted transport and certificate verification
- An empty resolver list uses the built-in defaults (28 endpoints, within `MAX_RESOLVERS`); the resolver count limit is 64 and `parse_resolvers` and the public probe entries reject oversized input as a whole; A and AAAA queries to all endpoints are issued concurrently with the first valid answer adopted and at most 32 concurrent trace address attempts; TTL is not cached and is only returned with `resolve_host` results, capped at 24 hours
- No system DNS, hosts file or plaintext bootstrap is used: host names are rejected when parsing endpoints, every connection inside the library is built from an `IpAddr`/`SocketAddr`, DNS messages are parsed only through hickory-proto codecs, and there is no path that falls back to plaintext DNS

## 默认解析器 / Default resolvers

默认列表覆盖 Cloudflare、Google 与 Quad9 的主要 IPv4 与 IPv6 地址，并按各家公开提供的协议混排：Cloudflare 的 1.1.1.1/1.0.0.1 与 Google 的 8.8.8.8/8.8.4.4 提供 DoH 与 DoT，Quad9 的 9.9.9.9/149.112.112.112 提供 DoH、DoT 与 DoQ
The default list covers the main IPv4 and IPv6 addresses of Cloudflare, Google and Quad9, interleaved by the protocols each service publicly offers: Cloudflare 1.1.1.1/1.0.0.1 and Google 8.8.8.8/8.8.4.4 offer DoH and DoT, while Quad9 9.9.9.9/149.112.112.112 offers DoH, DoT and DoQ

DoQ 端点只在证书包含对应 IP SAN 时可用；DoH 端点走 HTTP/1.1；所有端点与协议并发尝试，不可用或无效的结果被忽略，直到先返回的有效结果到达或总期限用完
DoQ endpoints work only when their certificate carries the matching IP SAN; DoH endpoints use HTTP/1.1; all endpoints and protocols are tried concurrently, unavailable or invalid results are ignored, and the probe completes when the first valid result arrives or the total deadline is exhausted

## 测试 / Tests

`cargo test -p lanx-dns` 使用本机回环上的临时 CA 与 DoH/DoT/DoQ/trace 测试服务器覆盖真实请求路径，不需要外网；另覆盖端点校验、数量上限、DNS 报文校验、trace 解析、TTL 限制、超时、先返回取消与忽略无效应答
`cargo test -p lanx-dns` uses a temporary CA and DoH/DoT/DoQ/trace test servers on the loopback interface to cover the real request paths without external network access; it also covers endpoint validation, count limits, DNS message validation, trace parsing, TTL limits, timeouts, cancellation after the first return and ignoring invalid answers

## 依赖 / Dependencies

`hickory-proto`（DNS 报文编解码）与 `httparse`（HTTP 响应头解析）是协议解析依赖，`rustls`、`webpki-roots`、`quinn`、`tokio` 是加密与 QUIC 传输依赖；`rcgen` 仅用于测试证书，均为 MIT 或 Apache-2.0 兼容许可证
`hickory-proto` (DNS message codec) and `httparse` (HTTP response header parsing) are protocol-parsing dependencies, `rustls`, `webpki-roots`, `quinn` and `tokio` are crypto and QUIC transport dependencies, and `rcgen` is only used for test certificates; all are MIT or Apache-2.0 compatible licenses
