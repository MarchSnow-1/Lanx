//! 本地服务探测：按服务端确认中的动作列表计划 HTTP、HTTPS、TCP 与 ICMP 探测，结果进入下一次上报；所有目标主机名解析都经过有并发上限的解析器并只在动作 timeout_ms 截止时间内等待，整体连接与探测受该超时约束，慢解析或慢目标不会阻塞主循环；ICMP 依赖操作系统允许创建 ICMP socket，缺少权限或平台不支持时探测返回 ok=false 与固定文案，不终止进程；HTTP(S) 探测只读取状态行与受上限约束的响应头，不读取响应体且关闭重定向
//!
//! Local service probing schedules HTTP, HTTPS, TCP and ICMP probes from actions returned in report acknowledgements and includes results in the next report; all target hostname resolution goes through a concurrency-bounded resolver and waits only until the action timeout_ms deadline, keeping every connect and probe within that timeout so slow resolutions or targets do not block the main loop; ICMP relies on the operating system allowing ICMP sockets, and when permissions are missing or the platform does not support them the probe returns ok=false with fixed text instead of terminating the process; HTTP(S) probes read only the status line and size-bounded response headers, skip the response body and disable redirects

use std::collections::{BTreeMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lanx_proto::{
    MAX_SERVICE_ACTIONS, MAX_SERVICE_ID_LEN, MAX_SERVICE_LATENCY_MS, MAX_SERVICE_RESULTS,
    ServiceAction, ServiceProbeResult, is_valid_service_id,
};

/// 同时运行的服务探测线程上限
/// Upper bound on concurrently running service probe threads
const MAX_IN_FLIGHT_PROBES: usize = 8;
/// 常驻探测工作线程数量，按需启动并复用线程避免每次探测创建与销毁线程栈
/// Number of persistent probe worker threads started on demand and reused to avoid spawning and tearing down thread stacks on every probe
const PROBE_WORKER_THREADS: usize = 2;
/// 探测调度线程的栈大小
/// Stack size of the probe scheduler thread
const PROBE_WORKER_STACK_BYTES: usize = 256 * 1024;
/// 单个探测工作线程的栈大小，保留充足余量以兼容 HTTPS/TLS 握手与较大证书链
/// Stack size of one probe worker thread, keeping headroom for HTTPS/TLS handshakes and larger certificate chains
const PROBE_THREAD_STACK_BYTES: usize = 512 * 1024;
/// 一次主机名解析最多尝试的地址数量
/// Maximum number of addresses tried from one hostname resolution
const MAX_RESOLVED_ADDRESSES: usize = 8;
/// 单个固定失败文案的最大长度
/// Maximum length of one fixed failure message
const MAX_MESSAGE_BYTES: usize = lanx_proto::MAX_SERVICE_MESSAGE_LEN;
/// 同时进行的系统 DNS 解析上限，达到上限后的调用在动作截止时间内等待空位
/// Upper bound on concurrent system DNS resolutions; callers wait for a slot until the action deadline once the limit is reached
const MAX_CONCURRENT_DNS_LOOKUPS: usize = 4;
/// 系统 DNS 解析线程的栈大小
/// Stack size of a system DNS lookup thread
const DNS_LOOKUP_THREAD_STACK_BYTES: usize = 256 * 1024;
/// HTTP(S) 探测允许读取的响应头上限
/// Upper bound on response headers read by an HTTP(S) probe
const MAX_PROBE_RESPONSE_HEADER_BYTES: usize = 16 * 1024;
/// HTTP(S) 探测输入缓冲区上限
/// Upper bound on the HTTP(S) probe input buffer
const MAX_PROBE_INPUT_BUFFER_BYTES: usize = 16 * 1024;
/// HTTP(S) 探测输出缓冲区上限
/// Upper bound on the HTTP(S) probe output buffer
const MAX_PROBE_OUTPUT_BUFFER_BYTES: usize = 8 * 1024;
/// HTTP(S) 客户端解析器单次等待上限，避免未显式设置超时的调用无限等待
/// Upper bound of one resolver wait in the HTTP(S) client, keeping calls without an explicit timeout bounded
const MAX_HTTP_RESOLVE_BUDGET: Duration = Duration::from_secs(30);

/// 主机名解析失败的固定分类
/// Fixed categories of hostname resolution failure
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResolveError {
    /// 在截止时间内未完成解析或未取得解析槽位
    /// Resolution or slot acquisition did not finish before the deadline
    Timeout,
    /// 解析返回错误、空结果或解析线程启动失败
    /// Resolution returned an error or empty result, or the lookup thread failed to start
    Failed,
}

/// 主机名解析抽象，实现按截止时间等待并在超时时返回 Timeout
/// Hostname resolution abstraction; implementations wait until the deadline and return Timeout when it expires
trait HostResolver: std::fmt::Debug + Send + Sync + 'static {
    /// 在截止时间内把主机解析为套接字地址，IP 字面量走快速路径
    /// Resolve a host into socket addresses before the deadline, using a fast path for IP literals
    fn resolve(
        &self,
        host: &str,
        port: u16,
        deadline: Instant,
    ) -> Result<Vec<SocketAddr>, ResolveError>;
}

/// 共享 DNS 并发槽位与条件变量
/// Shared DNS concurrency slots and condition variable
#[derive(Debug)]
struct DnsLimits {
    in_use: Mutex<usize>,
    available: Condvar,
    max: usize,
}

impl DnsLimits {
    /// 创建并发上限至少为 1 的槽位集合
    /// Create a slot set with a concurrency limit of at least 1
    fn new(max: usize) -> Arc<Self> {
        Arc::new(Self {
            in_use: Mutex::new(0),
            available: Condvar::new(),
            max: max.max(1),
        })
    }

    /// 在截止时间前取得一个槽位，超时返回 None
    /// Acquire one slot before the deadline, returning None on timeout
    fn acquire(self: &Arc<Self>, deadline: Instant) -> Option<DnsPermit> {
        let mut in_use = self
            .in_use
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        loop {
            if *in_use < self.max {
                *in_use += 1;
                return Some(DnsPermit {
                    limits: Arc::clone(self),
                });
            }
            let remaining = remaining_until(deadline)?;
            let (guard, _) = self
                .available
                .wait_timeout(in_use, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            in_use = guard;
        }
    }
}

/// DNS 槽位占用凭据，析构时释放槽位并唤醒等待者
/// DNS slot permit that releases the slot and wakes waiters when dropped
struct DnsPermit {
    limits: Arc<DnsLimits>,
}

impl Drop for DnsPermit {
    fn drop(&mut self) {
        let mut in_use = self
            .limits
            .in_use
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *in_use = in_use.saturating_sub(1);
        self.limits.available.notify_one();
    }
}

/// 带并发上限的系统 DNS 解析器，主机名解析在线程中执行且调用方只等到截止时间
/// System DNS resolver with a concurrency cap; hostname lookups run on threads and callers wait only until the deadline
#[derive(Debug, Clone)]
struct SystemResolver {
    limits: Arc<DnsLimits>,
}

impl SystemResolver {
    /// 创建指定并发上限的解析器，供测试隔离槽位
    /// Create a resolver with the given concurrency cap, isolating slots for tests
    #[cfg(test)]
    fn with_limit(max: usize) -> Self {
        Self {
            limits: DnsLimits::new(max),
        }
    }

