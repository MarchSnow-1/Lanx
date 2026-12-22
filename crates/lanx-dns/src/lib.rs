//! Lanx 纯 IP 加密 DNS 解析与 Cloudflare trace 探测库
//!
//! 本 crate 只通过 IP 字面量连接解析器：DoH 端点的主机必须是 IP，DoT 与 DoQ 端点必须是 IP socket 地址，主机名端点在解析阶段即被拒绝，库内所有网络连接都由 IP 或 SocketAddr 构造，不会调用系统 DNS、hosts 或明文 bootstrap，也不会回退到明文 DNS
//!
//! 支持的传输与校验：DoH 使用 RFC 8484 的 application/dns-message 报文与 HTTP/1.1；DoT 使用 RFC 7858 的两字节长度前缀；DoQ 使用 RFC 9250 的 QUIC 双向流与 ALPN doq；三种传输都由 rustls 校验证书链，解析器端点以 IP 作为 TLS 服务端名称并按证书 IP SAN 校验，trace 请求以目标域名作为 TLS 服务端名称并按证书 DNS SAN 与 SNI 校验
//!
//! 给 `lanx-agent` 的稳定入口（`crate::` 即 `lanx_dns::`）：`parse_resolvers`、`default_resolvers`、`fetch_cloudflare_trace` 与 `TraceInfo { ip, region }`，完整签名见 crate README 与下方英文说明
//!
//! `parse_resolvers` 接收空的 `dns_resolvers` 配置时返回内置默认列表，条目数超过 [`MAX_RESOLVERS`] 时整体拒绝并返回 [`EndpointError::TooMany`]，`fetch_cloudflare_trace` 收到空切片时同样使用默认列表、收到超过上限的端点切片时返回 [`DnsError::TooManyResolvers`]；`TraceInfo::region` 已规范为大写 ASCII 字母或数字且长度为 2 到 8，`loc` 缺失或非法时返回错误，`ip` 可以缺失
//!
//! 本库是无状态的一次性探测：不缓存结果、不记住失败、不修改配置，启动探测、24 小时刷新、缓存与手动 region 覆盖由调用方负责；`timeout` 是解析与 trace 请求共享的总期限，超过 60 秒时按 60 秒处理
//!
//! 并发行为：解析器端点的 A 与 AAAA 查询按固定并发窗口发起（同时最多 [`MAX_CONCURRENT_RESOLVERS`] 个），任一有效应答中的地址加入 trace 队列并按固定并发窗口尝试（同时最多 [`MAX_CONCURRENT_TRACES`] 个，单次调用最多 [`MAX_TRACE_ATTEMPTS`] 个 trace 尝试），先返回的有效 trace 结果直接采用并继续等待补全地址族；解析与 trace 子线程显式使用 [`DNS_WORKER_STACK_BYTES`] 栈以控制启动期瞬时虚拟内存与并发占用；无效或失败的应答被忽略；探测返回时置位共享取消标志，其余 worker 在下一个连接或协议步骤前检查并退出，不再发送新请求、不再解析或回传结果，调用方不等待它们，阻塞中的 TLS/QUIC 读写仅受单次尝试期限（最长 4 秒）与总期限约束；`resolve_host` 同样按并发窗口发起查询并返回最先到达的有效应答（A 或 AAAA 之一）
//!
//! 已知边界：DoH 只实现 HTTP/1.1，只接受 HTTP/1.1 的端点可用，仅支持 HTTP/2 或 HTTP/3 的端点会在回退中被跳过；DoQ 只在证书携带对应 IP SAN 的服务上可用；不进行客户端 DNSSEC 验签，依赖加密传输与证书校验，响应中的 AD 位不作为验证结论
//!
//! Lanx pure-IP encrypted DNS resolution and Cloudflare trace probe library
//!
//! This crate connects to resolvers only through IP literals: DoH endpoint hosts must be IPs, DoT and DoQ endpoints must be IP socket addresses, host-name endpoints are rejected during parsing, and every network connection inside the library is built from an IP or SocketAddr, so it uses no system DNS, hosts file or plaintext bootstrap and does not fall back to plaintext DNS
//!
//! Supported transports and verification: DoH uses RFC 8484 application/dns-message messages over HTTP/1.1; DoT uses the RFC 7858 two-byte length prefix; DoQ uses RFC 9250 QUIC bidirectional streams with ALPN doq; all three verify the certificate chain through rustls, resolver endpoints use their IP as the TLS server name and are checked against the certificate IP SAN, while trace requests use the target host name as the TLS server name and are checked through the certificate DNS SAN and SNI
//!
//! Stable entry points for `lanx-agent` (`crate::` is `lanx_dns::`):
//!
//! ```text
//! pub fn parse_resolvers(inputs: &[String]) -> Result<Vec<ResolverEndpoint>, EndpointError>
//! pub fn default_resolvers() -> Vec<ResolverEndpoint>
//! pub fn fetch_cloudflare_trace(resolvers: &[ResolverEndpoint], timeout: Duration) -> Result<TraceInfo, DnsError>
//! pub struct TraceInfo { pub ip: Option<IpAddr>, pub region: String }
//! ```
//!
//! `parse_resolvers` returns the built-in defaults for an empty `dns_resolvers` configuration and rejects the whole list with [`EndpointError::TooMany`] when it has more than [`MAX_RESOLVERS`] entries; `fetch_cloudflare_trace` also uses the defaults for an empty slice and returns [`DnsError::TooManyResolvers`] for an endpoint slice above the limit; `TraceInfo::region` is normalized to 2 through 8 uppercase ASCII letters or digits, an absent or invalid `loc` returns an error, and `ip` may be absent
//!
//! This library probes once without state: it keeps no cache, remembers no failures and changes no configuration, so startup probing, 24-hour refresh, caching and manual region override belong to the caller; `timeout` is the total deadline shared by resolution and the trace request and is capped at 60 seconds
//!
//! Concurrency behavior: A and AAAA queries to resolver endpoints run inside a bounded concurrency window (at most [`MAX_CONCURRENT_RESOLVERS`] in flight), addresses from valid answers enter a trace queue and run inside a bounded window (at most [`MAX_CONCURRENT_TRACES`] in flight and at most [`MAX_TRACE_ATTEMPTS`] trace attempts per call), and the first valid trace result is adopted while remaining tasks finish collecting address families; resolver and trace worker threads explicitly use a [`DNS_WORKER_STACK_BYTES`] stack to bound startup memory; invalid or failed answers are ignored; when a probe returns it sets a shared cancellation flag, remaining workers check it before their next connect or protocol step and exit without sending new requests, parsing further or returning results, and the caller does not wait for them; blocking TLS/QUIC reads and writes are bounded only by the per-attempt deadline (at most 4 seconds) and the total deadline; `resolve_host` likewise runs queries inside a bounded window and returns the first valid answer to arrive (either A or AAAA)
//!
//! Known limits: DoH implements HTTP/1.1 only, so endpoints that accept HTTP/1.1 work while endpoints that require only HTTP/2 or HTTP/3 are skipped during fallback; DoQ works only on services whose certificate carries the matching IP SAN; client-side DNSSEC validation is not performed, relying on encrypted transport and certificate verification, and the AD bit in responses is not treated as a validation result

