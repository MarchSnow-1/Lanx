// Web API 请求与响应 DTO 及通用校验辅助函数
// Web API request/response DTOs and shared validation helpers
use super::*;

#[derive(Serialize)]
pub(super) struct LoginBody {
    pub(super) ok: bool,
    pub(super) expires_in_seconds: u64,
}

#[derive(Serialize)]
pub(super) struct OkBody {
    pub(super) ok: bool,
}

#[derive(Serialize)]
pub(super) struct SessionBody {
    pub(super) ok: bool,
    pub(super) authenticated: bool,
    pub(super) expires_in_seconds: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) server_version: Option<&'static str>,
}

#[derive(Serialize)]
pub(super) struct AgentsBody<'a> {
    pub(super) ok: bool,
    pub(super) server_time_ms: u64,
    pub(super) offline_after_seconds: u64,
    pub(super) agents: Vec<AgentView<'a>>,
}

#[derive(Serialize)]
pub(super) struct AgentView<'a> {
    pub(super) agent_id: &'a str,
    pub(super) hostname: &'a str,
    pub(super) os: &'a str,
    pub(super) arch: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) agent_version: Option<&'a str>,
    pub(super) os_name: Option<&'a str>,
    pub(super) os_version: Option<&'a str>,
    pub(super) cpu_model: Option<&'a str>,
    pub(super) region: Option<&'a str>,
    pub(super) public_ip: Option<&'a str>,
    pub(super) last_seen_ms: u64,
    pub(super) online: bool,
    pub(super) display_name: Option<&'a str>,
    pub(super) tags: &'a [String],
    pub(super) group_name: Option<&'a str>,
    pub(super) display_index: i64,
    pub(super) hide_for_guest: bool,
    pub(super) note: Option<&'a str>,
    pub(super) public_note: Option<&'a str>,
    pub(super) latest: &'a Option<lanx_proto::AgentReport>,
}

#[derive(Serialize)]
pub(super) struct PublicAgentsBody<'a> {
    pub(super) ok: bool,
    pub(super) server_time_ms: u64,
    pub(super) offline_after_seconds: u64,
    pub(super) agents: Vec<PublicAgentView<'a>>,
}

#[derive(Serialize)]
pub(super) struct PublicAgentView<'a> {
    pub(super) agent_id: &'a str,
    pub(super) hostname: &'a str,
    pub(super) os: &'a str,
    pub(super) arch: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) agent_version: Option<&'a str>,
    pub(super) os_name: Option<&'a str>,
    pub(super) os_version: Option<&'a str>,
    pub(super) cpu_model: Option<&'a str>,
    pub(super) region: Option<&'a str>,
    pub(super) public_ip: Option<&'a str>,
    pub(super) last_seen_ms: u64,
    pub(super) online: bool,
    pub(super) display_name: Option<&'a str>,
    pub(super) tags: &'a [String],
    pub(super) group_name: Option<&'a str>,
    pub(super) display_index: i64,
    pub(super) public_note: Option<&'a str>,
    pub(super) uptime_seconds: Option<u64>,
    pub(super) cpu_percent: Option<f64>,
    pub(super) memory_total_bytes: Option<u64>,
    pub(super) memory_used_bytes: Option<u64>,
    pub(super) swap_total_bytes: Option<u64>,
    pub(super) swap_used_bytes: Option<u64>,
    pub(super) disk_total_bytes: Option<u64>,
    pub(super) disk_used_bytes: Option<u64>,
    pub(super) net_rx_bytes: Option<u64>,
    pub(super) net_tx_bytes: Option<u64>,
    pub(super) net_rx_bytes_per_sec: Option<f64>,
    pub(super) net_tx_bytes_per_sec: Option<f64>,
    pub(super) load: Option<PublicLoad>,
}

#[derive(Serialize)]
pub(super) struct PublicLoad {
    pub(super) one: f64,
    pub(super) five: f64,
    pub(super) fifteen: f64,
}

#[derive(Serialize)]
pub(super) struct PublicAgentDetailBody<'a> {
    pub(super) ok: bool,
    pub(super) server_time_ms: u64,
    pub(super) offline_after_seconds: u64,
    pub(super) agent: PublicAgentDetail<'a>,
}

#[derive(Serialize)]
pub(super) struct PublicAgentDetail<'a> {
    #[serde(flatten)]
    pub(super) summary: PublicAgentView<'a>,
    pub(super) latest: Option<PublicLatest<'a>>,
}

