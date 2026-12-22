//! DDNS 配置校验与后台同步 worker
//! 校验负责域名规范化与按 provider 检查凭据；worker 定时读取 agent 最新上报的出口地址，按期望状态去重并在失败后按最大重试次数退避重试
//!
//! DDNS profile validation and the background sync worker
//! Validation normalises domains and checks credentials per provider; the worker periodically reads the egress addresses of each agent's newest report, skips unchanged desired states and retries failures with backoff up to the configured maximum

mod providers;

use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use lanx_db::{DdnsProfile, Store};
use lanx_proto::AgentReport;

use crate::ingest::{db_error_category, server_now_ms};

pub use providers::{
    Addresses, DdnsTransport, OutboundRequest, OutboundResponse, SystemTransport, update_profile,
    update_profile_with,
};

/// 支持的 DDNS provider 标识，顺序与后台表单一致
/// Supported DDNS provider identifiers, in the order used by the admin form
pub const PROVIDERS: &[&str] = &["webhook", "cloudflare", "tencentcloud", "he"];

/// 单个配置允许的域名数量上限
/// Maximum number of domains allowed in one profile
pub const MAX_DOMAINS: usize = 256;

/// 配置名称的最大字节数
/// Maximum byte length of a profile name
pub const MAX_NAME_LEN: usize = 128;

/// 凭据字段的最大字节数
/// Maximum byte length of a credential field
pub const MAX_CREDENTIAL_LEN: usize = 4096;

/// Webhook 地址的最大字节数
/// Maximum byte length of a webhook URL
pub const MAX_WEBHOOK_URL_LEN: usize = 2048;

/// IP 匹配规则的最大字节数
/// Maximum byte length of an IP match rule
pub const MAX_IP_MATCH_LEN: usize = 256;

/// Webhook 请求头与请求体模板的最大字节数
/// Maximum byte length of the webhook header and body templates
pub const MAX_WEBHOOK_TEMPLATE_LEN: usize = 16 * 1024;

/// 最大重试次数的合法范围起点
/// Lower bound of the valid retry count range
pub const MIN_MAX_RETRIES: u32 = 1;

/// 最大重试次数的合法范围终点
/// Upper bound of the valid retry count range
pub const MAX_MAX_RETRIES: u32 = 10;

/// 后台扫描间隔，单位秒
/// Background scan interval in seconds
pub const SCAN_INTERVAL_SECS: u64 = 15;

/// 失败后每次尝试增加的基础退避时间，单位毫秒
/// Base backoff added per attempt after a failure, in milliseconds
pub const RETRY_BASE_MS: u64 = 15_000;

/// 判断 DDNS 配置标识是否符合允许的字符与长度规则
/// Check whether a DDNS profile identifier uses the allowed characters and length
pub fn is_valid_profile_id(value: &str) -> bool {
    if value.is_empty() || value.len() > 64 {
        return false;
    }
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// 把域名规范化为小写 ASCII 形式，转换 IDN、去除末尾点、保序去重并限制数量
/// Normalise domains to lowercase ASCII form, converting IDN, removing a trailing dot, deduplicating in order and bounding the count
pub fn normalize_domains(domains: &[String]) -> Result<Vec<String>, &'static str> {
    if domains.len() > MAX_DOMAINS {
        return Err("too_many_domains");
    }
    let mut seen = HashSet::with_capacity(domains.len());
    let mut normalized = Vec::with_capacity(domains.len());
    for raw in domains {
        let trimmed = raw.trim().trim_end_matches('.');
        if trimmed.is_empty() {
            return Err("invalid_domain");
        }
        if trimmed
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
        {
            return Err("invalid_domain");
        }
        let ascii = idna::domain_to_ascii(trimmed).map_err(|_| "invalid_domain")?;
        let ascii = ascii.to_ascii_lowercase();
        if !is_valid_ascii_domain(&ascii) {
            return Err("invalid_domain");
        }
        if seen.insert(ascii.clone()) {
            normalized.push(ascii);
        }
    }
    Ok(normalized)
}

/// 判断规范化后的域名是否只包含合法主机标签
/// Check whether a normalised domain consists only of valid host labels
fn is_valid_ascii_domain(value: &str) -> bool {
    if value.is_empty() || value.len() > 253 {
        return false;
    }
    value.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    })
}