    /// 进程共享的解析器状态
    /// Resolver state shared across the process
    fn shared() -> Self {
        static LIMITS: OnceLock<Arc<DnsLimits>> = OnceLock::new();
        Self {
            limits: Arc::clone(LIMITS.get_or_init(|| DnsLimits::new(MAX_CONCURRENT_DNS_LOOKUPS))),
        }
    }

    /// 在共享槽位内运行阻塞查询闭包，整体等待不超过截止时间，线程数受槽位上限约束
    /// Run a blocking lookup closure within shared slots, wait no later than the deadline and bound threads by the slot cap
    fn resolve_with_lookup<F>(
        &self,
        host: &str,
        port: u16,
        deadline: Instant,
        lookup: F,
    ) -> Result<Vec<SocketAddr>, ResolveError>
    where
        F: FnOnce(String, u16) -> std::io::Result<Vec<SocketAddr>> + Send + 'static,
    {
        let Some(permit) = self.limits.acquire(deadline) else {
            return Err(ResolveError::Timeout);
        };
        let (sender, receiver) = mpsc::sync_channel(1);
        let host_owned = host.to_owned();
        let spawned = thread::Builder::new()
            .name("lanx-dns-lookup".to_owned())
            .stack_size(DNS_LOOKUP_THREAD_STACK_BYTES)
            .spawn(move || {
                let _permit = permit;
                let result = lookup(host_owned, port).map(|addresses| {
                    addresses
                        .into_iter()
                        .take(MAX_RESOLVED_ADDRESSES)
                        .collect::<Vec<SocketAddr>>()
                });
                let _ = sender.send(result);
            });
        if spawned.is_err() {
            return Err(ResolveError::Failed);
        }
        let Some(remaining) = remaining_until(deadline) else {
            return Err(ResolveError::Timeout);
        };
        match receiver.recv_timeout(remaining) {
            Ok(Ok(addresses)) if !addresses.is_empty() => Ok(addresses),
            Ok(_) => Err(ResolveError::Failed),
            Err(mpsc::RecvTimeoutError::Timeout) => Err(ResolveError::Timeout),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(ResolveError::Failed),
        }
    }
}

impl HostResolver for SystemResolver {
    fn resolve(
        &self,
        host: &str,
        port: u16,
        deadline: Instant,
    ) -> Result<Vec<SocketAddr>, ResolveError> {
        let host = strip_brackets(host);
        if let Ok(address) = host.parse::<IpAddr>() {
            return Ok(vec![SocketAddr::new(address, port)]);
        }
        if host.is_empty() || host.len() > 255 {
            return Err(ResolveError::Failed);
        }
        self.resolve_with_lookup(host, port, deadline, |host, port| {
            (host.as_str(), port)
                .to_socket_addrs()
                .map(|addresses| addresses.collect())
        })
    }
}

/// 进程共享的主机名解析器
/// Process-wide shared hostname resolver
fn shared_resolver() -> Arc<dyn HostResolver> {
    static RESOLVER: OnceLock<Arc<dyn HostResolver>> = OnceLock::new();
    Arc::clone(RESOLVER.get_or_init(|| Arc::new(SystemResolver::shared())))
}

/// 去掉主机文本两侧的方括号，非方括号形式原样返回
/// Remove surrounding brackets from host text, returning unbracketed text unchanged
fn strip_brackets(host: &str) -> &str {
    host.strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(host)
}

/// 从 HTTP 客户端 URI 中取出主机与端口，只接受 http 与 https
/// Extract the host and port from an HTTP client URI, accepting only http and https
fn uri_host_port(uri: &ureq::http::Uri) -> Option<(String, u16)> {
    let authority = uri.authority()?;
    let default_port = match uri.scheme_str()? {
        "http" => 80,
        "https" => 443,
        _ => return None,
    };
    let host = strip_brackets(authority.host());
    if host.is_empty() {
        return None;
    }
    Some((
        host.to_owned(),
        authority.port_u16().unwrap_or(default_port),
    ))
}

/// HTTP(S) 客户端解析器适配层，把主机名解析交给有并发上限且受截止时间约束的解析器
/// HTTP(S) client resolver adapter that delegates hostname resolution to the bounded, deadline-aware resolver
#[derive(Debug)]
struct ProbeResolver {
    resolver: Arc<dyn HostResolver>,
}

impl ureq::unversioned::resolver::Resolver for ProbeResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        _config: &ureq::config::Config,
        timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let (host, port) = uri_host_port(uri).ok_or(ureq::Error::HostNotFound)?;
        let budget = (*timeout.after).min(MAX_HTTP_RESOLVE_BUDGET);
        let deadline = Instant::now() + budget;
        let addresses = match self.resolver.resolve(&host, port, deadline) {
            Ok(addresses) => addresses,
            Err(ResolveError::Timeout) => {
                return Err(ureq::Error::Timeout(ureq::Timeout::Resolve));
            }
            Err(ResolveError::Failed) => return Err(ureq::Error::HostNotFound),
        };
        let mut result = ureq::unversioned::resolver::ResolvedSocketAddrs::from_fn(|_| {
            SocketAddr::new(IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED), 0)
        });
        for address in addresses.into_iter().take(16) {
            result.push(address);
        }
        if result.is_empty() {
            Err(ureq::Error::HostNotFound)
        } else {
            Ok(result)
        }
    }
}

/// 服务探测消息信封：从工作线程发回主循环的原始观测结果
/// Service probe envelope: raw observation sent from worker threads back to the main loop
#[derive(Debug, Clone)]
struct ProbeOutcome {
    generation: u64,
    action_id: String,
    fingerprint: u64,
    result: ServiceProbeResult,
}

/// 主循环发送给探测工作线程的命令
/// Commands sent from the main loop to the probe worker
enum ProbeCommand {
    /// 用服务端返回的动作列表替换本地计划，并同步当前轮次
    /// Replace the local plan with actions returned by the server and sync the current generation
    Update {
        generation: u64,
        actions: Vec<ServiceAction>,
    },
    /// 上报失败后要求全部动作立即重新探测，并切换到新轮次
    /// After a failed report, require all actions to be probed again immediately and switch to a new generation
    ForceRefresh { generation: u64 },
}

/// 服务探测引擎句柄：主循环通过命令通道更新动作并读取已完成的探测结果
/// Service probe engine handle: the main loop updates actions through a command channel and reads completed results
pub struct ProbeEngine {
    commands: Sender<ProbeCommand>,
    outcomes: Receiver<ProbeOutcome>,
}

impl ProbeEngine {
    /// 启动探测工作线程；线程创建失败时记录固定文案，主循环继续运行
    /// Start the probe worker thread; on thread creation failure, log fixed text and let the main loop continue
    pub fn spawn() -> Self {
        let (command_tx, command_rx) = mpsc::channel();
        let (outcome_tx, outcome_rx) = mpsc::channel();
        let spawned = thread::Builder::new()
            .name("lanx-probe".to_owned())
            .stack_size(PROBE_WORKER_STACK_BYTES)
            .spawn(move || probe_worker(command_rx, outcome_tx));
        if spawned.is_err() {
            eprintln!("lanx-agent: service probing disabled: failed to start probe worker");
        }
        Self {
            commands: command_tx,
            outcomes: outcome_rx,
        }
    }