#[derive(Serialize)]
pub(super) struct PublicLatest<'a> {
    pub(super) timestamp_ms: u64,
    pub(super) metrics: &'a Metrics,
}

#[derive(Deserialize)]
pub(super) struct NotificationChannelInput {
    pub(super) id: Option<String>,
    pub(super) name: String,
    pub(super) kind: String,
    pub(super) enabled: Option<bool>,
    pub(super) config: serde_json::Value,
}

#[derive(Serialize)]
pub(super) struct NotificationChannelsBody {
    pub(super) ok: bool,
    pub(super) channels: Vec<NotificationChannelView>,
}

#[derive(Serialize)]
pub(super) struct NotificationChannelBody {
    pub(super) ok: bool,
    pub(super) channel: NotificationChannelView,
}

#[derive(Serialize)]
pub(super) struct NotificationChannelView {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) kind: String,
    pub(super) enabled: bool,
    pub(super) config: serde_json::Value,
    pub(super) created_at_ms: u64,
    pub(super) updated_at_ms: u64,
}

impl From<lanx_db::NotificationChannel> for NotificationChannelView {
    fn from(c: lanx_db::NotificationChannel) -> Self {
        let config = serde_json::from_str(&c.config_json)
            .unwrap_or(serde_json::Value::String(c.config_json));
        Self {
            id: c.id,
            name: c.name,
            kind: c.kind,
            enabled: c.enabled,
            config,
            created_at_ms: c.created_at_ms,
            updated_at_ms: c.updated_at_ms,
        }
    }
}

#[derive(Deserialize)]
pub(super) struct NotificationGroupInput {
    pub(super) id: Option<String>,
    pub(super) name: String,
    pub(super) channel_ids: Vec<String>,
}

#[derive(Serialize)]
pub(super) struct NotificationGroupsBody {
    pub(super) ok: bool,
    pub(super) groups: Vec<NotificationGroupView>,
}

#[derive(Serialize)]
pub(super) struct NotificationGroupBody {
    pub(super) ok: bool,
    pub(super) group: NotificationGroupView,
}

#[derive(Serialize)]
pub(super) struct NotificationGroupView {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) channel_ids: Vec<String>,
    pub(super) created_at_ms: u64,
    pub(super) updated_at_ms: u64,
}

impl From<lanx_db::NotificationGroup> for NotificationGroupView {
    fn from(g: lanx_db::NotificationGroup) -> Self {
        Self {
            id: g.id,
            name: g.name,
            channel_ids: g.channel_ids,
            created_at_ms: g.created_at_ms,
            updated_at_ms: g.updated_at_ms,
        }
    }
}

#[derive(Deserialize)]
pub(super) struct AlertRuleInput {
    pub(super) id: Option<String>,
    pub(super) name: String,
    pub(super) enabled: Option<bool>,
    pub(super) rule_type: String,
    #[serde(default)]
    pub(super) params: serde_json::Value,
    pub(super) scope_groups: Option<Vec<String>>,
    pub(super) scope_agents: Option<Vec<String>>,
    pub(super) scope_services: Option<Vec<String>>,
    pub(super) notification_group_id: String,
    pub(super) cooldown_seconds: Option<u32>,
    pub(super) notify_recovery: Option<bool>,
}

#[derive(Serialize)]
pub(super) struct AlertRulesBody {
    pub(super) ok: bool,
    pub(super) rules: Vec<AlertRuleView>,
}

#[derive(Serialize)]
pub(super) struct AlertRuleBody {
    pub(super) ok: bool,
    pub(super) rule: AlertRuleView,
}

#[derive(Serialize)]
pub(super) struct AlertRuleView {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) enabled: bool,
    pub(super) rule_type: String,
    pub(super) params: serde_json::Value,
    pub(super) scope_groups: Vec<String>,
    pub(super) scope_agents: Vec<String>,
    pub(super) scope_services: Vec<String>,
    pub(super) notification_group_id: String,
    pub(super) cooldown_seconds: u32,
    pub(super) notify_recovery: bool,
    pub(super) created_at_ms: u64,
    pub(super) updated_at_ms: u64,
}