#![forbid(unsafe_code)]

mod dns;
mod doh;
mod doq;
mod dot;
mod endpoint;
mod error;
mod http;
mod tls;
mod trace;

#[cfg(test)]
mod test_support;

use std::borrow::Cow;
use std::collections::VecDeque;
use std::io::Write;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use hickory_proto::rr::{Name, RecordType};

pub use dns::ResolvedAddress;
pub use endpoint::{
    DEFAULT_DNS_TLS_PORT, DEFAULT_DOH_PORT, DnsProtocol, MAX_ENDPOINT_LEN, MAX_RESOLVERS,
    ResolverEndpoint, default_resolvers, parse_resolvers,
};
pub use error::{DnsError, EndpointError};
pub use trace::TraceInfo;

use crate::error::AttemptError;
use crate::tls::{TlsMode, TlsSettings};

/// trace 请求的目标域名
/// Target host of the trace request
const TRACE_HOST: &str = "www.cloudflare.com";
/// trace 请求的目标路径
/// Target path of the trace request
const TRACE_PATH: &str = "/cdn-cgi/trace";
/// trace 请求的目标端口
/// Target port of the trace request
const TRACE_PORT: u16 = 443;
/// 单次公开调用接受的最大超时时间
/// Maximum timeout accepted by one public call
const MAX_OPERATION_TIMEOUT: Duration = Duration::from_secs(60);
/// 单次解析器尝试的最大时间预算
/// Maximum time budget for one resolver attempt
const MAX_RESOLVER_ATTEMPT: Duration = Duration::from_secs(4);
/// 单次 trace 地址尝试的最大时间预算
/// Maximum time budget for one trace address attempt
const MAX_TRACE_ATTEMPT: Duration = Duration::from_secs(4);
/// 一次 fetch 探测中最多发起的 trace 地址尝试数，限制单个应答包含大量地址时的线程总数
/// Maximum number of trace address attempts started in one fetch probe, bounding total threads when one answer carries many addresses
const MAX_TRACE_ATTEMPTS: usize = 32;
/// 同时在飞的加密 DNS 解析线程上限，保留双解析器并发余量（每个端点含 A/AAAA 两条查询）同时避免启动期拉起过多线程
/// Upper bound of concurrent encrypted DNS resolver threads, keeping room for two resolvers (A/AAAA each) while avoiding excessive startup threads
const MAX_CONCURRENT_RESOLVERS: usize = 4;
/// 同时在飞的 trace 探测线程上限
/// Upper bound of concurrent trace probe threads
const MAX_CONCURRENT_TRACES: usize = 2;
/// DNS 解析与 trace 工作线程显式栈大小，保留充足余量以兼容 TLS 1.3、后量子密钥交换及较大证书链
/// Explicit stack size for DNS resolution and trace worker threads, keeping headroom for TLS 1.3, post-quantum key exchange and larger certificate chains
const DNS_WORKER_STACK_BYTES: usize = 512 * 1024;

/// 探测返回时置位共享取消标志，让其余并发尝试在下一个连接或协议步骤前看到取消
/// Sets the shared cancellation flag when a probe returns, so remaining concurrent attempts observe cancellation before their next connect or protocol step
struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// 读取共享取消标志，使用 Acquire 与置位侧的 Release 配对
/// Read the shared cancellation flag, pairing Acquire with the Release store on the setting side
pub(crate) fn is_cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Acquire)
}
/// 并发探测线程回传的事件
/// Event sent back by a concurrent probe thread
enum ProbeEvent {
    /// 一条 A 或 AAAA 查询的结果
    /// Result of one A or AAAA query
    Resolved(Result<Vec<ResolvedAddress>, AttemptError>),
    /// 一次 trace 地址尝试的结果
    /// Result of one trace address attempt
    Traced(Result<TraceInfo, AttemptError>),
}

/// 并发尝试共享的设置、取消标志与事件发送端
/// Settings, cancellation flag and event sender shared by concurrent attempts
struct ProbeContext {
    settings: TlsSettings,
    cancel: Arc<AtomicBool>,
    sender: mpsc::Sender<ProbeEvent>,
}