/// 校验完整 DDNS 配置，域名应已通过规范化
/// Validate a complete DDNS profile; domains are expected to be normalised already
pub fn validate_profile(profile: &DdnsProfile) -> Result<(), &'static str> {
    if profile.name.trim().is_empty()
        || profile.name.len() > MAX_NAME_LEN
        || profile.name.chars().any(char::is_control)
    {
        return Err("invalid_name");
    }
    if !PROVIDERS.contains(&profile.provider.as_str()) {
        return Err("unsupported_provider");
    }
    if !(MIN_MAX_RETRIES..=MAX_MAX_RETRIES).contains(&profile.max_retries) {
        return Err("invalid_max_retries");
    }
    if profile.domains.len() > MAX_DOMAINS
        || !profile.domains.iter().all(|d| is_valid_ascii_domain(d))
    {
        return Err("invalid_domain");
    }
    for credential in [&profile.access_id, &profile.access_secret] {
        if credential.len() > MAX_CREDENTIAL_LEN
            || credential.chars().any(|character| character.is_control())
        {
            return Err("invalid_credential");
        }
    }
    if profile.webhook_url.len() > MAX_WEBHOOK_URL_LEN
        || profile.webhook_request_body.len() > MAX_WEBHOOK_TEMPLATE_LEN
        || profile.webhook_headers.len() > MAX_WEBHOOK_TEMPLATE_LEN
    {
        return Err("invalid_webhook_config");
    }
    if !(1..=5).contains(&profile.webhook_method)
        || !(1..=2).contains(&profile.webhook_request_type)
    {
        return Err("invalid_webhook_config");
    }
    if !matches!(profile.ipv4_source.as_str(), "egress" | "interface")
        || !matches!(profile.ipv6_source.as_str(), "egress" | "interface")
    {
        return Err("invalid_ip_source");
    }
    for iface in [&profile.ipv4_interface, &profile.ipv6_interface] {
        if iface.len() > 64 || iface.chars().any(|character| character.is_control()) {
            return Err("invalid_interface");
        }
    }
    for rule in [&profile.ipv4_match, &profile.ipv6_match] {
        let trimmed = rule.trim();
        if rule.len() > MAX_IP_MATCH_LEN || rule.chars().any(char::is_control) {
            return Err("invalid_ip_match");
        }
        if !trimmed.is_empty() && !is_at_index_rule(trimmed) && regex::Regex::new(trimmed).is_err()
        {
            return Err("invalid_ip_match");
        }
    }
    if profile.enable_ipv4
        && profile.ipv4_source == "interface"
        && profile.ipv4_interface.trim().is_empty()
    {
        return Err("missing_interface");
    }
    if profile.enable_ipv6
        && profile.ipv6_source == "interface"
        && profile.ipv6_interface.trim().is_empty()
    {
        return Err("missing_interface");
    }
    if [
        &profile.notify_success_group_id,
        &profile.notify_failure_group_id,
    ]
    .into_iter()
    .any(|group| group.len() > 64 || group.chars().any(|character| character.is_control()))
    {
        return Err("invalid_notification_group");
    }
    match profile.provider.as_str() {
        "webhook" => validate_webhook(profile),
        "cloudflare" => {
            if profile.access_secret.is_empty() {
                return Err("missing_credential");
            }
            Ok(())
        }
        "tencentcloud" => {
            if profile.access_id.is_empty() || profile.access_secret.is_empty() {
                return Err("missing_credential");
            }
            Ok(())
        }
        "he" => {
            if profile.access_secret.is_empty() {
                return Err("missing_credential");
            }
            Ok(())
        }
        _ => Err("unsupported_provider"),
    }
}

/// 校验 webhook 配置的地址、请求头与请求体模板
/// Validate the URL, header and body templates of a webhook profile
fn validate_webhook(profile: &DdnsProfile) -> Result<(), &'static str> {
    if profile.webhook_url.is_empty() {
        return Err("missing_webhook_url");
    }
    crate::notifications::validate_http_url(&profile.webhook_url)
        .map_err(|_| "invalid_webhook_url")?;
    if !profile.webhook_headers.is_empty() {
        let parsed: serde_json::Value = serde_json::from_str(&profile.webhook_headers)
            .map_err(|_| "invalid_webhook_headers")?;
        let Some(headers) = parsed.as_object() else {
            return Err("invalid_webhook_headers");
        };
        if headers.len() > 64 {
            return Err("invalid_webhook_headers");
        }
        for (name, value) in headers {
            let Some(value) = value.as_str() else {
                return Err("invalid_webhook_headers");
            };
            if name.is_empty() || name.len() > 128 || !is_header_token(name) {
                return Err("invalid_webhook_headers");
            }
            if value.len() > 2048 || value.contains(['\r', '\n', '\0']) {
                return Err("invalid_webhook_headers");
            }
        }
    }
    if !profile.webhook_request_body.is_empty() {
        let parsed: serde_json::Value = serde_json::from_str(&profile.webhook_request_body)
            .map_err(|_| "invalid_webhook_body")?;
        if profile.webhook_request_type == 2 {
            let Some(object) = parsed.as_object() else {
                return Err("invalid_webhook_body");
            };
            if object.len() > 64
                || object.values().any(|value| {
                    !value.is_string() || value.as_str().is_some_and(|text| text.len() > 2048)
                })
            {
                return Err("invalid_webhook_body");
            }
        }
    }
    Ok(())
}