impl From<lanx_db::AlertRule> for AlertRuleView {
    fn from(r: lanx_db::AlertRule) -> Self {
        let params = serde_json::from_str(&r.params_json)
            .unwrap_or(serde_json::Value::String(r.params_json));
        Self {
            id: r.id,
            name: r.name,
            enabled: r.enabled,
            rule_type: r.rule_type,
            params,
            scope_groups: r.scope_groups,
            scope_agents: r.scope_agents,
            scope_services: r.scope_services,
            notification_group_id: r.notification_group_id,
            cooldown_seconds: r.cooldown_seconds,
            notify_recovery: r.notify_recovery,
            created_at_ms: r.created_at_ms,
            updated_at_ms: r.updated_at_ms,
        }
    }
}

#[derive(Serialize)]
pub(super) struct AdminAgentDetailBody {
    pub(super) ok: bool,
    pub(super) agent: AdminAgentDetail,
}

#[derive(Serialize)]
pub(super) struct AdminAgentDetail {
    pub(super) agent_id: String,
    pub(super) hostname: String,
    pub(super) display_name: Option<String>,
    pub(super) os: String,
    pub(super) os_name: Option<String>,
    pub(super) os_version: Option<String>,
    pub(super) arch: String,
    pub(super) cpu_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) agent_version: Option<String>,
    pub(super) region: Option<String>,
    pub(super) online: bool,
    pub(super) last_seen_ms: u64,
    pub(super) created_at_ms: Option<u64>,
    pub(super) egress_ipv4: Option<String>,
    pub(super) egress_ipv6: Option<String>,
    pub(super) interfaces: Vec<AdminNetworkInterfaceDetail>,
}

#[derive(Serialize)]
pub(super) struct AdminNetworkInterfaceDetail {
    pub(super) name: String,
    pub(super) mac_address: Option<String>,
    pub(super) ipv4_addrs: Vec<String>,
    pub(super) ipv6_addrs: Vec<String>,
    pub(super) rx_bytes: u64,
    pub(super) tx_bytes: u64,
}

#[derive(Serialize)]
pub(super) struct AdminAgentsBody {
    pub(super) ok: bool,
    pub(super) agents: Vec<AdminAgentView>,
}

#[derive(Serialize)]
pub(super) struct AdminAgentView {
    pub(super) agent_id: String,
    pub(super) source: &'static str,
    pub(super) online: bool,
    pub(super) last_seen_ms: Option<u64>,
    pub(super) hostname: Option<String>,
    pub(super) os: Option<String>,
    pub(super) arch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) agent_version: Option<String>,
    pub(super) created_at_ms: Option<u64>,
    pub(super) region: Option<String>,
    pub(super) os_name: Option<String>,
    pub(super) os_version: Option<String>,
    pub(super) cpu_model: Option<String>,
    pub(super) public_ip: Option<String>,
    pub(super) display_name: Option<String>,
    pub(super) tags: Vec<String>,
    pub(super) group_name: Option<String>,
    pub(super) display_index: i64,
    pub(super) hide_for_guest: bool,
    pub(super) note: Option<String>,
    pub(super) public_note: Option<String>,
    pub(super) enable_ddns: bool,
    pub(super) ddns_profiles: Vec<String>,
    pub(super) report_interval_seconds: Option<u64>,
}

impl AdminAgentView {
    pub(super) fn empty(agent_id: &str, source: &'static str, created_at_ms: Option<u64>) -> Self {
        Self {
            agent_id: agent_id.to_owned(),
            source,
            online: false,
            last_seen_ms: None,
            hostname: None,
            os: None,
            arch: None,
            agent_version: None,
            created_at_ms,
            region: None,
            os_name: None,
            os_version: None,
            cpu_model: None,
            public_ip: None,
            display_name: None,
            tags: Vec::new(),
            group_name: None,
            display_index: 0,
            hide_for_guest: false,
            note: None,
            public_note: None,
            enable_ddns: false,
            ddns_profiles: Vec::new(),
            report_interval_seconds: None,
        }
    }
}

#[derive(Serialize)]
pub(super) struct AgentCredentialBody<'a> {
    pub(super) ok: bool,
    pub(super) agent_id: &'a str,
    pub(super) token: &'a str,
}

#[derive(Serialize)]
pub(super) struct ProfileBody {
    pub(super) ok: bool,
    pub(super) profile: ProfileView,
}