/// 通过纯 IP 加密 DNS 解析主机名的 A 与 AAAA 记录，返回带 TTL 的地址列表
///
/// 解析器列表为空时使用 [`default_resolvers`]；所有端点的 A 与 AAAA 查询同时发起，任一查询先返回有效地址即直接返回该应答中的地址（A 或 AAAA 之一，不等待另一类型与更慢的端点），无效或失败的应答被忽略并继续等待其他查询
/// Resolve the A and AAAA records of a host name through pure-IP encrypted DNS, returning addresses with TTL
///
/// An empty resolver list uses [`default_resolvers`]; A and AAAA queries to every endpoint are issued concurrently, and the first query that yields valid addresses returns its addresses immediately (A or AAAA, without waiting for the other type or slower endpoints), while invalid or failed answers are ignored and the remaining queries are awaited
pub fn resolve_host(
    host: &str,
    resolvers: &[ResolverEndpoint],
    timeout: Duration,
) -> Result<Vec<ResolvedAddress>, DnsError> {
    let name = dns::query_name(host)?;
    let timeout = timeout.min(MAX_OPERATION_TIMEOUT);
    if timeout.is_zero() {
        return Err(DnsError::ResolutionTimeout);
    }
    let settings = TlsSettings::builtin();
    let endpoints = endpoints_or_defaults(resolvers);
    if endpoints.len() > MAX_RESOLVERS {
        return Err(DnsError::TooManyResolvers);
    }
    let deadline = Instant::now() + timeout;
    resolve_with(&name, endpoints.as_ref(), deadline, &settings).map_err(resolve_error)
}

/// 通过纯 IP 加密 DNS 解析目标域名后连接其地址，获取 Cloudflare trace 中的公网 IP 与地区码
///
/// 所有端点的 A 与 AAAA 查询同时发起，任一有效应答中的地址会立即触发对应 IP 的 trace 请求，所有已解析出的 IP 也同时尝试，先返回的有效 trace 结果直接采用；无效或失败的 DNS 与 trace 应答被忽略并继续等待其他任务，所有任务共享 `timeout` 总期限；解析器列表为空时使用默认列表；`loc` 缺失或非法、响应格式非法、TLS 证书不匹配或 HTTP 状态非 200 都返回固定类别错误
/// Resolve the target host through pure-IP encrypted DNS and then connect to the resolved addresses to obtain the public IP and region code from the Cloudflare trace
///
/// A and AAAA queries to every endpoint are issued concurrently; addresses from any valid answer immediately start trace requests for those IPs, all resolved IPs are tried concurrently, and the first valid trace result is adopted; invalid or failed DNS and trace answers are ignored while other tasks continue, and every task shares the total `timeout`; an empty resolver list uses the defaults; a missing or invalid `loc`, a malformed body, a TLS certificate mismatch or a non-200 status each returns a fixed error category
pub fn fetch_cloudflare_trace(
    resolvers: &[ResolverEndpoint],
    timeout: Duration,
) -> Result<TraceInfo, DnsError> {
    let settings = TlsSettings::builtin();
    fetch_trace_with(
        resolvers, TRACE_HOST, TRACE_PORT, TRACE_PATH, timeout, &settings,
    )
}

/// 并发探测 IPv4 与 IPv6 出口的 Cloudflare trace 信息，任一地址族不可用时保留另一地址族结果
/// Probe Cloudflare trace over both IPv4 and IPv6 concurrently, keeping the available family when the other is unavailable
pub fn fetch_cloudflare_trace_dual(
    resolvers: &[ResolverEndpoint],
    timeout: Duration,
) -> Result<TraceInfo, DnsError> {
    let settings = TlsSettings::builtin();
    let cancel = Arc::new(AtomicBool::new(false));
    fetch_trace_with_shared(
        resolvers, TRACE_HOST, TRACE_PORT, TRACE_PATH, timeout, &settings, cancel, true,
    )
}

/// 在空解析器列表时展开内置默认列表，否则借用调用方列表
/// Expand an empty resolver list into the built-in defaults, otherwise borrow the caller list
fn endpoints_or_defaults(resolvers: &[ResolverEndpoint]) -> Cow<'_, [ResolverEndpoint]> {
    if resolvers.is_empty() {
        Cow::Owned(default_resolvers())
    } else {
        Cow::Borrowed(resolvers)
    }
}

/// 把内部尝试失败类别映射为解析阶段的公开错误类别
/// Map internal attempt failure categories to public resolution error categories
fn resolve_error(error: AttemptError) -> DnsError {
    match error {
        AttemptError::Timeout => DnsError::ResolutionTimeout,
        AttemptError::Failed | AttemptError::InvalidResponse => DnsError::ResolutionFailed,
    }
}

/// 发出一条地址查询并把结果送回事件通道，线程启动失败时返回 false
/// Issue one address query and send its result to the event channel, returning false when the thread cannot be started
fn spawn_resolve(
    name: &Name,
    endpoint: ResolverEndpoint,
    wire: Vec<u8>,
    record_type: RecordType,
    deadline: Instant,
    context: &ProbeContext,
) -> bool {
    let name = name.clone();
    let settings = context.settings.clone();
    let cancel = Arc::clone(&context.cancel);
    let attempt_sender = context.sender.clone();
    let attempt_deadline = (Instant::now() + MAX_RESOLVER_ATTEMPT).min(deadline);
    thread::Builder::new()
        .name("lanx-dns-resolve".to_owned())
        .stack_size(DNS_WORKER_STACK_BYTES)
        .spawn(move || {
            if is_cancelled(&cancel) {
                return;
            }
            let response =
                match exchange_wire(&endpoint, &wire, attempt_deadline, &settings, &cancel) {
                    Ok(response) => response,
                    Err(error) => {
                        if !is_cancelled(&cancel) {
                            let _ = attempt_sender.send(ProbeEvent::Resolved(Err(error)));
                        }
                        return;
                    }
                };
            if is_cancelled(&cancel) {
                return;
            }
            let result = dns::parse_response(&name, record_type, &response)
                .map_err(|_| AttemptError::InvalidResponse);
            if is_cancelled(&cancel) {
                return;
            }
            let _ = attempt_sender.send(ProbeEvent::Resolved(result));
        })
        .is_ok()
}