/// 判断字符串是否符合 HTTP 请求头名称的 token 规则
/// Check whether a string follows the HTTP header name token rules
fn is_header_token(value: &str) -> bool {
    !value.is_empty()
        && value.bytes().all(|byte| {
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
        })
}

/// 从上报中提取用于 DDNS 的 IPv4 与 IPv6 地址，缺失时按公共 IP 的协议族回退
/// Extract the IPv4 and IPv6 addresses for DDNS from a report, falling back to the public IP by family when an egress address is absent
pub fn addresses_from_report(report: &AgentReport) -> Addresses {
    let public_v4 = report
        .public_ip
        .as_deref()
        .filter(|value| value.parse::<Ipv4Addr>().is_ok())
        .map(ToOwned::to_owned);
    let public_v6 = report
        .public_ip
        .as_deref()
        .filter(|value| value.parse::<Ipv6Addr>().is_ok())
        .map(ToOwned::to_owned);
    Addresses {
        ipv4: report.egress_ipv4.clone().or(public_v4),
        ipv6: report.egress_ipv6.clone().or(public_v6),
    }
}

/// 按 DDNS 配置指定的来源（出口 IP 或指定网卡）从上报中解析 IPv4 / IPv6 地址
/// Resolve IPv4 and IPv6 addresses from a report according to each profile source (egress or named interface)
pub fn resolve_addresses(report: &AgentReport, profile: &DdnsProfile) -> Addresses {
    let egress = addresses_from_report(report);
    let ipv4 = if profile.ipv4_source == "interface" {
        pick_interface_ipv4(report, &profile.ipv4_interface, &profile.ipv4_match)
    } else {
        egress.ipv4
    };
    let ipv6 = if profile.ipv6_source == "interface" {
        pick_interface_ipv6(report, &profile.ipv6_interface, &profile.ipv6_match)
    } else {
        egress.ipv6
    };
    Addresses { ipv4, ipv6 }
}

/// 判断匹配规则是否为 @N 形式的序号
/// Check whether a match rule uses the @N index form
pub fn is_at_index_rule(rule: &str) -> bool {
    rule.strip_prefix('@')
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_digit()))
}

/// 按 ddns-go 的语义从可用地址中选择：空规则取第一个，@N 取第 N 个，其他视为正则表达式
/// Select from usable addresses with ddns-go semantics: an empty rule picks the first, @N picks the Nth and any other rule is a regular expression
pub fn select_matched_address(candidates: &[String], rule: &str) -> Option<String> {
    let first = candidates.first()?;
    let trimmed = rule.trim();
    if trimmed.is_empty() {
        return Some(first.clone());
    }
    if let Some(index_text) = trimmed.strip_prefix('@')
        && let Ok(index) = index_text.parse::<usize>()
    {
        if index == 0 {
            return None;
        }
        return Some(
            candidates
                .get(index - 1)
                .cloned()
                .unwrap_or_else(|| first.clone()),
        );
    }
    match regex::Regex::new(trimmed) {
        Ok(pattern) => candidates
            .iter()
            .find(|candidate| pattern.is_match(candidate))
            .cloned()
            .or_else(|| Some(first.clone())),
        Err(_) => Some(first.clone()),
    }
}

/// 按规则选择指定网卡地址族中可用的地址
/// Pick a usable address of the requested family from the named interface using the match rule
fn pick_interface_address(
    report: &AgentReport,
    interface: &str,
    ipv6: bool,
    rule: &str,
) -> Option<String> {
    let iface = report
        .metrics
        .networks
        .iter()
        .find(|net| net.interface == interface)?;
    let mut candidates = Vec::new();
    if ipv6 {
        for raw in &iface.ipv6_addrs {
            let trimmed = raw.trim().split('%').next().unwrap_or("").trim();
            if let Ok(addr) = trimmed.parse::<Ipv6Addr>()
                && is_usable_ipv6(addr)
            {
                candidates.push(addr.to_string());
            }
        }
    } else {
        for raw in &iface.ipv4_addrs {
            if let Ok(addr) = raw.trim().parse::<Ipv4Addr>()
                && is_usable_ipv4(addr)
            {
                candidates.push(addr.to_string());
            }
        }
    }
    select_matched_address(&candidates, rule)
}

fn is_usable_ipv4(addr: Ipv4Addr) -> bool {
    !addr.is_loopback() && !addr.is_link_local() && !addr.is_unspecified()
}

fn is_usable_ipv6(addr: Ipv6Addr) -> bool {
    let seg0 = addr.segments()[0];
    let is_link_local = (seg0 & 0xffc0) == 0xfe80;
    !addr.is_loopback() && !addr.is_unspecified() && !is_link_local
}

fn pick_interface_ipv4(report: &AgentReport, interface: &str, rule: &str) -> Option<String> {
    pick_interface_address(report, interface, false, rule)
}