#[derive(Serialize)]
pub(super) struct ProfileView {
    pub(super) username: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProfileUpdateBody {
    pub(super) original_password: String,
    pub(super) new_username: Option<String>,
    pub(super) new_password: Option<String>,
}

#[derive(Serialize)]
pub(super) struct GroupsBody {
    pub(super) ok: bool,
    pub(super) groups: Vec<GroupView>,
}

#[derive(Serialize)]
pub(super) struct GroupView {
    pub(super) name: String,
    pub(super) agents: Vec<String>,
    pub(super) count: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GroupUpsertBody {
    pub(super) name: String,
    pub(super) agents: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GroupDeleteBody {
    pub(super) name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MetadataUpdateBody {
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    pub(super) display_name: Option<Option<String>>,
    pub(super) tags: Option<Vec<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    pub(super) group_name: Option<Option<String>>,
    pub(super) display_index: Option<i64>,
    pub(super) hide_for_guest: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    pub(super) note: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    pub(super) public_note: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    pub(super) region: Option<Option<String>>,
    pub(super) enable_ddns: Option<bool>,
    pub(super) ddns_profiles: Option<Vec<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable_u64")]
    pub(super) report_interval_seconds: Option<Option<u64>>,
}

/// 区分可选 u64 字段省略与显式 null：省略得到 None，null 得到 Some(None)，数值得到 Some(Some(value))
/// Distinguish an omitted optional u64 field from an explicit null
pub(super) fn deserialize_nullable_u64<'de, D>(
    deserializer: D,
) -> Result<Option<Option<u64>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<u64>::deserialize(deserializer).map(Some)
}

/// 区分字段省略与显式 null：省略得到 None，null 得到 Some(None)，字符串得到 Some(Some(value))
/// Distinguish an omitted field from an explicit null: omission gives None, null gives Some(None) and a string gives Some(Some(value))
pub(super) fn deserialize_nullable_string<'de, D>(
    deserializer: D,
) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Some)
}

#[derive(Serialize)]
pub(super) struct MetadataBody<'a> {
    pub(super) ok: bool,
    pub(super) agent_id: &'a str,
    pub(super) metadata: MetadataView,
}

#[derive(Serialize)]
pub(super) struct MetadataView {
    pub(super) display_name: Option<String>,
    pub(super) tags: Vec<String>,
    pub(super) group_name: Option<String>,
    pub(super) display_index: i64,
    pub(super) hide_for_guest: bool,
    pub(super) note: Option<String>,
    pub(super) public_note: Option<String>,
    pub(super) region: Option<String>,
    pub(super) enable_ddns: bool,
    pub(super) ddns_profiles: Vec<String>,
    pub(super) report_interval_seconds: Option<u64>,
    pub(super) updated_ms: u64,
}