    /// 用服务端确认中的动作列表替换本地计划
    /// Replace the local plan with actions returned in a report acknowledgement
    pub fn update_actions(&self, generation: u64, actions: Vec<ServiceAction>) {
        let _ = self.commands.send(ProbeCommand::Update {
            generation,
            actions,
        });
    }

    /// 通知工作线程切换到新轮次并立即重新探测全部动作
    /// Tell the worker to switch to a new generation and probe all actions again immediately
    pub fn force_refresh(&self, generation: u64) {
        let _ = self
            .commands
            .send(ProbeCommand::ForceRefresh { generation });
    }

    /// 把已完成且通过轮次与指纹校验的探测结果写入结果缓冲区
    /// Move completed outcomes that pass generation and fingerprint checks into the result buffer
    pub fn drain_into(&self, buffer: &mut ResultBuffer) {
        while let Ok(outcome) = self.outcomes.try_recv() {
            buffer.accept(outcome);
        }
    }
}

/// 动作计划的调度状态：记录每个动作上次执行时间，按间隔计算到期动作
/// Schedule state of an action plan: track each action's last run and compute due actions by interval
struct PlannedAction {
    action: ServiceAction,
    fingerprint: u64,
    last_run: Option<Instant>,
}

/// 本地服务动作计划，替换动作时保留未变化动作的上次执行时间
/// Local service action plan; replacing actions keeps the last run time of unchanged actions
struct ProbePlan {
    entries: Vec<PlannedAction>,
}

impl ProbePlan {
    fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// 用新动作列表替换计划，未变化动作保留上次执行时间，新动作或变更动作立即到期
    /// Replace the plan with a new action list; unchanged actions keep their last run time, while new or changed actions become due immediately
    fn replace(&mut self, actions: Vec<ServiceAction>) {
        let selected = sanitize_actions(&actions);
        let mut next: Vec<PlannedAction> = Vec::with_capacity(selected.len());
        for action in selected {
            let fingerprint = action_fingerprint(&action);
            let last_run = self
                .entries
                .iter()
                .find(|entry| entry.action.id == action.id && entry.fingerprint == fingerprint)
                .and_then(|entry| entry.last_run);
            next.push(PlannedAction {
                action,
                fingerprint,
                last_run,
            });
        }
        self.entries = next;
    }

    /// 取出当前到期的最多 max 个动作并记录本次执行时间
    /// Take up to max due actions and record their run time
    fn due(&mut self, now: Instant, max: usize) -> Vec<(ServiceAction, u64)> {
        let mut due = Vec::new();
        for entry in &mut self.entries {
            if due.len() >= max {
                break;
            }
            let is_due = match entry.last_run {
                None => true,
                Some(last_run) => {
                    now.saturating_duration_since(last_run)
                        >= Duration::from_secs(u64::from(entry.action.interval_seconds))
                }
            };
            if is_due {
                entry.last_run = Some(now);
                due.push((entry.action.clone(), entry.fingerprint));
            }
        }
        due
    }

    /// 把全部动作标记为立即到期，用于上报失败后的新数据重试
    /// Mark all actions due immediately, used for fresh-data retries after a report failure
    fn force_refresh(&mut self) {
        for entry in &mut self.entries {
            entry.last_run = None;
        }
    }

    /// 计算最近一次到期时刻，没有动作时返回 None
    /// Compute the nearest due time, or None when there are no actions
    fn next_due(&self, now: Instant) -> Option<Instant> {
        self.entries
            .iter()
            .map(|entry| match entry.last_run {
                None => now,
                Some(last_run) => {
                    last_run + Duration::from_secs(u64::from(entry.action.interval_seconds))
                }
            })
            .min()
    }
}

/// 探测结果缓冲区：只保留当前动作列表与当前轮次的最新结果
/// Probe result buffer: keeps only the latest results matching the current action list and generation
pub struct ResultBuffer {
    generation: u64,
    actions_revision: u64,
    actions: BTreeMap<String, u64>,
    latest: BTreeMap<String, (u64, ServiceProbeResult)>,
}

impl ResultBuffer {
    /// 创建空的探测结果缓冲区
    /// Create an empty probe result buffer
    pub fn new() -> Self {
        Self {
            generation: 0,
            actions_revision: 0,
            actions: BTreeMap::new(),
            latest: BTreeMap::new(),
        }
    }

    /// 最近一次成功确认携带的服务动作修订号
    /// Service action revision carried by the most recent successful acknowledgement
    pub fn actions_revision(&self) -> u64 {
        self.actions_revision
    }

    /// 当前轮次号，上报失败递增以丢弃旧轮次结果
    /// Current generation number, incremented after a failed report to discard old-generation results
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// 替换当前动作列表，并丢弃不再匹配的动作结果
    /// Replace the current action list and discard results that no longer match
    pub fn set_actions(&mut self, actions_revision: u64, actions: &[ServiceAction]) {
        self.actions_revision = actions_revision;
        let selected = sanitize_actions(actions);
        let mut map = BTreeMap::new();
        for action in &selected {
            map.insert(action.id.clone(), action_fingerprint(action));
        }
        self.actions = map;
        self.latest
            .retain(|id, (fingerprint, _)| self.actions.get(id) == Some(fingerprint));
    }

    /// 开始新轮次：递增轮次号并清空已有结果
    /// Start a new generation: increment the generation number and clear existing results
    pub fn force_refresh(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.latest.clear();
        self.generation
    }

    /// 上报成功后清空已发送的结果，保留动作列表与轮次
    /// After a successful report, clear the sent results while keeping the action list and generation
    pub fn clear_results(&mut self) {
        self.latest.clear();
    }

    /// 接收一个探测结果，只有轮次、动作指纹与结果校验都匹配时才保存
    /// Accept one probe result only when generation, action fingerprint and result validation all match
    fn accept(&mut self, outcome: ProbeOutcome) {
        if outcome.generation != self.generation {
            return;
        }
        if self.actions.get(&outcome.action_id) != Some(&outcome.fingerprint) {
            return;
        }
        if outcome.result.validate().is_err() {
            return;
        }
        self.latest
            .insert(outcome.action_id, (outcome.fingerprint, outcome.result));
    }

    /// 返回按服务 id 排序的当前结果，数量不超过上报上限
    /// Return current results sorted by service id, capped at the report limit
    pub fn results(&self) -> Vec<ServiceProbeResult> {
        self.latest
            .values()
            .take(MAX_SERVICE_RESULTS)
            .map(|(_, result)| result.clone())
            .collect()
    }
}

/// 计算动作指纹，用于识别目标或计划变化后丢弃旧结果
/// Compute the action fingerprint used to drop old results after target or schedule changes
fn action_fingerprint(action: &ServiceAction) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    action.id.hash(&mut hasher);
    action.kind.hash(&mut hasher);
    action.target.hash(&mut hasher);
    action.interval_seconds.hash(&mut hasher);
    action.timeout_ms.hash(&mut hasher);
    hasher.finish()
}

/// 判断动作是否满足协议校验规则
/// Check whether an action satisfies the protocol validation rules
fn is_valid_action(action: &ServiceAction) -> bool {
    action.validate().is_ok()
}