fn pick_interface_ipv6(report: &AgentReport, interface: &str, rule: &str) -> Option<String> {
    pick_interface_address(report, interface, true, rule)
}

/// 一个 agent 与一个 DDNS 配置的同步状态
/// Synchronisation state of one agent and one DDNS profile
#[derive(Default)]
struct TaskState {
    desired: Option<String>,
    last_success: Option<String>,
    attempts: u32,
    next_retry_ms: u64,
}

/// DDNS worker 的进程内状态，只在 worker 线程内访问
/// In-process state of the DDNS worker, accessed only by the worker thread
#[derive(Default)]
struct WorkerState {
    tasks: HashMap<(String, String), TaskState>,
}

/// 生成期望状态指纹，仅包含影响 DNS 记录的 provider、开关、域名与有效地址
/// Build the desired-state fingerprint solely from DNS-affecting fields: provider, switches, domains and enabled addresses
fn desired_fingerprint(profile: &DdnsProfile, addresses: &Addresses) -> String {
    let ipv4 = if profile.enable_ipv4 {
        addresses.ipv4.as_deref().unwrap_or("")
    } else {
        ""
    };
    let ipv6 = if profile.enable_ipv6 {
        addresses.ipv6.as_deref().unwrap_or("")
    } else {
        ""
    };
    format!(
        "{}|{}|{}|{}|{}|{}",
        profile.provider,
        profile.enable_ipv4,
        profile.enable_ipv6,
        profile.domains.join(","),
        ipv4,
        ipv6,
    )
}

fn send_ddns_notification(
    store: &dyn Store,
    profile: &DdnsProfile,
    group_id: &str,
    agent_id: &str,
    addresses: &Addresses,
    error: Option<&str>,
    now_ms: u64,
) {
    if group_id.trim().is_empty() {
        return;
    }
    let mut ip_parts = Vec::new();
    if profile.enable_ipv4
        && let Some(ip) = addresses.ipv4.as_deref()
    {
        ip_parts.push(format!("IPv4: {ip}"));
    }
    if profile.enable_ipv6
        && let Some(ip) = addresses.ipv6.as_deref()
    {
        ip_parts.push(format!("IPv6: {ip}"));
    }
    let ip_summary = if ip_parts.is_empty() {
        "-".to_owned()
    } else {
        ip_parts.join(", ")
    };
    let domains = profile.domains.join(", ");
    let (event, title, body, value) = match error {
        None => (
            "ddns_updated",
            format!("DDNS updated: {}", profile.name),
            format!(
                "Profile: {}\nNode: {}\nDomains: {}\n{}",
                profile.name, agent_id, domains, ip_summary
            ),
            ip_summary,
        ),
        Some(err) => (
            "ddns_failed",
            format!("DDNS update failed: {}", profile.name),
            format!(
                "Profile: {}\nNode: {}\nDomains: {}\n{}\nError: {}",
                profile.name, agent_id, domains, ip_summary, err
            ),
            err.to_owned(),
        ),
    };
    let payload = crate::notifications::NotificationPayload {
        title,
        body,
        rule_name: profile.name.clone(),
        target: agent_id.to_owned(),
        event: event.to_owned(),
        value,
        timestamp: now_ms,
    };
    crate::notifications::send_notification_to_group(store, group_id, &payload);
}