impl MetadataView {
    pub(super) fn from(metadata: &AgentMetadata) -> Self {
        Self {
            display_name: metadata.display_name.clone(),
            tags: metadata.tags.clone(),
            group_name: metadata.group_name.clone(),
            display_index: metadata.display_index,
            hide_for_guest: metadata.hide_for_guest,
            note: metadata.note.clone(),
            public_note: metadata.public_note.clone(),
            region: metadata.region.clone(),
            enable_ddns: metadata.enable_ddns,
            ddns_profiles: metadata.ddns_profiles.clone(),
            report_interval_seconds: metadata.report_interval_seconds,
            updated_ms: metadata.updated_ms,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ServiceUpsertBody {
    pub(super) id: Option<String>,
    pub(super) name: String,
    pub(super) kind: String,
    pub(super) target: String,
    pub(super) interval_seconds: Option<u32>,
    pub(super) timeout_ms: Option<u32>,
    pub(super) enabled: Option<bool>,
    pub(super) groups: Option<Vec<String>>,
    pub(super) agents: Option<Vec<String>>,
}

#[derive(Serialize)]
pub(super) struct ServiceView {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) kind: String,
    pub(super) target: String,
    pub(super) interval_seconds: u32,
    pub(super) timeout_ms: u32,
    pub(super) enabled: bool,
    pub(super) groups: Vec<String>,
    pub(super) agents: Vec<String>,
    pub(super) created_ms: u64,
    pub(super) updated_ms: u64,
}

impl ServiceView {
    pub(super) fn from(target: &ServiceTarget) -> Self {
        Self {
            id: target.id.clone(),
            name: target.name.clone(),
            kind: target.kind.clone(),
            target: target.target.clone(),
            interval_seconds: target.interval_seconds,
            timeout_ms: target.timeout_ms,
            enabled: target.enabled,
            groups: target.groups.clone(),
            agents: target.agents.clone(),
            created_ms: target.created_ms,
            updated_ms: target.updated_ms,
        }
    }
}

#[derive(Serialize)]
pub(super) struct AdminServicesBody {
    pub(super) ok: bool,
    pub(super) revision: u64,
    pub(super) services: Vec<ServiceView>,
}

#[derive(Serialize)]
pub(super) struct AdminServiceBody {
    pub(super) ok: bool,
    pub(super) revision: u64,
    pub(super) service: ServiceView,
}

#[derive(Serialize)]
pub(super) struct AdminRevisionBody {
    pub(super) ok: bool,
    pub(super) revision: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DdnsProfileUpsertBody {
    pub(super) id: Option<String>,
    pub(super) name: String,
    pub(super) provider: String,
    pub(super) enable_ipv4: Option<bool>,
    pub(super) enable_ipv6: Option<bool>,
    pub(super) max_retries: Option<u32>,
    pub(super) domains: Option<Vec<String>>,
    pub(super) access_id: Option<String>,
    pub(super) access_secret: Option<String>,
    pub(super) webhook_url: Option<String>,
    pub(super) webhook_method: Option<u8>,
    pub(super) webhook_request_type: Option<u8>,
    pub(super) webhook_request_body: Option<String>,
    pub(super) webhook_headers: Option<String>,
    pub(super) ipv4_source: Option<String>,
    pub(super) ipv4_interface: Option<String>,
    pub(super) ipv4_match: Option<String>,
    pub(super) ipv6_source: Option<String>,
    pub(super) ipv6_interface: Option<String>,
    pub(super) ipv6_match: Option<String>,
    pub(super) notify_success_group_id: Option<String>,
    pub(super) notify_failure_group_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DdnsBatchDeleteBody {
    pub(super) ids: Vec<String>,
}

#[derive(Serialize)]
pub(super) struct DdnsProfilesBody {
    pub(super) ok: bool,
    pub(super) profiles: Vec<DdnsProfileView>,
}

#[derive(Serialize)]
pub(super) struct DdnsProfileBody {
    pub(super) ok: bool,
    pub(super) profile: DdnsProfileView,
}

#[derive(Serialize)]
pub(super) struct DdnsProvidersBody {
    pub(super) ok: bool,
    pub(super) providers: &'static [&'static str],
}

#[derive(Serialize)]
pub(super) struct DdnsDeleteBody {
    pub(super) ok: bool,
    pub(super) deleted: u64,
}

/// DDNS 配置的管理视图，写入态凭据不回显
/// Admin view of a DDNS profile without echoing write-only credentials
#[derive(Serialize)]
pub(super) struct DdnsProfileView {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) provider: String,
    pub(super) enable_ipv4: bool,
    pub(super) enable_ipv6: bool,
    pub(super) max_retries: u32,
    pub(super) domains: Vec<String>,
    pub(super) access_id: String,
    pub(super) access_secret: String,
    pub(super) webhook_url: String,
    pub(super) webhook_method: u8,
    pub(super) webhook_request_type: u8,
    pub(super) webhook_request_body: String,
    pub(super) webhook_headers: String,
    pub(super) ipv4_source: String,
    pub(super) ipv4_interface: String,
    pub(super) ipv4_match: String,
    pub(super) ipv6_source: String,
    pub(super) ipv6_interface: String,
    pub(super) ipv6_match: String,
    pub(super) notify_success_group_id: String,
    pub(super) notify_failure_group_id: String,
    pub(super) created_ms: u64,
    pub(super) updated_ms: u64,
}

impl DdnsProfileView {
    pub(super) fn from(profile: &DdnsProfile) -> Self {
        Self {
            id: profile.id.clone(),
            name: profile.name.clone(),
            provider: profile.provider.clone(),
            enable_ipv4: profile.enable_ipv4,
            enable_ipv6: profile.enable_ipv6,
            max_retries: profile.max_retries,
            domains: profile.domains.clone(),
            access_id: profile.access_id.clone(),
            // 列表与更新响应都不回显写入态凭据，空值在更新时保留已存值
            // List and update responses omit write-only credentials; an empty value keeps the stored one on update
            access_secret: String::new(),
            webhook_url: String::new(),
            webhook_method: profile.webhook_method,
            webhook_request_type: profile.webhook_request_type,
            webhook_request_body: String::new(),
            webhook_headers: String::new(),
            ipv4_source: profile.ipv4_source.clone(),
            ipv4_interface: profile.ipv4_interface.clone(),
            ipv4_match: profile.ipv4_match.clone(),
            ipv6_source: profile.ipv6_source.clone(),
            ipv6_interface: profile.ipv6_interface.clone(),
            ipv6_match: profile.ipv6_match.clone(),
            notify_success_group_id: profile.notify_success_group_id.clone(),
            notify_failure_group_id: profile.notify_failure_group_id.clone(),
            created_ms: profile.created_ms,
            updated_ms: profile.updated_ms,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SettingsUpdateBody {
    pub(super) settings: serde_json::Map<String, serde_json::Value>,
}

#[derive(Serialize)]
pub(super) struct SettingsBody {
    pub(super) ok: bool,
    pub(super) settings: serde_json::Map<String, serde_json::Value>,
}

#[derive(Serialize)]
pub(super) struct PublicConfigBody {
    pub(super) ok: bool,
    pub(super) config: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, Serialize)]
pub(super) struct LatestServiceView {
    pub(super) agent_id: String,
    pub(super) ok: bool,
    pub(super) latency_ms: Option<u64>,
    pub(super) checked_ms: u64,
}

#[derive(Clone, Serialize)]
pub(super) struct ServiceDayView {
    pub(super) day: String,
    pub(super) up: u64,
    pub(super) down: u64,
    pub(super) avg_latency_ms: u64,
}

#[derive(Clone, Serialize)]
pub(super) struct ServiceStatusView {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) kind: String,
    pub(super) enabled: bool,
    pub(super) latest: Vec<LatestServiceView>,
    pub(super) daily: Vec<ServiceDayView>,
    pub(super) uptime_percent_30d: f64,
}

pub(super) struct PublicServicesCache {
    pub(super) expires_ms: u64,
    pub(super) revision: u64,
    pub(super) services: Vec<ServiceStatusView>,
}

pub(super) struct PublicAgentsCache {
    pub(super) expires_ms: u64,
    pub(super) body: Vec<u8>,
}

#[derive(Serialize)]
pub(super) struct PublicServicesBody {
    pub(super) ok: bool,
    pub(super) server_time_ms: u64,
    pub(super) revision: u64,
    pub(super) services: Vec<ServiceStatusView>,
}

#[derive(Serialize)]
pub(super) struct AgentServiceSeriesBody {
    pub(super) ok: bool,
    pub(super) server_time_ms: u64,
    pub(super) agent_id: String,
    pub(super) bucket_ms: u64,
    pub(super) range_ms: u64,
    pub(super) services: Vec<ServiceSeriesView>,
}

#[derive(Serialize)]
pub(super) struct ServiceSeriesView {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) kind: String,
    pub(super) points: Vec<ServiceSeriesPointView>,
}

#[derive(Serialize)]
pub(super) struct ServiceSeriesPointView {
    pub(super) created_at: u64,
    pub(super) avg_delay: Option<f64>,
    pub(super) failure_rate: Option<f64>,
}

#[derive(Default)]
pub(super) struct ServiceAggregate {
    pub(super) latest: BTreeMap<String, LatestServiceView>,
    pub(super) days: BTreeMap<String, ServiceDayAggregate>,
    pub(super) up: u64,
    pub(super) down: u64,
}

#[derive(Default)]
pub(super) struct ServiceDayAggregate {
    pub(super) up: u64,
    pub(super) down: u64,
    pub(super) latency_sum: u64,
    pub(super) latency_count: u64,
}

pub(super) fn is_safe_admin_text(value: &str, max_len: usize, allow_empty: bool) -> bool {
    (allow_empty || !value.is_empty())
        && value.len() <= max_len
        && !value.chars().any(char::is_control)
}

/// 新密码要求 8 到 128 字节的可打印 ASCII，避免控制字符进入登录请求
/// A new password must be 8 to 128 bytes of printable ASCII, keeping control characters out of login requests
pub(super) fn is_valid_new_password(value: &str) -> bool {
    (8..=128).contains(&value.len()) && value.bytes().all(|byte| (0x20..=0x7E).contains(&byte))
}

pub(super) fn metadata_to_input(entry: &AgentMetadata) -> AgentMetadataInput {
    AgentMetadataInput {
        display_name: entry.display_name.clone(),
        tags: entry.tags.clone(),
        group_name: entry.group_name.clone(),
        display_index: entry.display_index,
        hide_for_guest: entry.hide_for_guest,
        note: entry.note.clone(),
        public_note: entry.public_note.clone(),
        region: entry.region.clone(),
        enable_ddns: entry.enable_ddns,
        ddns_profiles: entry.ddns_profiles.clone(),
        report_interval_seconds: entry.report_interval_seconds,
    }
}

/// 解析管理员凭据：数据库同时保存用户名与口令哈希时覆盖配置文件，否则回落到配置
/// Resolve admin credentials: a database row holding both a username and a password hash overrides the configuration, otherwise the configuration applies
pub(super) fn resolve_admin_credentials(
    store: &dyn Store,
    config_username: Option<&str>,
    config_password_hash: Option<&str>,
) -> (Option<String>, Option<String>) {
    let fallback = (
        config_username.map(str::to_owned),
        config_password_hash.map(str::to_owned),
    );
    let Ok(settings) = store.all_settings() else {
        return fallback;
    };
    match (
        settings.get(ADMIN_USERNAME_SETTING_KEY),
        settings.get(ADMIN_PASSWORD_HASH_SETTING_KEY),
    ) {
        (Some(username), Some(hash))
            if is_valid_admin_username(username) && is_valid_admin_password_hash(hash) =>
        {
            (Some(username.clone()), Some(hash.clone()))
        }
        _ => fallback,
    }
}

pub(super) fn is_valid_region(value: &str) -> bool {
    (2..=lanx_proto::MAX_REGION_LEN).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
}

pub(super) fn is_safe_service_target(kind: &str, target: &str) -> bool {
    if !is_safe_admin_text(target, lanx_proto::MAX_SERVICE_TARGET_LEN, false) {
        return false;
    }
    match kind {
        "http" => is_safe_http_url(target, "http://"),
        "https" => is_safe_http_url(target, "https://"),
        "tcp" => is_safe_tcp_target(target),
        "icmp" => is_safe_icmp_target(target),
        _ => false,
    }
}

/// 校验 http 或 https URL：无 userinfo、无 fragment、无空白，且主机非空
/// Validate an http or https URL: no userinfo, no fragment, no whitespace and a non-empty host
pub(super) fn is_safe_http_url(value: &str, scheme: &str) -> bool {
    let Some(rest) = value.strip_prefix(scheme) else {
        return false;
    };
    if rest.is_empty() || rest.chars().any(char::is_whitespace) || rest.contains('#') {
        return false;
    }
    let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let host = if let Some(stripped) = authority.strip_prefix('[') {
        let Some((host, tail)) = stripped.split_once(']') else {
            return false;
        };
        if !tail.is_empty() {
            let Some(port) = tail.strip_prefix(':') else {
                return false;
            };
            if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
                return false;
            }
        }
        host
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => {
                if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
                    return false;
                }
                host
            }
            None => authority,
        }
    };
    !host.is_empty()
        && host.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_' | ':')
        })
}

pub(super) fn is_safe_tcp_target(target: &str) -> bool {
    if target.chars().any(char::is_whitespace) || target.contains('@') {
        return false;
    }
    match target.rsplit_once(':') {
        Some((host, port)) => !host.is_empty() && port.parse::<u16>().is_ok_and(|port| port > 0),
        None => false,
    }
}

pub(super) fn is_safe_icmp_target(target: &str) -> bool {
    !target.is_empty()
        && !target.contains("://")
        && !target.contains('@')
        && !target
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
        && target.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_' | ':')
        })
}

pub(super) fn generate_service_id(targets: &[ServiceTarget]) -> Option<String> {
    for _ in 0..ADMIN_AGENT_ID_ATTEMPTS {
        let id = format!("svc-{}", random_hex(6)?);
        if !targets.iter().any(|target| target.id == id) {
            return Some(id);
        }
    }
    None
}

pub(super) fn generate_ddns_profile_id(profiles: &[DdnsProfile]) -> Option<String> {
    for _ in 0..ADMIN_AGENT_ID_ATTEMPTS {
        let id = format!("ddns-{}", random_hex(6)?);
        if !profiles.iter().any(|profile| profile.id == id) {
            return Some(id);
        }
    }
    None
}