/// 过滤非法动作、去除重复 id 并截断到协议上限，作为服务端动作的本地防御校验
/// Filter invalid actions, remove duplicate ids and truncate to the protocol limit as local defense for server actions
pub fn sanitize_actions(actions: &[ServiceAction]) -> Vec<ServiceAction> {
    let mut selected: Vec<ServiceAction> = Vec::new();
    for action in actions {
        if selected.len() >= MAX_SERVICE_ACTIONS {
            break;
        }
        if !is_valid_action(action) {
            continue;
        }
        if selected.iter().any(|existing| existing.id == action.id) {
            continue;
        }
        selected.push(action.clone());
    }
    selected
}

/// 探测工作线程主循环：处理主循环命令并按计划派生有上限的探测线程
/// Probe worker loop: handle main-loop commands and spawn bounded probe threads according to the plan
fn probe_worker(commands: Receiver<ProbeCommand>, outcomes: Sender<ProbeOutcome>) {
    let mut plan = ProbePlan::new();
    let mut generation: u64 = 0;
    let in_flight = Arc::new(AtomicUsize::new(0));
    let mut pool: Option<ProbePool> = None;
    loop {
        let now = Instant::now();
        let running = in_flight.load(Ordering::Relaxed);
        let available = MAX_IN_FLIGHT_PROBES.saturating_sub(running);
        let wait = if available == 0 {
            Duration::from_millis(50)
        } else {
            match plan.next_due(now) {
                Some(due) => due
                    .saturating_duration_since(now)
                    .max(Duration::from_millis(1)),
                None => Duration::from_secs(3600),
            }
        };
        match commands.recv_timeout(wait) {
            Ok(ProbeCommand::Update {
                generation: new_generation,
                actions,
            }) => {
                generation = new_generation;
                let has_actions = !actions.is_empty();
                plan.replace(actions);
                // 动作列表为空且无在途任务时释放工作线程池，减少空载常驻内存
                // Release the worker pool when no actions remain and nothing is in flight to cut idle resident memory
                if !has_actions
                    && in_flight.load(Ordering::Relaxed) == 0
                    && let Some(active) = pool.take()
                {
                    active.shutdown();
                }
                continue;
            }
            Ok(ProbeCommand::ForceRefresh {
                generation: new_generation,
            }) => {
                generation = new_generation;
                plan.force_refresh();
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        let now = Instant::now();
        let available = MAX_IN_FLIGHT_PROBES.saturating_sub(in_flight.load(Ordering::Relaxed));
        if available == 0 {
            continue;
        }
        let due = plan.due(now, available);
        if due.is_empty() {
            continue;
        }
        let active_pool = pool.get_or_insert_with(|| ProbePool::new(PROBE_WORKER_THREADS));
        for (action, fingerprint) in due {
            let outcome_generation = generation;
            let outcome_sender = outcomes.clone();
            let in_flight_counter = Arc::clone(&in_flight);
            in_flight.fetch_add(1, Ordering::Relaxed);
            if !active_pool.submit(ProbeTask {
                action,
                fingerprint,
                generation: outcome_generation,
                outcomes: outcome_sender,
                in_flight: in_flight_counter,
            }) {
                in_flight.fetch_sub(1, Ordering::Relaxed);
            }
        }
    }
    if let Some(active) = pool.take() {
        active.shutdown();
    }
}

struct ProbeTask {
    action: ServiceAction,
    fingerprint: u64,
    generation: u64,
    outcomes: Sender<ProbeOutcome>,
    in_flight: Arc<AtomicUsize>,
}

struct ProbeQueue {
    tasks: VecDeque<ProbeTask>,
    closed: bool,
}

// 固定大小的服务探测线程池，按需启动并避免每个探测周期反复创建线程和 512 KiB 线程栈
// Fixed-size service probe thread pool started on demand to avoid creating a thread and 512 KiB stack on every probe cycle
struct ProbePool {
    shared: Arc<(Mutex<ProbeQueue>, Condvar)>,
    workers: Vec<thread::JoinHandle<()>>,
}

impl ProbePool {
    fn new(size: usize) -> Self {
        let shared = Arc::new((
            Mutex::new(ProbeQueue {
                tasks: VecDeque::new(),
                closed: false,
            }),
            Condvar::new(),
        ));
        let mut workers = Vec::with_capacity(size);
        for _ in 0..size {
            let worker_shared = Arc::clone(&shared);
            if let Ok(handle) = thread::Builder::new()
                .name("lanx-probe-task".to_owned())
                .stack_size(PROBE_THREAD_STACK_BYTES)
                .spawn(move || {
                    let (lock, notify) = &*worker_shared;
                    loop {
                        let task = {
                            let mut queue = lock.lock().unwrap_or_else(|e| e.into_inner());
                            while queue.tasks.is_empty() && !queue.closed {
                                queue = notify.wait(queue).unwrap_or_else(|e| e.into_inner());
                            }
                            if let Some(task) = queue.tasks.pop_front() {
                                task
                            } else {
                                break;
                            }
                        };
                        let checked_ms = unix_timestamp_ms().unwrap_or(1);
                        let result = execute_action(&task.action, checked_ms);
                        let _ = task.outcomes.send(ProbeOutcome {
                            generation: task.generation,
                            action_id: task.action.id.clone(),
                            fingerprint: task.fingerprint,
                            result,
                        });
                        task.in_flight.fetch_sub(1, Ordering::Relaxed);
                    }
                })
            {
                workers.push(handle);
            }
        }
        Self { shared, workers }
    }

    fn submit(&self, task: ProbeTask) -> bool {
        if self.workers.is_empty() {
            return false;
        }
        let (lock, notify) = &*self.shared;
        let mut queue = lock.lock().unwrap_or_else(|e| e.into_inner());
        if queue.closed {
            return false;
        }
        queue.tasks.push_back(task);
        notify.notify_one();
        true
    }

    fn shutdown(self) {
        let (lock, notify) = &*self.shared;
        {
            let mut queue = lock.lock().unwrap_or_else(|e| e.into_inner());
            queue.closed = true;
        }
        notify.notify_all();
        for handle in self.workers {
            let _ = handle.join();
        }
    }
}

/// 执行一次服务探测并返回满足协议校验的结果
/// Execute one service probe and return a protocol-valid result
fn execute_action(action: &ServiceAction, checked_ms: u64) -> ServiceProbeResult {
    let resolver = shared_resolver();
    execute_action_with(action, checked_ms, &resolver)
}

/// 用给定解析器执行一次服务探测并返回满足协议校验的结果
/// Execute one service probe with the given resolver and return a protocol-valid result
fn execute_action_with(
    action: &ServiceAction,
    checked_ms: u64,
    resolver: &Arc<dyn HostResolver>,
) -> ServiceProbeResult {
    let timeout = Duration::from_millis(u64::from(action.timeout_ms));
    let started = Instant::now();
    let deadline = started + timeout;
    let outcome = match action.kind.as_str() {
        "http" | "https" => probe_http(&action.kind, &action.target, deadline, resolver),
        "tcp" => probe_tcp(&action.target, deadline, resolver),
        "icmp" => probe_icmp(&action.target, deadline, resolver),
        _ => Err("unsupported kind"),
    };
    let service_id = safe_service_id(&action.id);
    let checked_ms = checked_ms.max(1);
    match outcome {
        Ok(()) => ServiceProbeResult {
            service_id,
            ok: true,
            latency_ms: Some(latency_ms(started.elapsed())),
            checked_ms,
            message: None,
        },
        Err(message) => ServiceProbeResult {
            service_id,
            ok: false,
            latency_ms: None,
            checked_ms,
            message: Some(message.to_owned()),
        },
    }
}

/// 把探测耗时转换为不超过协议上限的毫秒数
/// Convert probe elapsed time to milliseconds bounded by the protocol maximum
fn latency_ms(elapsed: Duration) -> u64 {
    u64::try_from(elapsed.as_millis())
        .unwrap_or(MAX_SERVICE_LATENCY_MS)
        .min(MAX_SERVICE_LATENCY_MS)
}

/// 生成满足服务 id 规则的文本，输入非法时做保守清洗
/// Produce text satisfying the service id rules, conservatively sanitizing invalid input
fn safe_service_id(id: &str) -> String {
    if is_valid_service_id(id) {
        return id.to_owned();
    }
    let mut output = String::new();
    for ch in id.chars() {
        if output.len() >= MAX_SERVICE_ID_LEN {
            break;
        }
        if ch.is_ascii_alphanumeric() || (matches!(ch, '.' | '_' | '-') && !output.is_empty()) {
            output.push(ch);
        }
    }
    if output.is_empty() {
        "service".to_owned()
    } else {
        output
    }
}

/// 读取当前 Unix 毫秒时间戳，时钟异常或溢出时返回 None
/// Read the current Unix timestamp in milliseconds, returning None on clock anomalies or overflow
fn unix_timestamp_ms() -> Option<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| u64::try_from(duration.as_millis()).ok())
        .filter(|millis| *millis > 0)
}