/// 执行一轮 DDNS 同步，供 worker 与测试调用
/// Run one DDNS synchronisation pass for the worker and tests
fn sync_once<F>(store: &dyn Store, state: &mut WorkerState, now_ms: u64, update: &F)
where
    F: Fn(&DdnsProfile, &[String], &Addresses) -> Result<(), String>,
{
    let profiles = match store.list_ddns_profiles() {
        Ok(profiles) => profiles,
        Err(error) => {
            eprintln!(
                "lanx-server: failed to list DDNS profiles ({})",
                db_error_category(&error)
            );
            return;
        }
    };
    let metadata = match store.list_agent_metadata() {
        Ok(metadata) => metadata,
        Err(error) => {
            eprintln!(
                "lanx-server: failed to list agent metadata for DDNS ({})",
                db_error_category(&error)
            );
            return;
        }
    };
    let profile_map: HashMap<&str, &DdnsProfile> = profiles
        .iter()
        .map(|profile| (profile.id.as_str(), profile))
        .collect();
    let mut active: HashSet<(String, String)> = HashSet::new();

    for (agent_id, entry) in &metadata {
        if !entry.enable_ddns || entry.ddns_profiles.is_empty() {
            continue;
        }
        let report = match store.latest_report(agent_id) {
            Ok(Some(report)) => report,
            Ok(None) => continue,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read the latest report for DDNS ({})",
                    db_error_category(&error)
                );
                continue;
            }
        };
        for profile_id in &entry.ddns_profiles {
            let Some(profile) = profile_map.get(profile_id.as_str()) else {
                continue;
            };
            let addresses = resolve_addresses(&report, profile);
            let has_needed_ip = (profile.enable_ipv4 && addresses.ipv4.is_some())
                || (profile.enable_ipv6 && addresses.ipv6.is_some())
                || addresses.ipv4.is_some()
                || addresses.ipv6.is_some();
            if !has_needed_ip {
                continue;
            }
            let key = (agent_id.clone(), profile_id.clone());
            active.insert(key.clone());
            let fingerprint = desired_fingerprint(profile, &addresses);
            let task = state.tasks.entry(key).or_default();
            if task.last_success.as_deref() == Some(fingerprint.as_str()) {
                continue;
            }
            if task.desired.as_deref() != Some(fingerprint.as_str()) {
                task.desired = Some(fingerprint);
                task.attempts = 0;
                task.next_retry_ms = 0;
            }
            let max_attempts = profile.max_retries.clamp(MIN_MAX_RETRIES, MAX_MAX_RETRIES);
            if task.attempts >= max_attempts || now_ms < task.next_retry_ms {
                continue;
            }
            match update(profile, &profile.domains, &addresses) {
                Ok(()) => {
                    task.last_success = task.desired.clone();
                    task.attempts = 0;
                    task.next_retry_ms = 0;
                    eprintln!(
                        "lanx-server: DDNS update succeeded for agent {agent_id} profile {profile_id}"
                    );
                    if !profile.notify_success_group_id.trim().is_empty() {
                        send_ddns_notification(
                            store,
                            profile,
                            &profile.notify_success_group_id,
                            agent_id,
                            &addresses,
                            None,
                            now_ms,
                        );
                    }
                }
                Err(error) => {
                    task.attempts = task.attempts.saturating_add(1);
                    task.next_retry_ms = now_ms.saturating_add(
                        RETRY_BASE_MS.saturating_mul(u64::from(task.attempts.max(1))),
                    );
                    eprintln!(
                        "lanx-server: DDNS update failed for agent {agent_id} profile {profile_id} attempt {}/{} ({error})",
                        task.attempts, max_attempts
                    );
                    if !profile.notify_failure_group_id.trim().is_empty()
                        && task.attempts >= max_attempts
                    {
                        send_ddns_notification(
                            store,
                            profile,
                            &profile.notify_failure_group_id,
                            agent_id,
                            &addresses,
                            Some(&error),
                            now_ms,
                        );
                    }
                }
            }
        }
    }
    state.tasks.retain(|key, _| active.contains(key));
}

const DDNS_LEASE_NAME: &str = "ddns_worker";
const DDNS_LEASE_TTL_MS: u64 = 30_000;