/// 发起到一个已解析 IP 的 trace 尝试并把结果送回事件通道，线程启动失败时返回 false
/// Start one trace attempt to a resolved IP and send its result to the event channel, returning false when the thread cannot be started
fn spawn_trace(
    ip: IpAddr,
    host: &str,
    port: u16,
    path: &str,
    deadline: Instant,
    context: &ProbeContext,
) -> bool {
    let host = host.to_owned();
    let path = path.to_owned();
    let settings = context.settings.clone();
    let cancel = Arc::clone(&context.cancel);
    let attempt_sender = context.sender.clone();
    let attempt_deadline = (Instant::now() + MAX_TRACE_ATTEMPT).min(deadline);
    thread::Builder::new()
        .name("lanx-dns-trace".to_owned())
        .stack_size(DNS_WORKER_STACK_BYTES)
        .spawn(move || {
            if is_cancelled(&cancel) {
                return;
            }
            let result = fetch_trace_from_address(
                ip,
                &host,
                port,
                &path,
                attempt_deadline,
                &settings,
                &cancel,
            );
            if is_cancelled(&cancel) {
                return;
            }
            let _ = attempt_sender.send(ProbeEvent::Traced(result));
        })
        .is_ok()
}

/// 并发发起所有端点的 A 与 AAAA 查询，先拿到有效地址的查询直接返回结果，其余任务按各自期限自行结束且结果被丢弃
/// Issue A and AAAA queries to every endpoint concurrently, return the result of the first query that yields valid addresses, and let the other tasks end at their own deadlines with their results discarded
fn resolve_with(
    name: &Name,
    endpoints: &[ResolverEndpoint],
    deadline: Instant,
    settings: &TlsSettings,
) -> Result<Vec<ResolvedAddress>, AttemptError> {
    let cancel = Arc::new(AtomicBool::new(false));
    resolve_with_shared(name, endpoints, deadline, settings, cancel)
}