/// 判断目标 URL 的方案是否与动作类型一致，并拒绝 userinfo 与片段
/// Check whether the target URL scheme matches the action kind, rejecting userinfo and fragments
fn http_target_matches(kind: &str, target: &str) -> bool {
    let expected = if kind == "https" {
        "https://"
    } else {
        "http://"
    };
    let Some(rest) = target.strip_prefix(expected) else {
        return false;
    };
    !rest.is_empty()
        && !rest.contains('@')
        && !rest.contains('#')
        && rest.bytes().all(|byte| (0x21..=0x7E).contains(&byte))
}

/// 通过 HTTP(S) 客户端执行 GET，2xx 与 3xx 视为成功，不跟随重定向
/// Execute a GET through the HTTP(S) client, treating 2xx and 3xx as success without following redirects
/// 构建使用指定解析器的 HTTP(S) 探测客户端，复用连接池与 TLS 配置
/// Build an HTTP(S) probe client with the given resolver to reuse the connection pool and TLS configuration
fn build_http_agent(resolver: &Arc<dyn HostResolver>) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .proxy(None)
        .max_response_header_size(MAX_PROBE_RESPONSE_HEADER_BYTES)
        .input_buffer_size(MAX_PROBE_INPUT_BUFFER_BYTES)
        .output_buffer_size(MAX_PROBE_OUTPUT_BUFFER_BYTES)
        .build();
    // 自定义解析器替换默认系统解析，使解析等待受整体动作截止时间约束并把解析线程限制在共享槽位内
    // The custom resolver replaces default system resolution so resolution waits stay within the overall action deadline and lookup threads stay within shared slots
    ureq::Agent::with_parts(
        config,
        ureq::unversioned::transport::DefaultConnector::new(),
        ProbeResolver {
            resolver: Arc::clone(resolver),
        },
    )
}

fn shared_http_agent(resolver: &Arc<dyn HostResolver>) -> ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    if Arc::ptr_eq(resolver, &shared_resolver()) {
        AGENT.get_or_init(|| build_http_agent(resolver)).clone()
    } else {
        build_http_agent(resolver)
    }
}

fn probe_http(
    kind: &str,
    target: &str,
    deadline: Instant,
    resolver: &Arc<dyn HostResolver>,
) -> Result<(), &'static str> {
    if !http_target_matches(kind, target) {
        return Err("invalid target");
    }
    if kind == "https" && !cfg!(feature = "tls") {
        return Err("tls unavailable");
    }
    let Some(remaining) = remaining_until(deadline) else {
        return Err("timeout");
    };
    let agent = shared_http_agent(resolver);
    match agent
        .get(target)
        .config()
        .timeout_global(Some(remaining))
        .build()
        .call()
    {
        Ok(response) => {
            let status = response.status().as_u16();
            // 只读取状态行与受 16 KiB 上限约束的响应头，响应体不读取，连接随响应释放
            // Only the status line and headers capped at 16 KiB are read; the body is not read and the connection is released with the response
            if (200..400).contains(&status) {
                Ok(())
            } else {
                Err("unexpected status")
            }
        }
        Err(ureq::Error::Timeout(_)) => Err("timeout"),
        Err(ureq::Error::HostNotFound) => Err("resolve failed"),
        Err(ureq::Error::BadUri(_)) => Err("invalid target"),
        Err(_) => Err("request failed"),
    }
}

/// 解析 TCP 目标的主机与端口，支持域名、IPv4 与方括号 IPv6
/// Parse the host and port of a TCP target, supporting hostnames, IPv4 and bracketed IPv6
fn parse_host_port(target: &str) -> Option<(String, u16)> {
    if let Some(rest) = target.strip_prefix('[') {
        let close = rest.find(']')?;
        let host = &rest[..close];
        host.parse::<std::net::Ipv6Addr>().ok()?;
        let port_text = rest[close + 1..].strip_prefix(':')?;
        let port = parse_port(port_text)?;
        return Some((host.to_owned(), port));
    }
    let (host, port_text) = target.rsplit_once(':')?;
    if host.is_empty() || host.contains(':') || host.len() > 255 {
        return None;
    }
    if !host
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
    {
        return None;
    }
    let port = parse_port(port_text)?;
    Some((host.to_owned(), port))
}

/// 解析 1 到 65535 的十进制端口
/// Parse a decimal port from 1 to 65535
fn parse_port(text: &str) -> Option<u16> {
    if text.is_empty() || text.len() > 5 || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let port: u32 = text.parse().ok()?;
    if port == 0 || port > 65535 {
        return None;
    }
    u16::try_from(port).ok()
}

/// 通过 TCP 连接目标，任一地址连接成功即视为成功
/// Connect to the TCP target; a successful connection to any resolved address counts as success
fn probe_tcp(
    target: &str,
    deadline: Instant,
    resolver: &Arc<dyn HostResolver>,
) -> Result<(), &'static str> {
    let Some((host, port)) = parse_host_port(target) else {
        return Err("invalid target");
    };
    let addresses = match resolver.resolve(&host, port, deadline) {
        Ok(addresses) => addresses,
        Err(ResolveError::Timeout) => return Err("timeout"),
        Err(ResolveError::Failed) => return Err("resolve failed"),
    };
    if addresses.is_empty() {
        return Err("resolve failed");
    }
    let mut timed_out = false;
    for address in addresses {
        let Some(remaining) = remaining_until(deadline) else {
            timed_out = true;
            break;
        };
        let attempt_started = Instant::now();
        match TcpStream::connect_timeout(&address, remaining) {
            Ok(_stream) => return Ok(()),
            Err(error) => {
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ) && attempt_started.elapsed() >= remaining
                {
                    timed_out = true;
                }
            }
        }
    }
    if timed_out {
        Err("timeout")
    } else {
        Err("connect failed")
    }
}