/// 启动后台 DDNS 同步线程（通过 `worker_leases` 租约保证多副本下同一时刻只有一个 Leader 执行）
/// Spawn the background DDNS synchronisation thread guarded by `worker_leases` so only one replica runs per tick
pub fn spawn_worker(store: Arc<dyn Store>, shutdown: Arc<AtomicBool>) -> JoinHandle<()> {
    thread::spawn(move || {
        let owner_id = match crate::notifications::lease_owner_id() {
            Ok(id) => id,
            Err(error) => {
                eprintln!(
                    "lanx-server: ddns worker disabled because lease owner id failed: {error}"
                );
                return;
            }
        };
        let mut state = WorkerState::default();
        while !shutdown.load(Ordering::Relaxed) {
            let now_ms = server_now_ms();
            if store
                .try_acquire_lease(DDNS_LEASE_NAME, &owner_id, now_ms, DDNS_LEASE_TTL_MS)
                .unwrap_or(false)
            {
                crate::notifications::run_with_lease_renewal(
                    Arc::clone(&store),
                    DDNS_LEASE_NAME,
                    &owner_id,
                    DDNS_LEASE_TTL_MS,
                    server_now_ms,
                    || {
                        sync_once(
                            store.as_ref(),
                            &mut state,
                            now_ms,
                            &|profile, domains, addresses| {
                                update_profile(profile, domains, addresses)
                            },
                        );
                    },
                );
            }
            for _ in 0..SCAN_INTERVAL_SECS {
                if shutdown.load(Ordering::Relaxed) {
                    break;
                }
                thread::sleep(Duration::from_secs(1));
            }
        }
        let _ = store.release_lease(DDNS_LEASE_NAME, &owner_id);
    })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use lanx_db::{AgentMetadataInput, DdnsProfile, Store};
    use lanx_proto::{
        AgentReport, CpuMetrics, MemoryMetrics, Metrics, NetworkMetrics, SCHEMA_VERSION,
    };

    use super::{
        Addresses, WorkerState, addresses_from_report, is_valid_profile_id, normalize_domains,
        resolve_addresses, select_matched_address, sync_once, validate_profile,
    };

    fn memory_store() -> Arc<dyn Store> {
        let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
        store.migrate().expect("migrate the in-memory store");
        store
    }

    fn example_profile() -> DdnsProfile {
        DdnsProfile {
            id: "ddns-example-000001".to_owned(),
            name: "Example DDNS".to_owned(),
            provider: "webhook".to_owned(),
            enable_ipv4: true,
            enable_ipv6: false,
            max_retries: 3,
            domains: vec!["home.example.com".to_owned()],
            access_id: String::new(),
            access_secret: String::new(),
            webhook_url: "https://example.com/update".to_owned(),
            webhook_method: 1,
            webhook_request_type: 1,
            webhook_request_body: String::new(),
            webhook_headers: String::new(),
            ipv4_source: "egress".to_owned(),
            ipv4_interface: String::new(),
            ipv4_match: String::new(),
            ipv6_source: "egress".to_owned(),
            ipv6_interface: String::new(),
            ipv6_match: String::new(),
            notify_success_group_id: String::new(),
            notify_failure_group_id: String::new(),
            created_ms: 1_000,
            updated_ms: 1_000,
        }
    }

    fn example_report(agent_id: &str, timestamp_ms: u64, ipv4: Option<&str>) -> AgentReport {
        AgentReport {
            schema_version: SCHEMA_VERSION,
            agent_id: agent_id.to_owned(),
            hostname: "example-host".to_owned(),
            os: "linux".to_owned(),
            arch: "x86_64".to_owned(),
            agent_version: "0.1.0".to_owned(),
            os_name: None,
            os_version: None,
            cpu_model: None,
            region: None,
            public_ip: None,
            egress_ipv4: ipv4.map(ToOwned::to_owned),
            egress_ipv6: None,
            timestamp_ms,
            metrics: Metrics {
                cpu: CpuMetrics {
                    usage_percent: 0.0,
                    per_core_percent: Vec::new(),
                },
                memory: MemoryMetrics {
                    total_bytes: 0,
                    used_bytes: 0,
                    available_bytes: 0,
                    swap_total_bytes: 0,
                    swap_used_bytes: 0,
                },
                disks: Vec::new(),
                networks: Vec::new(),
                processes: None,
                connections: None,
                load: None,
                uptime_seconds: 1,
            },
            service_results: Vec::new(),
        }
    }

    fn bind_agent(
        store: &Arc<dyn Store>,
        agent_id: &str,
        enable_ddns: bool,
        profiles: Vec<String>,
    ) {
        store
            .upsert_agent_metadata(
                agent_id,
                &AgentMetadataInput {
                    enable_ddns,
                    ddns_profiles: profiles,
                    ..AgentMetadataInput::default()
                },
            )
            .expect("store agent metadata");
    }

    #[test]
    fn normalizes_domains_for_ascii_and_idn() {
        let domains = vec![
            " Example.COM. ".to_owned(),
            "example.com".to_owned(),
            "bücher.example".to_owned(),
            "a.example".to_owned(),
        ];
        assert_eq!(
            normalize_domains(&domains).expect("normalised domains"),
            vec![
                "example.com".to_owned(),
                "xn--bcher-kva.example".to_owned(),
                "a.example".to_owned(),
            ]
        );
        for invalid in [
            vec!["".to_owned()],
            vec!["bad domain.example".to_owned()],
            vec!["-bad.example".to_owned()],
            vec!["bad-.example".to_owned()],
            vec!["bad/name.example".to_owned()],
            vec!["bad\n.example".to_owned()],
        ] {
            assert!(normalize_domains(&invalid).is_err(), "{invalid:?}");
        }
        let too_many = vec!["a.example".to_owned(); super::MAX_DOMAINS + 1];
        assert!(normalize_domains(&too_many).is_err());
    }

    #[test]
    fn validates_provider_credentials_and_limits() {
        let mut profile = example_profile();
        assert!(validate_profile(&profile).is_ok());
        assert!(is_valid_profile_id("ddns-example-000001"));
        assert!(!is_valid_profile_id(""));
        assert!(!is_valid_profile_id("bad id"));

        profile.provider = "cloudflare".to_owned();
        profile.access_secret = String::new();
        assert_eq!(validate_profile(&profile), Err("missing_credential"));
        profile.access_secret = "example-token".to_owned();
        assert!(validate_profile(&profile).is_ok());

        profile.provider = "tencentcloud".to_owned();
        profile.access_id = String::new();
        assert_eq!(validate_profile(&profile), Err("missing_credential"));
        profile.access_id = "example-id".to_owned();
        assert!(validate_profile(&profile).is_ok());

        profile.provider = "he".to_owned();
        profile.access_secret = String::new();
        assert_eq!(validate_profile(&profile), Err("missing_credential"));
        profile.access_secret = "example-key".to_owned();
        assert!(validate_profile(&profile).is_ok());

        profile.provider = "webhook".to_owned();
        profile.webhook_url = String::new();
        assert_eq!(validate_profile(&profile), Err("missing_webhook_url"));
        profile.webhook_url = "ftp://example.com/update".to_owned();
        assert_eq!(validate_profile(&profile), Err("invalid_webhook_url"));
        profile.webhook_url = "https://example.com/update".to_owned();
        assert!(validate_profile(&profile).is_ok());
        profile.webhook_url = "http://user:pass@example.com/update".to_owned();
        assert_eq!(validate_profile(&profile), Err("invalid_webhook_url"));
        profile.webhook_url = "https://example.com/update".to_owned();
        profile.webhook_headers = "not json".to_owned();
        assert_eq!(validate_profile(&profile), Err("invalid_webhook_headers"));
        profile.webhook_headers = r#"{"Bad Header":"value"}"#.to_owned();
        assert_eq!(validate_profile(&profile), Err("invalid_webhook_headers"));
        profile.webhook_headers = r#"{"X-Example":"value\r\nInjected: yes"}"#.to_owned();
        assert_eq!(validate_profile(&profile), Err("invalid_webhook_headers"));
        profile.webhook_headers = String::new();
        profile.webhook_request_type = 2;
        profile.webhook_request_body = "not json".to_owned();
        assert_eq!(validate_profile(&profile), Err("invalid_webhook_body"));
        profile.webhook_request_body = r##"{"host":"#domain#"}"##.to_owned();
        assert!(validate_profile(&profile).is_ok());
        profile.webhook_request_type = 1;
        profile.webhook_request_body = "not json".to_owned();
        assert_eq!(validate_profile(&profile), Err("invalid_webhook_body"));
        profile.webhook_request_body = String::new();

        profile.provider = "unsupported".to_owned();
        assert_eq!(validate_profile(&profile), Err("unsupported_provider"));
        profile.provider = "webhook".to_owned();
        profile.max_retries = 0;
        assert_eq!(validate_profile(&profile), Err("invalid_max_retries"));
        profile.max_retries = 11;
        assert_eq!(validate_profile(&profile), Err("invalid_max_retries"));
        profile.max_retries = 3;
        profile.name = String::new();
        assert_eq!(validate_profile(&profile), Err("invalid_name"));
    }

    #[test]
    fn extracts_egress_addresses_with_public_ip_fallback() {
        let mut report = example_report("example-agent", 1_000, Some("192.0.2.10"));
        report.egress_ipv6 = Some("2001:db8::10".to_owned());
        let addresses = addresses_from_report(&report);
        assert_eq!(addresses.ipv4.as_deref(), Some("192.0.2.10"));
        assert_eq!(addresses.ipv6.as_deref(), Some("2001:db8::10"));

        let mut report = example_report("example-agent", 1_000, None);
        report.public_ip = Some("192.0.2.20".to_owned());
        let addresses = addresses_from_report(&report);
        assert_eq!(addresses.ipv4.as_deref(), Some("192.0.2.20"));
        assert_eq!(addresses.ipv6, None);

        let mut report = example_report("example-agent", 1_000, None);
        report.public_ip = Some("2001:db8::20".to_owned());
        let addresses = addresses_from_report(&report);
        assert_eq!(addresses.ipv4, None);
        assert_eq!(addresses.ipv6.as_deref(), Some("2001:db8::20"));
    }

    #[test]
    fn interface_match_selects_indexed_or_regex_addresses() {
        let mut report = example_report("example-agent", 1_000, Some("192.0.2.10"));
        report.metrics.networks = vec![NetworkMetrics {
            interface: "eth0".to_owned(),
            rx_bytes: 0,
            tx_bytes: 0,
            rx_bytes_per_sec: 0.0,
            tx_bytes_per_sec: 0.0,
            mac_address: None,
            ipv4_addrs: vec![
                "192.0.2.20".to_owned(),
                "127.0.0.1".to_owned(),
                "192.0.2.30".to_owned(),
            ],
            ipv6_addrs: vec![
                "fe80::1".to_owned(),
                "2001:db8::1".to_owned(),
                "2001:db8::2".to_owned(),
                "2001:db8::3".to_owned(),
            ],
        }];
        let mut profile = example_profile();
        profile.enable_ipv4 = true;
        profile.enable_ipv6 = true;
        profile.ipv4_source = "interface".to_owned();
        profile.ipv4_interface = "eth0".to_owned();
        profile.ipv6_source = "interface".to_owned();
        profile.ipv6_interface = "eth0".to_owned();

        let addresses = resolve_addresses(&report, &profile);
        assert_eq!(addresses.ipv4.as_deref(), Some("192.0.2.20"));
        assert_eq!(addresses.ipv6.as_deref(), Some("2001:db8::1"));

        profile.ipv4_match = "@2".to_owned();
        profile.ipv6_match = "@3".to_owned();
        let addresses = resolve_addresses(&report, &profile);
        assert_eq!(addresses.ipv4.as_deref(), Some("192.0.2.30"));
        assert_eq!(addresses.ipv6.as_deref(), Some("2001:db8::3"));

        profile.ipv4_match = r"^192\.0\.2\.30$".to_owned();
        profile.ipv6_match = r"^2001:db8::2$".to_owned();
        let addresses = resolve_addresses(&report, &profile);
        assert_eq!(addresses.ipv4.as_deref(), Some("192.0.2.30"));
        assert_eq!(addresses.ipv6.as_deref(), Some("2001:db8::2"));

        assert_eq!(select_matched_address(&[], "@1"), None);
        let candidates = vec!["2001:db8::1".to_owned(), "2001:db8::2".to_owned()];
        assert_eq!(
            select_matched_address(&candidates, "@9").as_deref(),
            Some("2001:db8::1")
        );
        assert_eq!(select_matched_address(&candidates, "@0"), None);
        assert_eq!(
            select_matched_address(&candidates, "no-match").as_deref(),
            Some("2001:db8::1")
        );

        profile.ipv6_match = "(".to_owned();
        assert_eq!(validate_profile(&profile), Err("invalid_ip_match"));
        profile.ipv6_match = "@12".to_owned();
        assert!(validate_profile(&profile).is_ok());
    }

    #[test]
    fn worker_updates_once_per_desired_state_and_resets_on_ip_change() {
        let store = memory_store();
        store
            .upsert_ddns_profile(&example_profile())
            .expect("store the DDNS profile");
        bind_agent(
            &store,
            "example-agent",
            true,
            vec!["ddns-example-000001".to_owned()],
        );
        store
            .save_report(
                &example_report("example-agent", 1_000, Some("192.0.2.10")),
                1_000,
            )
            .expect("save the first report");

        let calls = AtomicUsize::new(0);
        let seen = Mutex::new(Vec::new());
        let mut state = WorkerState::default();
        let update = |_profile: &DdnsProfile, _domains: &[String], addresses: &Addresses| {
            calls.fetch_add(1, Ordering::SeqCst);
            seen.lock().expect("lock seen").push(addresses.clone());
            Ok(())
        };
        sync_once(store.as_ref(), &mut state, 2_000, &update);
        sync_once(store.as_ref(), &mut state, 3_000, &update);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // 仅变更 updated_ms 时 DNS 目标未变，不覆写也不重复通知
        // Updating only updated_ms keeps the DNS target unchanged, so skip overwriting and notifying
        let mut touched = example_profile();
        touched.updated_ms = touched.updated_ms.saturating_add(10_000);
        store
            .upsert_ddns_profile(&touched)
            .expect("touch the DDNS profile");
        sync_once(store.as_ref(), &mut state, 3_500, &update);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        assert_eq!(
            seen.lock().expect("lock seen").as_slice(),
            &[Addresses {
                ipv4: Some("192.0.2.10".to_owned()),
                ipv6: None,
            }]
        );

        store
            .save_report(
                &example_report("example-agent", 4_000, Some("192.0.2.20")),
                4_000,
            )
            .expect("save the changed report");
        sync_once(store.as_ref(), &mut state, 5_000, &update);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(
            seen.lock().expect("lock seen")[1].ipv4.as_deref(),
            Some("192.0.2.20")
        );

        bind_agent(&store, "example-agent", false, Vec::new());
        sync_once(store.as_ref(), &mut state, 6_000, &update);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(state.tasks.is_empty());
    }

    #[test]
    fn worker_retries_failures_up_to_the_limit_and_resets_on_change() {
        let store = memory_store();
        store
            .upsert_ddns_profile(&DdnsProfile {
                max_retries: 2,
                ..example_profile()
            })
            .expect("store the DDNS profile");
        bind_agent(
            &store,
            "example-agent",
            true,
            vec!["ddns-example-000001".to_owned()],
        );
        store
            .save_report(
                &example_report("example-agent", 1_000, Some("192.0.2.10")),
                1_000,
            )
            .expect("save the first report");

        let calls = AtomicUsize::new(0);
        let mut state = WorkerState::default();
        let update = |_profile: &DdnsProfile, _domains: &[String], _addresses: &Addresses| {
            calls.fetch_add(1, Ordering::SeqCst);
            Err("example_failure".to_owned())
        };
        sync_once(store.as_ref(), &mut state, 10_000, &update);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        sync_once(store.as_ref(), &mut state, 11_000, &update);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        sync_once(store.as_ref(), &mut state, 25_000, &update);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        sync_once(store.as_ref(), &mut state, 100_000, &update);
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        store
            .save_report(
                &example_report("example-agent", 101_000, Some("192.0.2.20")),
                101_000,
            )
            .expect("save the changed report");
        sync_once(store.as_ref(), &mut state, 102_000, &update);
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }
}