/// 使用调用方持有的取消标志执行并发解析，返回时（无论成败或超时）由析构守卫置位取消标志，剩余 worker 在下一个连接或协议步骤前退出且不再回传结果
/// Run concurrent resolution with a caller-held cancellation flag; when it returns (success, failure or timeout) a drop guard sets the flag, so remaining workers exit before their next connect or protocol step and send no further results
fn resolve_with_shared(
    name: &Name,
    endpoints: &[ResolverEndpoint],
    deadline: Instant,
    settings: &TlsSettings,
    cancel: Arc<AtomicBool>,
) -> Result<Vec<ResolvedAddress>, AttemptError> {
    if endpoints.len() > MAX_RESOLVERS {
        return Err(AttemptError::Failed);
    }
    let _cancel_guard = CancelOnDrop(Arc::clone(&cancel));
    let (sender, receiver) = mpsc::channel::<ProbeEvent>();
    let context = ProbeContext {
        settings: settings.clone(),
        cancel: Arc::clone(&cancel),
        sender,
    };
    let mut resolve_queue: VecDeque<(ResolverEndpoint, Vec<u8>, RecordType)> = VecDeque::new();
    for endpoint in endpoints {
        for record_type in [RecordType::A, RecordType::AAAA] {
            let Ok(wire) = dns::build_query(name, record_type) else {
                continue;
            };
            resolve_queue.push_back((endpoint.clone(), wire, record_type));
        }
    }
    let mut pending = 0usize;
    let mut deadline_hit = false;
    let mut timeout_seen = false;
    loop {
        while pending < MAX_CONCURRENT_RESOLVERS {
            let Some((endpoint, wire, record_type)) = resolve_queue.pop_front() else {
                break;
            };
            if spawn_resolve(name, endpoint, wire, record_type, deadline, &context) {
                pending += 1;
            }
        }
        if pending == 0 {
            break;
        }
        let now = Instant::now();
        if now >= deadline {
            deadline_hit = true;
            break;
        }
        match receiver.recv_timeout(deadline - now) {
            Ok(ProbeEvent::Resolved(result)) => {
                pending -= 1;
                match result {
                    Ok(addresses) if !addresses.is_empty() => return Ok(addresses),
                    Ok(_) => {}
                    Err(AttemptError::Timeout) => timeout_seen = true,
                    Err(_) => {}
                }
            }
            Ok(ProbeEvent::Traced(_)) => {}
            Err(RecvTimeoutError::Timeout) => {
                deadline_hit = true;
                break;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    if deadline_hit || timeout_seen {
        Err(AttemptError::Timeout)
    } else {
        Err(AttemptError::Failed)
    }
}

/// 按端点协议分派到 DoH、DoT 或 DoQ 传输层，返回原始 DNS 响应报文
/// Dispatch to the DoH, DoT or DoQ transport by endpoint protocol and return the raw DNS response message
fn exchange_wire(
    endpoint: &ResolverEndpoint,
    query_wire: &[u8],
    deadline: Instant,
    settings: &TlsSettings,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, AttemptError> {
    match endpoint.protocol() {
        DnsProtocol::Doh => doh::exchange(endpoint, query_wire, deadline, settings, cancel),
        DnsProtocol::Dot => dot::exchange(endpoint, query_wire, deadline, settings, cancel),
        DnsProtocol::Doq => doq::exchange(endpoint, query_wire, deadline, settings, cancel),
    }
}

/// 使用给定设置完成一次 trace 探测；host、port 与 path 在公开入口固定为 Cloudflare 目标，测试入口可指向本机测试服务
/// Complete one trace probe with the given settings; host, port and path are fixed to the Cloudflare target in the public entry and can point to a local test service in the test entry
fn fetch_trace_with(
    resolvers: &[ResolverEndpoint],
    host: &str,
    port: u16,
    path: &str,
    timeout: Duration,
    settings: &TlsSettings,
) -> Result<TraceInfo, DnsError> {
    let cancel = Arc::new(AtomicBool::new(false));
    fetch_trace_with_shared(
        resolvers, host, port, path, timeout, settings, cancel, false,
    )
}

/// 使用调用方持有的取消标志执行 trace 探测，返回时由析构守卫置位取消标志；剩余解析与 trace worker 在下一个连接或协议步骤前退出且不再回传结果，最多发起 [`MAX_TRACE_ATTEMPTS`] 个 trace 地址尝试
/// Run a trace probe with a caller-held cancellation flag; a drop guard sets the flag on return, remaining resolution and trace workers exit before their next connect or protocol step and send no further results, and at most [`MAX_TRACE_ATTEMPTS`] trace address attempts are started
#[allow(clippy::too_many_arguments)]
fn fetch_trace_with_shared(
    resolvers: &[ResolverEndpoint],
    host: &str,
    port: u16,
    path: &str,
    timeout: Duration,
    settings: &TlsSettings,
    cancel: Arc<AtomicBool>,
    dual_stack: bool,
) -> Result<TraceInfo, DnsError> {
    let _cancel_guard = CancelOnDrop(Arc::clone(&cancel));
    let timeout = timeout.min(MAX_OPERATION_TIMEOUT);
    if timeout.is_zero() {
        return Err(DnsError::TraceTimeout);
    }
    let host = dns::validate_host(host)?;
    let name = dns::query_name(&host)?;
    let overall_deadline = Instant::now() + timeout;
    let endpoints = endpoints_or_defaults(resolvers);
    if endpoints.len() > MAX_RESOLVERS {
        return Err(DnsError::TooManyResolvers);
    }
    let (sender, receiver) = mpsc::channel::<ProbeEvent>();
    let context = ProbeContext {
        settings: settings.clone(),
        cancel: Arc::clone(&cancel),
        sender,
    };
    let mut resolve_queue: VecDeque<(ResolverEndpoint, Vec<u8>, RecordType)> = VecDeque::new();
    for endpoint in endpoints.as_ref() {
        for record_type in [RecordType::A, RecordType::AAAA] {
            let Ok(wire) = dns::build_query(&name, record_type) else {
                continue;
            };
            resolve_queue.push_back((endpoint.clone(), wire, record_type));
        }
    }
    let mut trace_queue: VecDeque<IpAddr> = VecDeque::new();
    let mut pending_resolution = 0usize;
    let mut pending_trace = 0usize;
    let mut seen_ips: Vec<IpAddr> = Vec::new();
    let mut attempted_trace = false;
    let mut resolution_timeout_seen = false;
    let mut trace_invalid_seen = false;
    let mut trace_timeout_seen = false;
    let mut deadline_hit = false;
    let mut trace_attempts = 0usize;
    let mut first_ip: Option<IpAddr> = None;
    let mut first_region: Option<String> = None;
    let mut collected_ipv4 = None;
    let mut collected_ipv6 = None;
    loop {
        while pending_resolution < MAX_CONCURRENT_RESOLVERS {
            let Some((endpoint, wire, record_type)) = resolve_queue.pop_front() else {
                break;
            };
            if spawn_resolve(
                &name,
                endpoint,
                wire,
                record_type,
                overall_deadline,
                &context,
            ) {
                pending_resolution += 1;
            }
        }
        while pending_trace < MAX_CONCURRENT_TRACES {
            let Some(ip) = trace_queue.pop_front() else {
                break;
            };
            if spawn_trace(ip, &host, port, path, overall_deadline, &context) {
                pending_trace += 1;
            }
        }
        if pending_resolution == 0 && pending_trace == 0 {
            break;
        }
        let now = Instant::now();
        if now >= overall_deadline {
            deadline_hit = true;
            break;
        }
        match receiver.recv_timeout(overall_deadline - now) {
            Ok(ProbeEvent::Resolved(result)) => {
                pending_resolution -= 1;
                match result {
                    Ok(addresses) => {
                        for address in addresses {
                            if seen_ips.contains(&address.ip) {
                                continue;
                            }
                            seen_ips.push(address.ip);
                            if trace_attempts >= MAX_TRACE_ATTEMPTS {
                                continue;
                            }
                            attempted_trace = true;
                            trace_attempts += 1;
                            trace_queue.push_back(address.ip);
                        }
                    }
                    Err(AttemptError::Timeout) => resolution_timeout_seen = true,
                    Err(_) => {}
                }
            }
            Ok(ProbeEvent::Traced(result)) => {
                pending_trace -= 1;
                match result {
                    Ok(info) => {
                        if !dual_stack {
                            return Ok(info);
                        }
                        if first_region.is_none() {
                            first_ip = info.ip;
                            first_region = Some(info.region);
                        }
                        if collected_ipv4.is_none() && info.ipv4.is_some() {
                            collected_ipv4 = info.ipv4;
                        }
                        if collected_ipv6.is_none() && info.ipv6.is_some() {
                            collected_ipv6 = info.ipv6;
                        }
                        if collected_ipv4.is_some() && collected_ipv6.is_some() {
                            return Ok(TraceInfo {
                                ip: first_ip,
                                ipv4: collected_ipv4,
                                ipv6: collected_ipv6,
                                region: first_region.unwrap_or_default(),
                            });
                        }
                    }
                    Err(AttemptError::InvalidResponse) => trace_invalid_seen = true,
                    Err(AttemptError::Timeout) => trace_timeout_seen = true,
                    Err(AttemptError::Failed) => {}
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                deadline_hit = true;
                break;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    if dual_stack && let Some(region) = first_region {
        return Ok(TraceInfo {
            ip: first_ip,
            ipv4: collected_ipv4,
            ipv6: collected_ipv6,
            region,
        });
    }
    if !attempted_trace {
        if deadline_hit || resolution_timeout_seen {
            Err(DnsError::ResolutionTimeout)
        } else {
            Err(DnsError::ResolutionFailed)
        }
    } else if trace_invalid_seen {
        Err(DnsError::TraceInvalid)
    } else if trace_timeout_seen || deadline_hit {
        Err(DnsError::TraceTimeout)
    } else {
        Err(DnsError::TraceConnectFailed)
    }
}

/// 连接一个已解析出的 IP，按目标域名做 TLS 校验并发送 HTTPS GET trace 请求
/// Connect to one resolved IP, verify TLS against the target host name and send the HTTPS GET trace request
fn fetch_trace_from_address(
    ip: IpAddr,
    host: &str,
    port: u16,
    path: &str,
    deadline: Instant,
    settings: &TlsSettings,
    cancel: &AtomicBool,
) -> Result<TraceInfo, AttemptError> {
    if is_cancelled(cancel) {
        return Err(AttemptError::Failed);
    }
    let server_name = tls::dns_server_name(host)?;
    let mut stream = tls::open_tls(
        TlsMode::Http11,
        SocketAddr::new(ip, port),
        server_name,
        deadline,
        settings,
    )?;
    if is_cancelled(cancel) {
        return Err(AttemptError::Failed);
    }
    let host_header = if port == TRACE_PORT {
        host.to_owned()
    } else {
        format!("{host}:{port}")
    };
    let request = http::request_bytes("GET", path, &host_header, None, Some("text/plain"), &[]);
    stream.write_all(&request).map_err(tls::map_io_error)?;
    stream.flush().map_err(tls::map_io_error)?;
    if is_cancelled(cancel) {
        return Err(AttemptError::Failed);
    }
    let response = http::read_response(&mut stream, trace::MAX_TRACE_BODY_BYTES)?;
    if is_cancelled(cancel) {
        return Err(AttemptError::Failed);
    }
    if response.status != 200 {
        return Err(AttemptError::Failed);
    }
    if let Some(content_type) = response.content_type.as_deref() {
        let media_type = content_type.split(';').next().unwrap_or("").trim();
        if !media_type.eq_ignore_ascii_case("text/plain") {
            return Err(AttemptError::Failed);
        }
    }
    let body = std::str::from_utf8(&response.body).map_err(|_| AttemptError::InvalidResponse)?;
    let info = trace::parse_trace(body).map_err(|_| AttemptError::InvalidResponse)?;
    if is_cancelled(cancel) {
        return Err(AttemptError::Failed);
    }
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{
        TestCa, doh_server, doq_server, dot_server, trace_server, trace_server_on,
    };

    fn name(host: &str) -> Name {
        dns::query_name(host).expect("valid name")
    }

    fn doh_endpoint(port: u16) -> ResolverEndpoint {
        ResolverEndpoint::parse(&format!("https://127.0.0.1:{port}/dns-query"))
            .expect("doh endpoint")
    }

    fn dot_endpoint(port: u16) -> ResolverEndpoint {
        ResolverEndpoint::parse(&format!("tls://127.0.0.1:{port}")).expect("dot endpoint")
    }

    fn doq_endpoint(port: u16) -> ResolverEndpoint {
        ResolverEndpoint::parse(&format!("quic://127.0.0.1:{port}")).expect("doq endpoint")
    }

    #[test]
    fn resolves_first_valid_answer_from_local_doh() {
        let ca = TestCa::new();
        let server = doh_server(
            &ca,
            vec![
                "192.0.2.53".parse().unwrap(),
                "2001:db8::53".parse().unwrap(),
            ],
            false,
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        let addresses = resolve_with(
            &name("www.example.test"),
            &[doh_endpoint(server.port())],
            deadline,
            &ca.settings(),
        )
        .expect("resolve through doh");
        // A 与 AAAA 查询并发，先返回的有效应答直接采用，因此结果只含该应答中的地址
        // A and AAAA queries run concurrently and the first valid answer is adopted, so the result contains only addresses from that answer
        assert_eq!(addresses.len(), 1);
        assert!(
            addresses[0].ip == "192.0.2.53".parse::<IpAddr>().unwrap()
                || addresses[0].ip == "2001:db8::53".parse::<IpAddr>().unwrap()
        );
    }

    #[test]
    fn resolves_through_local_doq_endpoint() {
        let ca = TestCa::new();
        let server = doq_server(&ca, vec!["2001:db8::53".parse().unwrap()]);
        let deadline = Instant::now() + Duration::from_secs(5);
        let addresses = resolve_with(
            &name("www.example.test"),
            &[doq_endpoint(server.port())],
            deadline,
            &ca.settings(),
        )
        .expect("resolve through doq");
        assert_eq!(addresses.len(), 1);
        assert_eq!(addresses[0].ip, "2001:db8::53".parse::<IpAddr>().unwrap());
    }

    #[test]
    fn falls_back_to_next_resolver_when_first_endpoint_is_unreachable() {
        let ca = TestCa::new();
        let failing = doh_server(&ca, Vec::new(), false);
        failing.set_status(503);
        let server = dot_server(&ca, vec!["192.0.2.53".parse().unwrap()]);
        let endpoints = [doh_endpoint(failing.port()), dot_endpoint(server.port())];
        let deadline = Instant::now() + Duration::from_secs(5);
        let addresses = resolve_with(
            &name("www.example.test"),
            &endpoints,
            deadline,
            &ca.settings(),
        )
        .expect("fallback resolves");
        assert_eq!(addresses.len(), 1);
        assert_eq!(addresses[0].ip, "192.0.2.53".parse::<IpAddr>().unwrap());
        assert!(server.request_count() >= 1);
    }

    #[test]
    fn resolve_returns_first_valid_answer_before_a_stalled_endpoint() {
        let ca = TestCa::new();
        let slow = dot_server(&ca, vec!["192.0.2.53".parse().unwrap()]);
        slow.stall();
        let fast = doh_server(&ca, vec!["192.0.2.54".parse().unwrap()], false);
        let endpoints = [dot_endpoint(slow.port()), doh_endpoint(fast.port())];
        let deadline = Instant::now() + Duration::from_secs(6);
        let started = Instant::now();
        let addresses = resolve_with(
            &name("www.example.test"),
            &endpoints,
            deadline,
            &ca.settings(),
        )
        .expect("fast endpoint resolves while the slow one stalls");
        let elapsed = started.elapsed();
        assert_eq!(addresses.len(), 1);
        assert_eq!(addresses[0].ip, "192.0.2.54".parse::<IpAddr>().unwrap());
        assert!(
            elapsed < Duration::from_secs(3),
            "resolution waited for the stalled endpoint: {elapsed:?}"
        );
    }

    #[test]
    fn resolve_returns_first_result_and_cancels_pending_workers() {
        let ca = TestCa::new();
        let slow = dot_server(&ca, vec!["192.0.2.53".parse().unwrap()]);
        slow.set_handshake_delay(Duration::from_millis(1000));
        let fast = doh_server(&ca, vec!["192.0.2.54".parse().unwrap()], false);
        let endpoints = [dot_endpoint(slow.port()), doh_endpoint(fast.port())];
        let cancel = Arc::new(AtomicBool::new(false));
        let deadline = Instant::now() + Duration::from_secs(5);
        let started = Instant::now();
        let addresses = resolve_with_shared(
            &name("www.example.test"),
            &endpoints,
            deadline,
            &ca.settings(),
            Arc::clone(&cancel),
        )
        .expect("fast endpoint resolves");
        let elapsed = started.elapsed();
        assert_eq!(addresses.len(), 1);
        assert_eq!(addresses[0].ip, "192.0.2.54".parse::<IpAddr>().unwrap());
        assert!(
            cancel.load(Ordering::Acquire),
            "cancellation flag is set when resolution returns"
        );
        assert!(
            elapsed < Duration::from_millis(700),
            "resolution waited for the delayed worker: {elapsed:?}"
        );
        // 慢端点的握手延迟结束后，被取消的 worker 不再发送 DNS 查询
        // After the slow endpoint handshake delay elapses, the cancelled worker sends no DNS query
        thread::sleep(Duration::from_millis(1300));
        assert_eq!(
            slow.request_count(),
            0,
            "cancelled resolver worker must not send its DNS query"
        );
    }

    #[test]
    fn resolve_ignores_invalid_answer_and_waits_for_valid_endpoint() {
        let ca = TestCa::new();
        let empty = doh_server(&ca, Vec::new(), false);
        let valid = dot_server(&ca, vec!["192.0.2.55".parse().unwrap()]);
        let endpoints = [doh_endpoint(empty.port()), dot_endpoint(valid.port())];
        let deadline = Instant::now() + Duration::from_secs(5);
        let addresses = resolve_with(
            &name("www.example.test"),
            &endpoints,
            deadline,
            &ca.settings(),
        )
        .expect("valid endpoint resolves");
        assert_eq!(addresses.len(), 1);
        assert_eq!(addresses[0].ip, "192.0.2.55".parse::<IpAddr>().unwrap());
    }

    #[test]
    fn reports_resolution_failure_without_echoing_names_or_addresses() {
        let ca = TestCa::new();
        let failing = doh_server(&ca, Vec::new(), false);
        failing.set_status(503);
        let endpoints = [doh_endpoint(failing.port())];
        let deadline = Instant::now() + Duration::from_secs(2);
        let error = resolve_with(
            &name("www.example.test"),
            &endpoints,
            deadline,
            &ca.settings(),
        )
        .expect_err("http 503 fails");
        assert_eq!(error, AttemptError::Failed);
        let rendered = resolve_error(error).to_string();
        assert_eq!(rendered, "encrypted DNS resolution failed");
        assert!(!rendered.contains("example.test"));
        assert!(!rendered.contains("127.0.0.1"));
    }

    #[test]
    fn resolves_zero_timeout_and_invalid_host_without_network_access() {
        assert_eq!(
            resolve_host("www.example.test", &[], Duration::ZERO),
            Err(DnsError::ResolutionTimeout)
        );
        assert_eq!(
            resolve_host("bad host", &[], Duration::from_secs(1)),
            Err(DnsError::InvalidHost)
        );
        assert_eq!(
            fetch_cloudflare_trace(&[], Duration::ZERO),
            Err(DnsError::TraceTimeout)
        );
    }

    #[test]
    fn fetch_trace_uses_secure_resolution_and_local_https_fixture() {
        let ca = TestCa::new();
        let trace_body = "fl=example\nh=trace.example.test\nip=198.51.100.7\nloc=us\n";
        let trace = trace_server(&ca, "trace.example.test", trace_body);
        let resolver = dot_server(&ca, vec!["127.0.0.1".parse().unwrap()]);
        let failing = doh_server(&ca, Vec::new(), false);
        failing.set_status(503);
        let endpoints = [doh_endpoint(failing.port()), dot_endpoint(resolver.port())];
        let info = fetch_trace_with(
            &endpoints,
            "trace.example.test",
            trace.port(),
            "/cdn-cgi/trace",
            Duration::from_secs(8),
            &ca.settings(),
        )
        .expect("trace fetched");
        assert_eq!(info.ip, Some("198.51.100.7".parse().unwrap()));
        assert_eq!(info.region, "US");
        assert_eq!(trace.request_count(), 1);
    }

    #[test]
    fn fetch_trace_does_not_wait_for_stalled_resolver() {
        let ca = TestCa::new();
        let trace = trace_server(&ca, "trace.example.test", "ip=198.51.100.7\nloc=US\n");
        let slow = dot_server(&ca, vec!["127.0.0.1".parse().unwrap()]);
        slow.stall();
        let fast = doh_server(&ca, vec!["127.0.0.1".parse().unwrap()], false);
        let endpoints = [dot_endpoint(slow.port()), doh_endpoint(fast.port())];
        let started = Instant::now();
        let info = fetch_trace_with(
            &endpoints,
            "trace.example.test",
            trace.port(),
            "/cdn-cgi/trace",
            Duration::from_secs(6),
            &ca.settings(),
        )
        .expect("fast resolver and trace win");
        let elapsed = started.elapsed();
        assert_eq!(info.ip, Some("198.51.100.7".parse().unwrap()));
        assert!(
            elapsed < Duration::from_secs(3),
            "trace waited for the stalled resolver: {elapsed:?}"
        );
    }

    #[test]
    fn fetch_trace_uses_first_valid_ip_while_another_ip_stalls() {
        let ca = TestCa::new();
        let trace = trace_server(&ca, "trace.example.test", "ip=198.51.100.7\nloc=US\n");
        let Some(stalled) = trace_server_on(
            &ca,
            "trace.example.test",
            "ip=203.0.113.9\nloc=DE\n",
            "127.0.0.2",
            trace.port(),
        ) else {
            // 部分平台默认不允许绑定 127.0.0.2，此时跳过同一端口的多地址场景
            // Some platforms do not allow binding 127.0.0.2 by default, so the multi-address scenario on one port is skipped there
            return;
        };
        stalled.stall();
        let resolver = dot_server(
            &ca,
            vec!["127.0.0.2".parse().unwrap(), "127.0.0.1".parse().unwrap()],
        );
        let endpoints = [dot_endpoint(resolver.port())];
        let started = Instant::now();
        let info = fetch_trace_with(
            &endpoints,
            "trace.example.test",
            trace.port(),
            "/cdn-cgi/trace",
            Duration::from_secs(6),
            &ca.settings(),
        )
        .expect("valid ip wins while the other stalls");
        let elapsed = started.elapsed();
        assert_eq!(info.ip, Some("198.51.100.7".parse().unwrap()));
        assert_eq!(info.region, "US");
        assert!(
            elapsed < Duration::from_secs(3),
            "trace waited for the stalled ip: {elapsed:?}"
        );
    }

    #[test]
    fn fetch_trace_ignores_invalid_ip_response_and_uses_valid_ip() {
        let ca = TestCa::new();
        let trace = trace_server(&ca, "trace.example.test", "ip=198.51.100.7\nloc=US\n");
        let Some(_invalid) = trace_server_on(
            &ca,
            "trace.example.test",
            "not a trace body",
            "127.0.0.2",
            trace.port(),
        ) else {
            // 部分平台默认不允许绑定 127.0.0.2，此时跳过同一端口的多地址场景
            // Some platforms do not allow binding 127.0.0.2 by default, so the multi-address scenario on one port is skipped there
            return;
        };
        let resolver = dot_server(
            &ca,
            vec!["127.0.0.2".parse().unwrap(), "127.0.0.1".parse().unwrap()],
        );
        let endpoints = [dot_endpoint(resolver.port())];
        let info = fetch_trace_with(
            &endpoints,
            "trace.example.test",
            trace.port(),
            "/cdn-cgi/trace",
            Duration::from_secs(6),
            &ca.settings(),
        )
        .expect("valid ip wins over an invalid response");
        assert_eq!(info.ip, Some("198.51.100.7".parse().unwrap()));
    }

    #[test]
    fn fetch_trace_cancels_pending_trace_workers_after_valid_result() {
        let ca = TestCa::new();
        let trace = trace_server(&ca, "trace.example.test", "ip=198.51.100.7\nloc=US\n");
        let Some(slow) = trace_server_on(
            &ca,
            "trace.example.test",
            "ip=203.0.113.9\nloc=DE\n",
            "127.0.0.2",
            trace.port(),
        ) else {
            // 部分平台默认不允许绑定 127.0.0.2，此时跳过同一端口的多地址场景
            // Some platforms do not allow binding 127.0.0.2 by default, so the multi-address scenario on one port is skipped there
            return;
        };
        slow.set_handshake_delay(Duration::from_millis(1000));
        let resolver = dot_server(
            &ca,
            vec!["127.0.0.2".parse().unwrap(), "127.0.0.1".parse().unwrap()],
        );
        let endpoints = [dot_endpoint(resolver.port())];
        let cancel = Arc::new(AtomicBool::new(false));
        let started = Instant::now();
        let info = fetch_trace_with_shared(
            &endpoints,
            "trace.example.test",
            trace.port(),
            "/cdn-cgi/trace",
            Duration::from_secs(6),
            &ca.settings(),
            Arc::clone(&cancel),
            false,
        )
        .expect("valid ip wins");
        let elapsed = started.elapsed();
        assert_eq!(info.ip, Some("198.51.100.7".parse().unwrap()));
        assert_eq!(info.region, "US");
        assert!(
            cancel.load(Ordering::Acquire),
            "cancellation flag is set when the trace probe returns"
        );
        assert!(
            elapsed < Duration::from_millis(700),
            "trace waited for the delayed worker: {elapsed:?}"
        );
        // 慢 trace 端点的握手延迟结束后，被取消的 worker 不再发送 HTTP 请求
        // After the slow trace endpoint handshake delay elapses, the cancelled worker sends no HTTP request
        thread::sleep(Duration::from_millis(1300));
        assert_eq!(
            slow.request_count(),
            0,
            "cancelled trace worker must not send its GET request"
        );
    }

    #[test]
    fn fetch_trace_rejects_invalid_body_and_untrusted_certificate() {
        let ca = TestCa::new();
        let trace = trace_server(&ca, "trace.example.test", "not a trace body");
        let resolver = dot_server(&ca, vec!["127.0.0.1".parse().unwrap()]);
        let endpoints = [dot_endpoint(resolver.port())];
        let error = fetch_trace_with(
            &endpoints,
            "trace.example.test",
            trace.port(),
            "/cdn-cgi/trace",
            Duration::from_secs(5),
            &ca.settings(),
        )
        .expect_err("invalid body fails");
        assert_eq!(error, DnsError::TraceInvalid);

        let untrusted_ca = TestCa::new();
        let bad_trace = trace_server(
            &untrusted_ca,
            "trace.example.test",
            "ip=198.51.100.7\nloc=US\n",
        );
        let resolver = dot_server(&ca, vec!["127.0.0.1".parse().unwrap()]);
        let endpoints = [dot_endpoint(resolver.port())];
        let error = fetch_trace_with(
            &endpoints,
            "trace.example.test",
            bad_trace.port(),
            "/cdn-cgi/trace",
            Duration::from_secs(5),
            &ca.settings(),
        )
        .expect_err("untrusted certificate fails");
        assert_eq!(error, DnsError::TraceConnectFailed);
    }

    #[test]
    fn fetch_trace_times_out_against_stalled_fixture() {
        let ca = TestCa::new();
        let trace = trace_server(&ca, "trace.example.test", "ip=198.51.100.7\nloc=US\n");
        trace.stall();
        let resolver = dot_server(&ca, vec!["127.0.0.1".parse().unwrap()]);
        let endpoints = [dot_endpoint(resolver.port())];
        let error = fetch_trace_with(
            &endpoints,
            "trace.example.test",
            trace.port(),
            "/cdn-cgi/trace",
            Duration::from_secs(1),
            &ca.settings(),
        )
        .expect_err("stalled trace fails");
        assert_eq!(error, DnsError::TraceTimeout);
    }
}