/// 解析 ICMP 目标为 IP 字面量或主机名
/// Parse an ICMP target as an IP literal or hostname
fn parse_icmp_target(target: &str) -> Option<String> {
    let stripped = target
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(target);
    if stripped.is_empty() || stripped.len() > 255 {
        return None;
    }
    if stripped.parse::<IpAddr>().is_ok() {
        return Some(stripped.to_owned());
    }
    if stripped.contains(':') || stripped.contains('/') || stripped.contains('@') {
        return None;
    }
    if !stripped
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
    {
        return None;
    }
    Some(stripped.to_owned())
}

/// 解析 ICMP 目标地址，IP 字面量直接使用，主机名按系统解析器解析并优先 IPv4
/// Resolve an ICMP target address; IP literals are used directly and hostnames are resolved through the system resolver with IPv4 preferred
fn resolve_icmp_addresses(
    target: &str,
    deadline: Instant,
    resolver: &Arc<dyn HostResolver>,
) -> Result<Vec<IpAddr>, &'static str> {
    let addresses = match resolver.resolve(target, 0, deadline) {
        Ok(addresses) => addresses,
        Err(ResolveError::Timeout) => return Err("timeout"),
        Err(ResolveError::Failed) => return Err("resolve failed"),
    };
    let mut ips: Vec<IpAddr> = Vec::new();
    for address in addresses {
        let ip = address.ip();
        if !ips.contains(&ip) {
            ips.push(ip);
        }
    }
    if ips.is_empty() {
        return Err("resolve failed");
    }
    ips.sort_by_key(|address| address.is_ipv6());
    Ok(ips)
}

/// 通过 ICMP echo 探测目标；权限或平台不支持时返回固定失败文案
/// Probe the target through ICMP echo; return a fixed failure message when permissions or the platform do not support it
fn probe_icmp(
    target: &str,
    deadline: Instant,
    resolver: &Arc<dyn HostResolver>,
) -> Result<(), &'static str> {
    let Some(host) = parse_icmp_target(target) else {
        return Err("invalid target");
    };
    let addresses = resolve_icmp_addresses(&host, deadline, resolver)?;
    for address in addresses.iter().take(4) {
        let Some(remaining) = remaining_until(deadline) else {
            return Err("timeout");
        };
        match ping::ping(*address, remaining) {
            Ok(_reply) => return Ok(()),
            Err(ping::Error::Timeout) => {}
            Err(ping::Error::IoError { error }) => {
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::Unsupported
                ) {
                    return Err("icmp unavailable");
                }
                return Err("icmp failed");
            }
            Err(_) => return Err("icmp failed"),
        }
    }
    Err("timeout")
}

/// 计算距离绝对截止时间的剩余时间，已到期或为零时返回 None
/// Compute the remaining time until an absolute deadline, returning None once expired or zero
fn remaining_until(deadline: Instant) -> Option<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|remaining| !remaining.is_zero())
}

/// 检查固定探测文案长度不超过协议上限
/// Check that fixed probe messages stay within the protocol length limit
const _: () = {
    let messages: [&str; 10] = [
        "invalid target",
        "request failed",
        "tls unavailable",
        "unexpected status",
        "timeout",
        "connect failed",
        "resolve failed",
        "icmp unavailable",
        "icmp failed",
        "unsupported kind",
    ];
    let mut index = 0;
    while index < messages.len() {
        assert!(messages[index].len() <= MAX_MESSAGE_BYTES);
        index += 1;
    }
};

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn example_action(
        id: &str,
        kind: &str,
        target: &str,
        interval_seconds: u32,
        timeout_ms: u32,
    ) -> ServiceAction {
        ServiceAction {
            id: id.to_owned(),
            name: "Example Service".to_owned(),
            kind: kind.to_owned(),
            target: target.to_owned(),
            interval_seconds,
            timeout_ms,
        }
    }

    fn example_result(id: &str) -> ServiceProbeResult {
        ServiceProbeResult {
            service_id: id.to_owned(),
            ok: true,
            latency_ms: Some(12),
            checked_ms: 1_700_000_000_000,
            message: None,
        }
    }

    fn spawn_http_status_server(status: u16) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind example http server");
        let port = listener
            .local_addr()
            .expect("example http server address")
            .port();
        thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut request = Vec::new();
                let mut chunk = [0u8; 1024];
                loop {
                    match stream.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(read) => {
                            request.extend_from_slice(&chunk[..read]);
                            if request.windows(4).any(|window| window == b"\r\n\r\n")
                                || request.len() >= 8192
                            {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                let reason = match status {
                    200 => "OK",
                    302 => "Found",
                    404 => "Not Found",
                    _ => "Status",
                };
                let response = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
        });
        port
    }

    #[test]
    fn plan_runs_due_actions_and_preserves_unchanged_schedule() {
        let start = Instant::now();
        let first = example_action("svc-example-01", "http", "http://127.0.0.1:9/", 5, 500);
        let second = example_action("svc-example-02", "tcp", "127.0.0.1:9", 10, 500);
        let mut plan = ProbePlan::new();
        plan.replace(vec![first.clone(), second.clone()]);

        let due = plan.due(start, 8);
        assert_eq!(due.len(), 2);
        assert!(plan.due(start, 8).is_empty());
        assert_eq!(plan.next_due(start), Some(start + Duration::from_secs(5)));

        let later = start + Duration::from_secs(5);
        let due = plan.due(later, 8);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].0.id, "svc-example-01");

        plan.replace(vec![first, second.clone()]);
        assert_eq!(plan.next_due(later), Some(later + Duration::from_secs(5)));

        let changed = example_action("svc-example-02", "tcp", "127.0.0.1:10", 10, 500);
        plan.replace(vec![changed]);
        assert_eq!(plan.due(later, 8).len(), 1);
    }

    #[test]
    fn plan_filters_invalid_actions_duplicates_and_excess_entries() {
        let now = Instant::now();
        let invalid = example_action("svc-example-bad", "udp", "127.0.0.1:9", 5, 500);
        let first = example_action("svc-example-01", "tcp", "127.0.0.1:9", 5, 500);
        let duplicate = example_action("svc-example-01", "tcp", "127.0.0.1:10", 5, 500);
        let mut many = vec![invalid, first, duplicate];
        for index in 0..300 {
            many.push(example_action(
                &format!("svc-example-{index:03}"),
                "tcp",
                "127.0.0.1:9",
                5,
                500,
            ));
        }
        let mut plan = ProbePlan::new();
        plan.replace(many);
        let due = plan.due(now, 400);
        assert_eq!(due.len(), MAX_SERVICE_ACTIONS);
        assert_eq!(due[0].0.target, "127.0.0.1:9");
    }

    #[test]
    fn result_buffer_accepts_only_current_generation_and_fingerprint() {
        let action = example_action("svc-example-01", "http", "http://127.0.0.1:9/", 5, 500);
        let fingerprint = action_fingerprint(&action);
        let mut buffer = ResultBuffer::new();
        buffer.set_actions(3, std::slice::from_ref(&action));
        assert_eq!(buffer.actions_revision(), 3);
        assert_eq!(buffer.results().len(), 0);

        buffer.accept(ProbeOutcome {
            generation: 0,
            action_id: action.id.clone(),
            fingerprint,
            result: example_result(&action.id),
        });
        assert_eq!(buffer.results().len(), 1);

        buffer.accept(ProbeOutcome {
            generation: 9,
            action_id: action.id.clone(),
            fingerprint,
            result: example_result(&action.id),
        });
        assert_eq!(buffer.results().len(), 1);

        buffer.accept(ProbeOutcome {
            generation: 0,
            action_id: action.id.clone(),
            fingerprint: fingerprint ^ 1,
            result: example_result(&action.id),
        });
        assert_eq!(buffer.results()[0].latency_ms, Some(12));

        let generation = buffer.force_refresh();
        assert_eq!(generation, 1);
        assert!(buffer.results().is_empty());

        buffer.accept(ProbeOutcome {
            generation: 0,
            action_id: action.id.clone(),
            fingerprint,
            result: example_result(&action.id),
        });
        assert!(buffer.results().is_empty());

        buffer.accept(ProbeOutcome {
            generation: 1,
            action_id: action.id.clone(),
            fingerprint,
            result: example_result(&action.id),
        });
        assert_eq!(buffer.results().len(), 1);

        buffer.clear_results();
        assert!(buffer.results().is_empty());
        buffer.accept(ProbeOutcome {
            generation: 1,
            action_id: action.id.clone(),
            fingerprint,
            result: example_result(&action.id),
        });
        assert_eq!(buffer.results().len(), 1);

        let changed = example_action("svc-example-01", "http", "http://127.0.0.1:10/", 5, 500);
        buffer.set_actions(4, &[changed]);
        assert_eq!(buffer.actions_revision(), 4);
        assert!(buffer.results().is_empty());
    }

    #[test]
    fn http_probe_treats_2xx_and_3xx_as_success_and_4xx_as_failure() {
        let port_ok = spawn_http_status_server(200);
        let target = format!("http://127.0.0.1:{port_ok}/");
        let action = example_action("svc-example-http-200", "http", &target, 5, 3000);
        let result = execute_action(&action, 1_700_000_000_000);
        assert!(result.ok, "http 200 failed: {:?}", result.message);
        assert!(result.latency_ms.is_some());
        assert!(result.message.is_none());
        assert_eq!(result.checked_ms, 1_700_000_000_000);
        assert!(result.validate().is_ok());

        let port_redirect = spawn_http_status_server(302);
        let target = format!("http://127.0.0.1:{port_redirect}/");
        let action = example_action("svc-example-http-302", "http", &target, 5, 3000);
        let result = execute_action(&action, 1_700_000_000_000);
        assert!(result.ok, "http 302 failed: {:?}", result.message);

        let port_not_found = spawn_http_status_server(404);
        let target = format!("http://127.0.0.1:{port_not_found}/");
        let action = example_action("svc-example-http-404", "http", &target, 5, 3000);
        let result = execute_action(&action, 1_700_000_000_000);
        assert!(!result.ok);
        assert!(result.latency_ms.is_none());
        assert_eq!(result.message.as_deref(), Some("unexpected status"));
        assert!(result.validate().is_ok());
    }

    #[test]
    fn http_probe_reports_timeout_for_slow_server() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind example slow server");
        let port = listener
            .local_addr()
            .expect("example slow server address")
            .port();
        thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                let mut request = [0u8; 512];
                let _ = stream.read(&mut request);
                thread::sleep(Duration::from_millis(1500));
            }
        });
        let target = format!("http://127.0.0.1:{port}/");
        let action = example_action("svc-example-slow", "http", &target, 5, 500);
        let result = execute_action(&action, 1_700_000_000_000);
        assert!(!result.ok);
        assert_eq!(result.message.as_deref(), Some("timeout"));
        assert!(result.latency_ms.is_none());
        assert!(result.validate().is_ok());
    }

    #[test]
    fn tcp_probe_reports_connect_success_and_failure() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind example tcp listener");
        let address = listener.local_addr().expect("example tcp address");
        let acceptor = thread::spawn(move || {
            let _ = listener.accept();
        });
        let action = example_action("svc-example-tcp", "tcp", &address.to_string(), 5, 2000);
        let result = execute_action(&action, 1_700_000_000_000);
        assert!(result.ok, "tcp connect failed: {:?}", result.message);
        assert!(result.latency_ms.is_some());
        assert!(result.validate().is_ok());
        acceptor.join().expect("tcp acceptor thread");

        let closed = TcpListener::bind("127.0.0.1:0").expect("bind example closed port");
        let closed_address = closed.local_addr().expect("example closed address");
        drop(closed);
        let action = example_action(
            "svc-example-tcp-closed",
            "tcp",
            &closed_address.to_string(),
            5,
            500,
        );
        let result = execute_action(&action, 1_700_000_000_000);
        assert!(!result.ok);
        assert!(matches!(
            result.message.as_deref(),
            Some("connect failed") | Some("timeout")
        ));
        assert!(result.validate().is_ok());
    }

    #[test]
    fn invalid_targets_fail_with_fixed_messages_without_network_access() {
        let cases = [
            (
                "svc-example-bad-1",
                "http",
                "https://192.0.2.1/",
                "invalid target",
            ),
            (
                "svc-example-bad-2",
                "http",
                "http://user@192.0.2.1/",
                "invalid target",
            ),
            (
                "svc-example-bad-3",
                "https",
                "http://192.0.2.1/",
                "invalid target",
            ),
            ("svc-example-bad-4", "tcp", "192.0.2.1", "invalid target"),
            ("svc-example-bad-5", "tcp", "192.0.2.1:0", "invalid target"),
            (
                "svc-example-bad-6",
                "icmp",
                "http://192.0.2.1",
                "invalid target",
            ),
            (
                "svc-example-bad-7",
                "udp",
                "192.0.2.1:9",
                "unsupported kind",
            ),
        ];
        for (id, kind, target, expected) in cases {
            let action = example_action(id, kind, target, 5, 500);
            let result = execute_action(&action, 1_700_000_000_000);
            assert!(!result.ok);
            assert_eq!(result.message.as_deref(), Some(expected));
            assert!(result.latency_ms.is_none());
            assert!(result.validate().is_ok());
        }
    }

    #[test]
    fn host_port_parser_accepts_domains_ipv4_and_bracketed_ipv6() {
        assert_eq!(
            parse_host_port("example.com:443"),
            Some(("example.com".to_owned(), 443))
        );
        assert_eq!(
            parse_host_port("192.0.2.1:8080"),
            Some(("192.0.2.1".to_owned(), 8080))
        );
        assert_eq!(
            parse_host_port("[2001:db8::1]:443"),
            Some(("2001:db8::1".to_owned(), 443))
        );
        assert!(parse_host_port("example.com").is_none());
        assert!(parse_host_port("example.com:0").is_none());
        assert!(parse_host_port("2001:db8::1:443").is_none());
        assert!(parse_host_port("http://example.com:80").is_none());
    }

    #[test]
    fn icmp_probe_returns_a_valid_bounded_result() {
        let action = example_action("svc-example-icmp", "icmp", "127.0.0.1", 5, 500);
        let result = execute_action(&action, 1_700_000_000_000);
        assert_eq!(result.service_id, "svc-example-icmp");
        assert_eq!(result.checked_ms, 1_700_000_000_000);
        assert!(result.validate().is_ok());
        if result.ok {
            assert!(result.latency_ms.is_some());
            assert!(result.message.is_none());
        } else {
            assert!(result.latency_ms.is_none());
            let message = result.message.as_deref().unwrap_or_default();
            assert!(matches!(
                message,
                "timeout" | "icmp unavailable" | "icmp failed"
            ));
        }
    }

    #[cfg(not(feature = "tls"))]
    #[test]
    fn https_probe_reports_tls_unavailable_without_tls_feature() {
        let action = example_action("svc-example-https", "https", "https://192.0.2.1/", 5, 500);
        let result = execute_action(&action, 1_700_000_000_000);
        assert!(!result.ok);
        assert_eq!(result.message.as_deref(), Some("tls unavailable"));
        assert!(result.validate().is_ok());
    }

    #[derive(Debug)]
    struct MockResolver {
        outcome: Result<(), ResolveError>,
    }

    impl HostResolver for MockResolver {
        fn resolve(
            &self,
            _host: &str,
            port: u16,
            _deadline: Instant,
        ) -> Result<Vec<SocketAddr>, ResolveError> {
            match self.outcome {
                Ok(()) => Ok(vec![SocketAddr::new(
                    std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
                    port,
                )]),
                Err(error) => Err(error),
            }
        }
    }

    #[test]
    fn system_resolver_fast_paths_ip_literals() {
        let resolver = SystemResolver::with_limit(1);
        let deadline = Instant::now();
        let addresses = resolver
            .resolve("192.0.2.1", 443, deadline)
            .expect("IP literal should resolve without a lookup slot");
        assert_eq!(
            addresses,
            vec![SocketAddr::new(
                std::net::IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 1)),
                443
            )]
        );
        let ipv6 = resolver
            .resolve("[2001:db8::1]", 8443, deadline)
            .expect("bracketed IPv6 literal should resolve without a lookup slot");
        assert_eq!(ipv6.len(), 1);
        assert_eq!(ipv6[0].port(), 8443);
    }

    #[test]
    fn system_resolver_times_out_slow_lookup_and_bounds_slots() {
        let resolver = SystemResolver::with_limit(1);
        let started = Instant::now();
        let slow = resolver.resolve_with_lookup(
            "slow.example",
            80,
            started + Duration::from_millis(100),
            |_, _| {
                thread::sleep(Duration::from_millis(400));
                Ok(vec![SocketAddr::new(
                    std::net::IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 1)),
                    80,
                )])
            },
        );
        assert_eq!(slow, Err(ResolveError::Timeout));
        assert!(started.elapsed() < Duration::from_millis(350));

        // 槽位被慢查询占用时，后续查询只等到自身截止时间
        // While the slow lookup holds the only slot, later lookups wait only until their own deadline
        let second_started = Instant::now();
        let queued = resolver.resolve_with_lookup(
            "queued.example",
            80,
            second_started + Duration::from_millis(80),
            |_, _| Ok(Vec::new()),
        );
        assert_eq!(queued, Err(ResolveError::Timeout));
        assert!(second_started.elapsed() < Duration::from_millis(300));

        thread::sleep(Duration::from_millis(350));
        let recovered = resolver.resolve_with_lookup(
            "example.com",
            80,
            Instant::now() + Duration::from_secs(1),
            |_, port| {
                Ok(vec![SocketAddr::new(
                    std::net::IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 2)),
                    port,
                )])
            },
        );
        assert_eq!(recovered.map(|addresses| addresses.len()), Ok(1));
    }

    #[test]
    fn system_resolver_classifies_lookup_failures() {
        let resolver = SystemResolver::with_limit(1);
        let failed = resolver.resolve_with_lookup(
            "example.invalid",
            80,
            Instant::now() + Duration::from_secs(1),
            |_, _| Err(std::io::Error::other("example lookup failure")),
        );
        assert_eq!(failed, Err(ResolveError::Failed));
        let empty = resolver.resolve_with_lookup(
            "example.invalid",
            80,
            Instant::now() + Duration::from_secs(1),
            |_, _| Ok(Vec::new()),
        );
        assert_eq!(empty, Err(ResolveError::Failed));
    }

    #[test]
    fn probes_classify_resolution_timeout_and_failure() {
        let timeout_resolver: Arc<dyn HostResolver> = Arc::new(MockResolver {
            outcome: Err(ResolveError::Timeout),
        });
        let failure_resolver: Arc<dyn HostResolver> = Arc::new(MockResolver {
            outcome: Err(ResolveError::Failed),
        });

        let tcp = example_action("svc-example-tcp-slow", "tcp", "slow.example:80", 5, 500);
        let result = execute_action_with(&tcp, 1_700_000_000_000, &timeout_resolver);
        assert!(!result.ok);
        assert_eq!(result.message.as_deref(), Some("timeout"));
        assert!(result.validate().is_ok());
        let result = execute_action_with(&tcp, 1_700_000_000_000, &failure_resolver);
        assert_eq!(result.message.as_deref(), Some("resolve failed"));
        assert!(result.validate().is_ok());

        let icmp = example_action("svc-example-icmp-slow", "icmp", "slow.example", 5, 500);
        let result = execute_action_with(&icmp, 1_700_000_000_000, &timeout_resolver);
        assert_eq!(result.message.as_deref(), Some("timeout"));
        let result = execute_action_with(&icmp, 1_700_000_000_000, &failure_resolver);
        assert_eq!(result.message.as_deref(), Some("resolve failed"));

        let http = example_action(
            "svc-example-http-slow",
            "http",
            "http://slow.example/",
            5,
            500,
        );
        let result = execute_action_with(&http, 1_700_000_000_000, &timeout_resolver);
        assert_eq!(result.message.as_deref(), Some("timeout"));
        assert!(result.validate().is_ok());
        let result = execute_action_with(&http, 1_700_000_000_000, &failure_resolver);
        assert_eq!(result.message.as_deref(), Some("resolve failed"));
        assert!(result.validate().is_ok());
    }

    #[test]
    fn probe_engine_keeps_caller_responsive_while_a_probe_times_out() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind example slow server");
        let port = listener
            .local_addr()
            .expect("example slow server address")
            .port();
        thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                let mut request = [0u8; 512];
                let _ = stream.read(&mut request);
                thread::sleep(Duration::from_millis(1200));
            }
        });
        let target = format!("http://127.0.0.1:{port}/");
        let action = example_action("svc-example-slow-engine", "http", &target, 5, 500);
        let engine = ProbeEngine::spawn();
        let mut buffer = ResultBuffer::new();
        buffer.set_actions(0, std::slice::from_ref(&action));
        engine.update_actions(0, vec![action]);

        let started = Instant::now();
        engine.drain_into(&mut buffer);
        assert!(started.elapsed() < Duration::from_millis(100));
        assert!(buffer.results().is_empty());

        let wait_started = Instant::now();
        let mut results = Vec::new();
        while wait_started.elapsed() < Duration::from_millis(1500) {
            engine.drain_into(&mut buffer);
            results = buffer.results();
            if !results.is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(results.len(), 1);
        assert!(!results[0].ok);
        assert_eq!(results[0].message.as_deref(), Some("timeout"));
        assert_eq!(results[0].service_id, "svc-example-slow-engine");
    }
}
