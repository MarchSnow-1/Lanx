//! SQLite 表结构与 SQL 语句
//! SQLite schema and SQL statements

/// 当前 schema 版本，存放于 `PRAGMA user_version`
/// Current schema version, stored in `PRAGMA user_version`
///
/// Schema 版本与发布版本对应关系（按首个包含该变更的 tag 标注）：
/// Schema version to release mapping (by first tag containing the change):
/// - v1 (v1.0.0): 初始表结构（INITIAL_SCHEMA）
/// - v2 (v1.1.0): `ddns_profiles` 增加 IP 来源网卡与通知列
/// - v3 (v1.2.0): `ddns_profiles` 拆分为成功/失败独立通知组
/// - v4 (v1.2.0): `agent_metadata` 增加 `public_note`
/// - v5 (v1.2.0): `ddns_profiles` 增加 `ipv4_match` / `ipv6_match`
/// - v6 (v1.2.6-beta1): 新增 `server_downtime_periods` 停机无数据表
/// - v7 (v1.2.6-beta6): `agent_metadata` 增加可选 `report_interval_seconds`
/// - v8 (v1.2.11-beta14): 新增 `admin_sessions` 与 `worker_leases` 表以支持单机重启保留登录态与多副本选主
pub(super) const SCHEMA_VERSION: i32 = 8;

/// 初始 schema，使用 IF NOT EXISTS 以便在表已存在时也能安全执行
/// Initial schema, using IF NOT EXISTS so it also runs safely when the tables already exist
pub(super) const INITIAL_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS agents (
    agent_id TEXT PRIMARY KEY NOT NULL,
    hostname TEXT NOT NULL,
    os TEXT NOT NULL,
    arch TEXT NOT NULL,
    agent_version TEXT NOT NULL,
    first_seen_ms INTEGER NOT NULL,
    last_seen_ms INTEGER NOT NULL,
    latest_report_ts_ms INTEGER NOT NULL,
    latest_report_json TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS reports (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    agent_id TEXT NOT NULL REFERENCES agents(agent_id) ON DELETE CASCADE,
    timestamp_ms INTEGER NOT NULL,
    received_ms INTEGER NOT NULL,
    report_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_reports_agent_id_id ON reports(agent_id, id DESC);
CREATE TABLE IF NOT EXISTS traffic_daily (
    agent_id TEXT NOT NULL REFERENCES agents(agent_id) ON DELETE CASCADE,
    day TEXT NOT NULL,
    interface TEXT NOT NULL,
    rx_bytes INTEGER NOT NULL,
    tx_bytes INTEGER NOT NULL,
    PRIMARY KEY (agent_id, day, interface)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS idx_traffic_daily_day ON traffic_daily(day);
CREATE TABLE IF NOT EXISTS traffic_state (
    agent_id TEXT NOT NULL REFERENCES agents(agent_id) ON DELETE CASCADE,
    interface TEXT NOT NULL,
    rx_bytes INTEGER NOT NULL,
    tx_bytes INTEGER NOT NULL,
    last_report_ts_ms INTEGER NOT NULL,
    last_uptime_seconds INTEGER NOT NULL,
    PRIMARY KEY (agent_id, interface)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS agent_credentials (
    agent_id TEXT PRIMARY KEY NOT NULL,
    token_digest BLOB NOT NULL,
    created_at_ms INTEGER NOT NULL,
    token TEXT
);
CREATE TABLE IF NOT EXISTS online_sessions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    agent_id TEXT NOT NULL,
    started_ms INTEGER NOT NULL,
    ended_ms INTEGER,
    last_active_ms INTEGER NOT NULL,
    ongoing INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_online_sessions_agent_id_started_ms ON online_sessions(agent_id, started_ms);
CREATE INDEX IF NOT EXISTS idx_online_sessions_ongoing_last_active_ms ON online_sessions(ongoing, last_active_ms);
CREATE TABLE IF NOT EXISTS service_targets (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    kind TEXT NOT NULL,
    target TEXT NOT NULL,
    interval_seconds INTEGER NOT NULL,
    timeout_ms INTEGER NOT NULL,
    enabled INTEGER NOT NULL,
    created_ms INTEGER NOT NULL,
    updated_ms INTEGER NOT NULL,
    groups_json TEXT NOT NULL DEFAULT '[]',
    agents_json TEXT NOT NULL DEFAULT '[]'
);
CREATE TABLE IF NOT EXISTS service_results (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    service_id TEXT NOT NULL,
    agent_id TEXT NOT NULL,
    ok INTEGER NOT NULL,
    latency_ms INTEGER,
    checked_ms INTEGER NOT NULL,
    received_ms INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_service_results_service_id_agent_id_checked_ms ON service_results(service_id, agent_id, checked_ms);
CREATE INDEX IF NOT EXISTS idx_service_results_agent_id_checked_ms ON service_results(agent_id, checked_ms);
CREATE TABLE IF NOT EXISTS agent_metadata (
    agent_id TEXT PRIMARY KEY NOT NULL,
    display_name TEXT,
    tags_json TEXT NOT NULL DEFAULT '[]',
    group_name TEXT,
    display_index INTEGER NOT NULL DEFAULT 0,
    hide_for_guest INTEGER NOT NULL DEFAULT 0,
    note TEXT,
    public_note TEXT,
    updated_ms INTEGER NOT NULL,
    region TEXT,
    enable_ddns INTEGER NOT NULL DEFAULT 0,
    ddns_profiles_json TEXT NOT NULL DEFAULT '[]',
    report_interval_seconds INTEGER
);
CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL,
    updated_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS agent_groups (
    name TEXT PRIMARY KEY NOT NULL,
    created_ms INTEGER NOT NULL,
    updated_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS notification_channels (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    kind TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1,
    config_json TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS notification_groups (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    channel_ids_json TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS alert_rules (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1,
    rule_type TEXT NOT NULL,
    params_json TEXT NOT NULL,
    scope_groups_json TEXT NOT NULL,
    scope_agents_json TEXT NOT NULL,
    scope_services_json TEXT NOT NULL,
    notification_group_id TEXT NOT NULL,
    cooldown_seconds INTEGER NOT NULL DEFAULT 300,
    notify_recovery INTEGER NOT NULL DEFAULT 1,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS alert_states (
    rule_id TEXT NOT NULL,
    target_key TEXT NOT NULL,
    firing INTEGER NOT NULL DEFAULT 0,
    last_triggered_at_ms INTEGER,
    last_recovered_at_ms INTEGER,
    last_value_json TEXT,
    PRIMARY KEY (rule_id, target_key)
);
CREATE TABLE IF NOT EXISTS ddns_profiles (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    provider TEXT NOT NULL,
    enable_ipv4 INTEGER NOT NULL DEFAULT 0,
    enable_ipv6 INTEGER NOT NULL DEFAULT 0,
    max_retries INTEGER NOT NULL DEFAULT 3,
    domains_json TEXT NOT NULL DEFAULT '[]',
    access_id TEXT NOT NULL DEFAULT '',
    access_secret TEXT NOT NULL DEFAULT '',
    webhook_url TEXT NOT NULL DEFAULT '',
    webhook_method INTEGER NOT NULL DEFAULT 1,
    webhook_request_type INTEGER NOT NULL DEFAULT 1,
    webhook_request_body TEXT NOT NULL DEFAULT '',
    webhook_headers TEXT NOT NULL DEFAULT '',
    ipv4_source TEXT NOT NULL DEFAULT 'egress',
    ipv4_interface TEXT NOT NULL DEFAULT '',
    ipv4_match TEXT NOT NULL DEFAULT '',
    ipv6_source TEXT NOT NULL DEFAULT 'egress',
    ipv6_interface TEXT NOT NULL DEFAULT '',
    ipv6_match TEXT NOT NULL DEFAULT '',
    notify_success_group_id TEXT NOT NULL DEFAULT '',
    notify_failure_group_id TEXT NOT NULL DEFAULT '',
    created_ms INTEGER NOT NULL,
    updated_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS server_downtime_periods (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    start_ms INTEGER NOT NULL,
    end_ms INTEGER
);
CREATE TABLE IF NOT EXISTS admin_sessions (
    digest BLOB PRIMARY KEY NOT NULL,
    expires_at_ms INTEGER NOT NULL,
    created_at_ms INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_admin_sessions_expires ON admin_sessions(expires_at_ms);
CREATE TABLE IF NOT EXISTS worker_leases (
    name TEXT PRIMARY KEY NOT NULL,
    owner_id TEXT NOT NULL,
    lease_until_ms INTEGER NOT NULL
);
"#;

/// v1 -> v2 (v1.1.0)：为 ddns_profiles 补充 IP 来源网卡与通知配置列
/// Upgrade v1 to v2 (v1.1.0): add IP source interface and notification columns to ddns_profiles
pub(super) const MIGRATION_V2: &str = r#"
ALTER TABLE ddns_profiles ADD COLUMN ipv4_source TEXT NOT NULL DEFAULT 'egress';
ALTER TABLE ddns_profiles ADD COLUMN ipv4_interface TEXT NOT NULL DEFAULT '';
ALTER TABLE ddns_profiles ADD COLUMN ipv6_source TEXT NOT NULL DEFAULT 'egress';
ALTER TABLE ddns_profiles ADD COLUMN ipv6_interface TEXT NOT NULL DEFAULT '';
ALTER TABLE ddns_profiles ADD COLUMN notification_group_id TEXT NOT NULL DEFAULT '';
ALTER TABLE ddns_profiles ADD COLUMN notify_on_success INTEGER NOT NULL DEFAULT 0;
ALTER TABLE ddns_profiles ADD COLUMN notify_on_failure INTEGER NOT NULL DEFAULT 1;
"#;

/// v2 -> v3 (v1.2.0)：把统一通知组与成功/失败开关迁移为独立的成功与失败通知组
/// Upgrade v2 to v3 (v1.2.0): migrate the shared notification group and success/failure switches into separate success and failure groups
pub(super) const MIGRATION_V3: &str = r#"
ALTER TABLE ddns_profiles ADD COLUMN notify_success_group_id TEXT NOT NULL DEFAULT '';
ALTER TABLE ddns_profiles ADD COLUMN notify_failure_group_id TEXT NOT NULL DEFAULT '';
UPDATE ddns_profiles SET notify_success_group_id = notification_group_id WHERE notify_on_success != 0;
UPDATE ddns_profiles SET notify_failure_group_id = notification_group_id WHERE notify_on_failure != 0;
ALTER TABLE ddns_profiles DROP COLUMN notify_on_success;
ALTER TABLE ddns_profiles DROP COLUMN notify_on_failure;
ALTER TABLE ddns_profiles DROP COLUMN notification_group_id;
"#;

/// v3 -> v4 (v1.2.0)：为 agent 元数据补充公开备注
/// Upgrade v3 to v4 (v1.2.0): add a public note to agent metadata
pub(super) const MIGRATION_V4: &str = r#"
ALTER TABLE agent_metadata ADD COLUMN public_note TEXT;
"#;

/// v4 -> v5 (v1.2.0)：为 DDNS 配置补充 IPv4 与 IPv6 地址匹配规则
/// Upgrade v4 to v5 (v1.2.0): add IPv4 and IPv6 address match rules to DDNS profiles
pub(super) const MIGRATION_V5: &str = r#"
ALTER TABLE ddns_profiles ADD COLUMN ipv4_match TEXT NOT NULL DEFAULT '';
ALTER TABLE ddns_profiles ADD COLUMN ipv6_match TEXT NOT NULL DEFAULT '';
"#;

/// v5 -> v6 (v1.2.6-beta1)：记录服务端优雅关闭/重启停机时段，避免计入在线 SLA 离线分母
/// Upgrade v5 to v6 (v1.2.6-beta1): record server graceful shutdown/restart downtime periods so they are excluded from SLA offline time
pub(super) const MIGRATION_V6: &str = r#"
CREATE TABLE IF NOT EXISTS server_downtime_periods (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    start_ms INTEGER NOT NULL,
    end_ms INTEGER
);
"#;

/// v6 -> v7 (v1.2.6-beta6)：为 agent 元数据补充可选上报间隔覆写（秒），留空不下发
/// Upgrade v6 to v7 (v1.2.6-beta6): add optional per-agent report interval override (seconds); omitted when null
pub(super) const MIGRATION_V7: &str = r#"
ALTER TABLE agent_metadata ADD COLUMN report_interval_seconds INTEGER;
"#;

/// v7 -> v8：新增管理员会话表与后台任务租约表
/// Upgrade v7 to v8: add admin session and background worker lease tables
pub(super) const MIGRATION_V8: &str = r#"
CREATE TABLE IF NOT EXISTS admin_sessions (
    digest BLOB PRIMARY KEY NOT NULL,
    expires_at_ms INTEGER NOT NULL,
    created_at_ms INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_admin_sessions_expires ON admin_sessions(expires_at_ms);
CREATE TABLE IF NOT EXISTS worker_leases (
    name TEXT PRIMARY KEY NOT NULL,
    owner_id TEXT NOT NULL,
    lease_until_ms INTEGER NOT NULL
);
"#;

/// 记录服务端开始优雅关闭或重启的时间点
/// Record when the server starts a graceful shutdown or restart
pub(super) const INSERT_SERVER_DOWNTIME: &str = r#"
INSERT INTO server_downtime_periods (start_ms, end_ms)
VALUES (?1, NULL)
"#;

/// 关闭所有尚未记录结束时间的停机时段
/// Close any open server downtime periods on startup
pub(super) const CLOSE_SERVER_DOWNTIME: &str = r#"
UPDATE server_downtime_periods
SET end_ms = CASE WHEN ?1 >= start_ms THEN ?1 ELSE start_ms END
WHERE end_ms IS NULL
"#;

/// 查询与时间窗口相交的服务端停机时段
/// Select server downtime periods overlapping the requested time window
pub(super) const SELECT_SERVER_DOWNTIME_PERIODS: &str = r#"
SELECT start_ms, end_ms
FROM server_downtime_periods
WHERE start_ms <= ?2 AND (end_ms IS NULL OR end_ms >= ?1)
ORDER BY start_ms ASC
"#;

/// 写入或更新 agent 汇总，元数据与 latest 快照只在时间戳不早于已存值时替换
/// Insert or update an agent summary; metadata and the latest snapshot are replaced only when the timestamp is not older
pub(super) const UPSERT_AGENT: &str = r#"
INSERT INTO agents (
    agent_id, hostname, os, arch, agent_version,
    first_seen_ms, last_seen_ms, latest_report_ts_ms, latest_report_json
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7, ?8)
ON CONFLICT(agent_id) DO UPDATE SET
    hostname = CASE
        WHEN excluded.latest_report_ts_ms >= agents.latest_report_ts_ms
            THEN excluded.hostname
        ELSE agents.hostname
    END,
    os = CASE
        WHEN excluded.latest_report_ts_ms >= agents.latest_report_ts_ms
            THEN excluded.os
        ELSE agents.os
    END,
    arch = CASE
        WHEN excluded.latest_report_ts_ms >= agents.latest_report_ts_ms
            THEN excluded.arch
        ELSE agents.arch
    END,
    agent_version = CASE
        WHEN excluded.latest_report_ts_ms >= agents.latest_report_ts_ms
            THEN excluded.agent_version
        ELSE agents.agent_version
    END,
    last_seen_ms = MAX(agents.last_seen_ms, excluded.last_seen_ms),
    latest_report_ts_ms = MAX(agents.latest_report_ts_ms, excluded.latest_report_ts_ms),
    latest_report_json = CASE
        WHEN excluded.latest_report_ts_ms >= agents.latest_report_ts_ms
            THEN excluded.latest_report_json
        ELSE agents.latest_report_json
    END
"#;

/// 追加一条上报历史
/// Append one report to the history
pub(super) const INSERT_REPORT: &str = "INSERT INTO reports (agent_id, timestamp_ms, received_ms, report_json) VALUES (?1, ?2, ?3, ?4)";

/// 按最近入库时间倒序列出 agent
/// List agents ordered by the most recent receipt time
pub(super) const LIST_AGENTS: &str = r#"
SELECT agent_id, hostname, os, arch, agent_version,
       first_seen_ms, last_seen_ms, latest_report_json
FROM agents
ORDER BY last_seen_ms DESC, agent_id ASC
"#;

/// 按主键读取单个 agent 汇总
/// Read one agent summary by primary key
pub(super) const SELECT_AGENT: &str = r#"
SELECT agent_id, hostname, os, arch, agent_version,
       first_seen_ms, last_seen_ms, latest_report_json
FROM agents WHERE agent_id = ?1
"#;

/// 读取单个 agent 的最新上报 JSON
/// Read the latest report JSON of one agent
pub(super) const LATEST_REPORT: &str = "SELECT latest_report_json FROM agents WHERE agent_id = ?1";

/// 按插入顺序倒序读取上报历史
/// Read report history in reverse insertion order
pub(super) const REPORT_HISTORY: &str =
    "SELECT report_json FROM reports WHERE agent_id = ?1 ORDER BY id DESC LIMIT ?2";

/// 保留某个 agent 最近的若干条上报并删除其余，`keep = 0` 时子查询为空并删除全部
/// Keep the newest reports of one agent and delete the rest; with `keep = 0` the subquery is empty and all rows are deleted
pub(super) const PRUNE_REPORTS: &str = r#"
DELETE FROM reports
WHERE agent_id = ?1
  AND id NOT IN (
      SELECT id FROM reports WHERE agent_id = ?1 ORDER BY id DESC LIMIT ?2
  )
"#;

/// 删除某个 agent 的全部上报历史
/// Delete all report history of one agent
pub(super) const DELETE_AGENT_REPORTS: &str = "DELETE FROM reports WHERE agent_id = ?1";

/// 删除全部上报历史
/// Delete all report history
pub(super) const DELETE_ALL_REPORTS: &str = "DELETE FROM reports";

/// 删除接收时间早于给定毫秒时间戳的上报历史
/// Delete report history received before the given millisecond timestamp
pub(super) const PRUNE_REPORTS_BEFORE: &str = "DELETE FROM reports WHERE received_ms < ?1";

/// 删除某个服务目标的全部探测结果历史
/// Delete all probe result history for one service target
pub(super) const DELETE_SERVICE_RESULTS_BY_TARGET: &str =
    "DELETE FROM service_results WHERE service_id = ?1";

/// 删除全部服务探测结果历史
/// Delete all service probe result history
pub(super) const DELETE_ALL_SERVICE_RESULTS: &str = "DELETE FROM service_results";

/// 按 id 倒序读取每行 report_json 的字节数，用于按字节预算裁剪
/// Read the report_json byte size of each row in reverse id order, used to prune by a byte budget
pub(super) const REPORT_BYTES_NEWEST_FIRST: &str = "SELECT id, length(CAST(report_json AS BLOB)) FROM reports WHERE agent_id = ?1 ORDER BY id DESC";

/// 删除 id 不大于给定边界的上报
/// Delete reports whose id is not greater than the given cutoff
pub(super) const PRUNE_REPORTS_BEFORE_ID: &str =
    "DELETE FROM reports WHERE agent_id = ?1 AND id <= ?2";

/// 读取一个接口上次的累计计数与报告基线
/// Read the previous cumulative counters and report baseline of one interface
pub(super) const SELECT_TRAFFIC_STATE: &str = "SELECT rx_bytes, tx_bytes, last_report_ts_ms, last_uptime_seconds FROM traffic_state WHERE agent_id = ?1 AND interface = ?2";

/// 写入或更新一个接口的累计计数与报告基线
/// Insert or update the cumulative counters and report baseline of one interface
pub(super) const UPSERT_TRAFFIC_STATE: &str = r#"
INSERT INTO traffic_state (
    agent_id, interface, rx_bytes, tx_bytes, last_report_ts_ms, last_uptime_seconds
) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
ON CONFLICT(agent_id, interface) DO UPDATE SET
    rx_bytes = excluded.rx_bytes,
    tx_bytes = excluded.tx_bytes,
    last_report_ts_ms = excluded.last_report_ts_ms,
    last_uptime_seconds = excluded.last_uptime_seconds
"#;

/// 列出一个 agent 已记录基线的接口名
/// List the interface names with a recorded baseline for one agent
pub(super) const LIST_TRAFFIC_STATE_INTERFACES: &str =
    "SELECT interface FROM traffic_state WHERE agent_id = ?1";

/// 删除一个接口的基线
/// Delete the baseline of one interface
pub(super) const DELETE_TRAFFIC_STATE: &str =
    "DELETE FROM traffic_state WHERE agent_id = ?1 AND interface = ?2";

/// 读取某天某个接口已累计的流量
/// Read the traffic already accumulated for one interface on one day
pub(super) const SELECT_TRAFFIC_DAY: &str = "SELECT rx_bytes, tx_bytes FROM traffic_daily WHERE agent_id = ?1 AND day = ?2 AND interface = ?3";

/// 写入某天某个接口的流量合计，已存在时替换为新的合计值
/// Write the traffic total for one interface on one day, replacing the stored total when it exists
pub(super) const UPSERT_TRAFFIC_DAY: &str = r#"
INSERT INTO traffic_daily (agent_id, day, interface, rx_bytes, tx_bytes)
VALUES (?1, ?2, ?3, ?4, ?5)
ON CONFLICT(agent_id, day, interface) DO UPDATE SET
    rx_bytes = excluded.rx_bytes,
    tx_bytes = excluded.tx_bytes
"#;

/// 按日期区间与可选接口读取按日流量，day 与 interface 升序便于调用方合并同一天
/// Read daily traffic by date range and optional interface, ordered by day and interface so callers can merge one day
pub(super) const SELECT_TRAFFIC_DAILY: &str = r#"
SELECT day, rx_bytes, tx_bytes FROM traffic_daily
WHERE agent_id = ?1 AND day BETWEEN ?2 AND ?3 AND (?4 IS NULL OR interface = ?4)
ORDER BY day ASC, interface ASC
"#;

/// 删除早于给定日期的按日流量
/// Delete daily traffic older than the given day
pub(super) const PRUNE_TRAFFIC_DAILY: &str = "DELETE FROM traffic_daily WHERE day < ?1";

/// 读取某个 agent 的 token 摘要
/// Read the token digest of one agent
pub(super) const SELECT_AGENT_CREDENTIAL_DIGEST: &str =
    "SELECT token_digest FROM agent_credentials WHERE agent_id = ?1";

/// 写入或更新某个 agent 的 token 摘要，已存在时保留最早的创建时间并把 token 清空
/// Insert or update the token digest of one agent, keeping the earliest creation time and clearing the token when it exists
pub(super) const UPSERT_AGENT_CREDENTIAL: &str = r#"
INSERT INTO agent_credentials (agent_id, token_digest, created_at_ms, token)
VALUES (?1, ?2, ?3, NULL)
ON CONFLICT(agent_id) DO UPDATE SET token_digest = excluded.token_digest, token = NULL
"#;

/// 写入或更新某个 agent 的 token 摘要与明文 token，已存在时保留最早的创建时间
/// Insert or update the token digest and plaintext token of one agent, keeping the earliest creation time when it exists
pub(super) const UPSERT_AGENT_CREDENTIAL_WITH_TOKEN: &str = r#"
INSERT INTO agent_credentials (agent_id, token_digest, created_at_ms, token)
VALUES (?1, ?2, ?3, ?4)
ON CONFLICT(agent_id) DO UPDATE SET token_digest = excluded.token_digest, token = excluded.token
"#;

/// 读取某个 agent 已保存的明文 token
/// Read the stored plaintext token of one agent
pub(super) const SELECT_AGENT_CREDENTIAL_TOKEN: &str =
    "SELECT token FROM agent_credentials WHERE agent_id = ?1";

/// 列出全部凭证元数据，不读取摘要
/// List all credential metadata without reading the digests
pub(super) const LIST_AGENT_CREDENTIALS: &str =
    "SELECT agent_id, created_at_ms FROM agent_credentials ORDER BY agent_id ASC";

/// 删除某个 agent 的凭证
/// Delete the credential of one agent
pub(super) const DELETE_AGENT_CREDENTIAL: &str =
    "DELETE FROM agent_credentials WHERE agent_id = ?1";

/// 删除某个 agent 汇总行，其上报与流量行由外键级联删除
/// Delete the summary row of one agent; its reports and traffic rows are removed by foreign key cascades
pub(super) const DELETE_AGENT_ROW: &str = "DELETE FROM agents WHERE agent_id = ?1";

/// 读取某个 agent 最近一条进行中的在线会话
/// Read the newest ongoing online session of one agent
pub(super) const SELECT_ONGOING_ONLINE_SESSION: &str = "SELECT id, last_active_ms FROM online_sessions WHERE agent_id = ?1 AND ongoing = 1 ORDER BY last_active_ms DESC, id DESC LIMIT 1";

/// 刷新进行中会话的最后活跃时间，不回退
/// Refresh the last active time of an ongoing session without moving it backwards
pub(super) const TOUCH_ONLINE_SESSION: &str =
    "UPDATE online_sessions SET last_active_ms = MAX(last_active_ms, ?1) WHERE id = ?2";

/// 关闭某个 agent 全部进行中的会话，结束时间取最后活跃时间
/// Close every ongoing session of one agent, using the last active time as the end
pub(super) const CLOSE_ONGOING_ONLINE_SESSIONS: &str = "UPDATE online_sessions SET ended_ms = last_active_ms, ongoing = 0 WHERE agent_id = ?1 AND ongoing = 1";

/// 开启一条在线会话
/// Start one online session
pub(super) const INSERT_ONLINE_SESSION: &str = "INSERT INTO online_sessions (agent_id, started_ms, ended_ms, last_active_ms, ongoing) VALUES (?1, ?2, NULL, ?2, 1)";

/// 读取与查询窗口相交的在线会话
/// Read online sessions that intersect the query window
pub(super) const SELECT_ONLINE_SESSIONS_FOR_HISTORY: &str = r#"
SELECT started_ms, ended_ms, last_active_ms, ongoing
FROM online_sessions
WHERE agent_id = ?1 AND started_ms <= ?2 AND (ended_ms IS NULL OR ended_ms >= ?3)
ORDER BY started_ms ASC, id ASC
"#;

/// 清理过期的在线会话：已结束的按结束时间，进行中的按最后活跃时间
/// Prune expired online sessions: ended ones by their end and ongoing ones by their last active time
pub(super) const PRUNE_ONLINE_SESSIONS: &str = r#"
DELETE FROM online_sessions
WHERE (ongoing = 0 AND ended_ms IS NOT NULL AND ended_ms < ?1)
   OR (ongoing = 1 AND last_active_ms < ?1)
"#;

/// 删除某个 agent 的全部在线会话
/// Delete all online sessions of one agent
pub(super) const DELETE_AGENT_ONLINE_SESSIONS: &str =
    "DELETE FROM online_sessions WHERE agent_id = ?1";

/// 按 id 升序列出全部服务探测目标
/// List all service probe targets in ascending id order
pub(super) const LIST_SERVICE_TARGETS: &str = r#"
SELECT id, name, kind, target, interval_seconds, timeout_ms, enabled,
       groups_json, agents_json, created_ms, updated_ms
FROM service_targets ORDER BY id ASC
"#;

/// 写入或更新一个服务探测目标，已存在时保留创建时间
/// Insert or update one service probe target, keeping the creation time when it exists
pub(super) const UPSERT_SERVICE_TARGET: &str = r#"
INSERT INTO service_targets (
    id, name, kind, target, interval_seconds, timeout_ms, enabled,
    groups_json, agents_json, created_ms, updated_ms
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
ON CONFLICT(id) DO UPDATE SET
    name = excluded.name,
    kind = excluded.kind,
    target = excluded.target,
    interval_seconds = excluded.interval_seconds,
    timeout_ms = excluded.timeout_ms,
    enabled = excluded.enabled,
    groups_json = excluded.groups_json,
    agents_json = excluded.agents_json,
    updated_ms = excluded.updated_ms
"#;

/// 删除一个服务探测目标
/// Delete one service probe target
pub(super) const DELETE_SERVICE_TARGET: &str = "DELETE FROM service_targets WHERE id = ?1";

/// 追加一条服务探测结果
/// Append one service probe result
pub(super) const INSERT_SERVICE_RESULT: &str = r#"
INSERT INTO service_results (service_id, agent_id, ok, latency_ms, checked_ms, received_ms)
VALUES (?1, ?2, ?3, ?4, ?5, ?6)
"#;

/// 读取不早于给定探测时间的结果，最新在前
/// Read results not older than the given probe time, newest first
pub(super) const SELECT_SERVICE_RESULTS_SINCE: &str = r#"
SELECT service_id, agent_id, ok, latency_ms, checked_ms
FROM service_results
WHERE checked_ms >= ?1
ORDER BY checked_ms DESC, id DESC
LIMIT ?2
"#;

/// 按 agent 与时间桶聚合不早于给定探测时间的服务结果
/// Aggregate service results not older than a given time per agent and time bucket
pub(super) const SELECT_SERVICE_RESULT_BUCKETS_FOR_AGENT: &str = r#"
SELECT service_id,
       agent_id,
       (checked_ms / ?3) * ?3 AS bucket_ms,
       SUM(CASE WHEN ok != 0 THEN 1 ELSE 0 END),
       SUM(CASE WHEN ok = 0 THEN 1 ELSE 0 END),
       SUM(CASE WHEN latency_ms IS NOT NULL THEN latency_ms ELSE 0 END),
       SUM(CASE WHEN latency_ms IS NOT NULL THEN 1 ELSE 0 END)
FROM service_results
WHERE agent_id = ?1 AND checked_ms >= ?2
GROUP BY service_id, agent_id, bucket_ms
ORDER BY bucket_ms ASC, service_id ASC
"#;

/// 按接收时间清理服务探测结果
/// Prune service probe results by their receipt time
pub(super) const PRUNE_SERVICE_RESULTS: &str = "DELETE FROM service_results WHERE received_ms < ?1";

/// 删除某个 agent 的全部服务探测结果
/// Delete all service probe results of one agent
pub(super) const DELETE_AGENT_SERVICE_RESULTS: &str =
    "DELETE FROM service_results WHERE agent_id = ?1";

/// 按主键查询单个 agent 元数据
/// Fetch metadata for one agent by primary key
pub(super) const SELECT_AGENT_METADATA: &str = r#"
SELECT agent_id, display_name, tags_json, group_name, display_index, hide_for_guest,
       note, public_note, updated_ms, region, enable_ddns, ddns_profiles_json,
       report_interval_seconds
FROM agent_metadata WHERE agent_id = ?1
"#;

/// 按 agent_id 升序列出全部 agent 元数据
/// List all agent metadata in ascending agent_id order
pub(super) const LIST_AGENT_METADATA: &str = r#"
SELECT agent_id, display_name, tags_json, group_name, display_index, hide_for_guest,
       note, public_note, updated_ms, region, enable_ddns, ddns_profiles_json,
       report_interval_seconds
FROM agent_metadata ORDER BY agent_id ASC
"#;

/// 写入或更新一个 agent 的元数据
/// Insert or update the metadata of one agent
pub(super) const UPSERT_AGENT_METADATA: &str = r#"
INSERT INTO agent_metadata (
    agent_id, display_name, tags_json, group_name, display_index, hide_for_guest,
    note, public_note, updated_ms, region, enable_ddns, ddns_profiles_json,
    report_interval_seconds
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
ON CONFLICT(agent_id) DO UPDATE SET
    display_name = excluded.display_name,
    tags_json = excluded.tags_json,
    group_name = excluded.group_name,
    display_index = excluded.display_index,
    hide_for_guest = excluded.hide_for_guest,
    note = excluded.note,
    public_note = excluded.public_note,
    updated_ms = excluded.updated_ms,
    region = excluded.region,
    enable_ddns = excluded.enable_ddns,
    ddns_profiles_json = excluded.ddns_profiles_json,
    report_interval_seconds = excluded.report_interval_seconds
"#;

/// 删除一个 agent 的元数据
/// Delete the metadata of one agent
pub(super) const DELETE_AGENT_METADATA: &str = "DELETE FROM agent_metadata WHERE agent_id = ?1";

/// 按 name 升序列出全部分组
/// List all groups in ascending name order
pub(super) const LIST_AGENT_GROUPS: &str = "SELECT name FROM agent_groups ORDER BY name ASC";

/// 写入或更新一个分组，已存在时保留创建时间
/// Insert or update one group, keeping the creation time when it exists
pub(super) const UPSERT_AGENT_GROUP: &str = r#"
INSERT INTO agent_groups (name, created_ms, updated_ms) VALUES (?1, ?2, ?2)
ON CONFLICT(name) DO UPDATE SET updated_ms = excluded.updated_ms
"#;

/// 删除一个分组
/// Delete one group
pub(super) const DELETE_AGENT_GROUP: &str = "DELETE FROM agent_groups WHERE name = ?1";

/// 按 key 升序读取全部设置项
/// Read all settings in ascending key order
pub(super) const LIST_SETTINGS: &str = "SELECT key, value FROM settings ORDER BY key ASC";

/// 写入或更新一个设置项
/// Insert or update one setting
pub(super) const UPSERT_SETTING: &str = r#"
INSERT INTO settings (key, value, updated_ms) VALUES (?1, ?2, ?3)
ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_ms = excluded.updated_ms
"#;

/// 删除一个设置项
/// Delete one setting
pub(super) const DELETE_SETTING: &str = "DELETE FROM settings WHERE key = ?1";

/// 读取一个设置项的值
/// Read the value of one setting
pub(super) const SELECT_SETTING: &str = "SELECT value FROM settings WHERE key = ?1";

/// 按创建时间升序、id 升序列出全部通知渠道
/// List all notification channels ordered by created_at_ms ascending, then id ascending
pub(super) const LIST_NOTIFICATION_CHANNELS: &str = r#"
SELECT id, name, kind, enabled, config_json, created_at_ms, updated_at_ms
FROM notification_channels
ORDER BY created_at_ms ASC, id ASC
"#;

/// 写入或更新一个通知渠道，已存在时保留创建时间
/// Insert or update one notification channel, keeping the creation time when it exists
pub(super) const UPSERT_NOTIFICATION_CHANNEL: &str = r#"
INSERT INTO notification_channels (
    id, name, kind, enabled, config_json, created_at_ms, updated_at_ms
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
ON CONFLICT(id) DO UPDATE SET
    name = excluded.name,
    kind = excluded.kind,
    enabled = excluded.enabled,
    config_json = excluded.config_json,
    updated_at_ms = excluded.updated_at_ms
"#;

/// 删除一个通知渠道
/// Delete one notification channel
pub(super) const DELETE_NOTIFICATION_CHANNEL: &str =
    "DELETE FROM notification_channels WHERE id = ?1";

/// 按创建时间升序、id 升序列出全部通知分组
/// List all notification groups ordered by created_at_ms ascending, then id ascending
pub(super) const LIST_NOTIFICATION_GROUPS: &str = r#"
SELECT id, name, channel_ids_json, created_at_ms, updated_at_ms
FROM notification_groups
ORDER BY created_at_ms ASC, id ASC
"#;

/// 写入或更新一个通知分组，已存在时保留创建时间
/// Insert or update one notification group, keeping the creation time when it exists
pub(super) const UPSERT_NOTIFICATION_GROUP: &str = r#"
INSERT INTO notification_groups (
    id, name, channel_ids_json, created_at_ms, updated_at_ms
) VALUES (?1, ?2, ?3, ?4, ?5)
ON CONFLICT(id) DO UPDATE SET
    name = excluded.name,
    channel_ids_json = excluded.channel_ids_json,
    updated_at_ms = excluded.updated_at_ms
"#;

/// 删除一个通知分组
/// Delete one notification group
pub(super) const DELETE_NOTIFICATION_GROUP: &str = "DELETE FROM notification_groups WHERE id = ?1";

/// 按创建时间升序、id 升序列出全部告警规则
/// List all alert rules ordered by created_at_ms ascending, then id ascending
pub(super) const LIST_ALERT_RULES: &str = r#"
SELECT id, name, enabled, rule_type, params_json,
       scope_groups_json, scope_agents_json, scope_services_json,
       notification_group_id, cooldown_seconds, notify_recovery,
       created_at_ms, updated_at_ms
FROM alert_rules
ORDER BY created_at_ms ASC, id ASC
"#;

/// 写入或更新一条告警规则，已存在时保留创建时间
/// Insert or update one alert rule, keeping the creation time when it exists
pub(super) const UPSERT_ALERT_RULE: &str = r#"
INSERT INTO alert_rules (
    id, name, enabled, rule_type, params_json,
    scope_groups_json, scope_agents_json, scope_services_json,
    notification_group_id, cooldown_seconds, notify_recovery,
    created_at_ms, updated_at_ms
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
ON CONFLICT(id) DO UPDATE SET
    name = excluded.name,
    enabled = excluded.enabled,
    rule_type = excluded.rule_type,
    params_json = excluded.params_json,
    scope_groups_json = excluded.scope_groups_json,
    scope_agents_json = excluded.scope_agents_json,
    scope_services_json = excluded.scope_services_json,
    notification_group_id = excluded.notification_group_id,
    cooldown_seconds = excluded.cooldown_seconds,
    notify_recovery = excluded.notify_recovery,
    updated_at_ms = excluded.updated_at_ms
"#;

/// 删除一条告警规则
/// Delete one alert rule
pub(super) const DELETE_ALERT_RULE: &str = "DELETE FROM alert_rules WHERE id = ?1";

/// 读取指定规则与目标的告警状态
/// Read the alert state for one rule and target
pub(super) const SELECT_ALERT_STATE: &str = r#"
SELECT rule_id, target_key, firing, last_triggered_at_ms, last_recovered_at_ms, last_value_json
FROM alert_states
WHERE rule_id = ?1 AND target_key = ?2
"#;

/// 列出指定规则下的全部告警状态，按 target_key 升序
/// List all alert states for one rule in ascending target_key order
pub(super) const LIST_ALERT_STATES_BY_RULE: &str = r#"
SELECT rule_id, target_key, firing, last_triggered_at_ms, last_recovered_at_ms, last_value_json
FROM alert_states
WHERE rule_id = ?1
ORDER BY target_key ASC
"#;

/// 写入或更新一条告警状态
/// Insert or update one alert state
pub(super) const UPSERT_ALERT_STATE: &str = r#"
INSERT INTO alert_states (
    rule_id, target_key, firing, last_triggered_at_ms, last_recovered_at_ms, last_value_json
) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
ON CONFLICT(rule_id, target_key) DO UPDATE SET
    firing = excluded.firing,
    last_triggered_at_ms = excluded.last_triggered_at_ms,
    last_recovered_at_ms = excluded.last_recovered_at_ms,
    last_value_json = excluded.last_value_json
"#;

/// 删除指定规则下的全部告警状态
/// Delete all alert states for one rule
pub(super) const DELETE_ALERT_STATES_BY_RULE: &str = "DELETE FROM alert_states WHERE rule_id = ?1";

/// 按创建时间升序、id 升序列出全部 DDNS 配置
/// List all DDNS profiles ordered by created time ascending, then id ascending
pub(super) const LIST_DDNS_PROFILES: &str = r#"
SELECT id, name, provider, enable_ipv4, enable_ipv6, max_retries, domains_json,
       access_id, access_secret, webhook_url, webhook_method, webhook_request_type,
       webhook_request_body, webhook_headers,
       ipv4_source, ipv4_interface, ipv4_match, ipv6_source, ipv6_interface, ipv6_match,
       notify_success_group_id, notify_failure_group_id,
       created_ms, updated_ms
FROM ddns_profiles
ORDER BY created_ms ASC, id ASC
"#;

/// 写入或更新一个 DDNS 配置，已存在时保留创建时间
/// Insert or update one DDNS profile, keeping the creation time when it exists
pub(super) const UPSERT_DDNS_PROFILE: &str = r#"
INSERT INTO ddns_profiles (
    id, name, provider, enable_ipv4, enable_ipv6, max_retries, domains_json,
    access_id, access_secret, webhook_url, webhook_method, webhook_request_type,
    webhook_request_body, webhook_headers,
    ipv4_source, ipv4_interface, ipv4_match, ipv6_source, ipv6_interface, ipv6_match,
    notify_success_group_id, notify_failure_group_id,
    created_ms, updated_ms
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24)
ON CONFLICT(id) DO UPDATE SET
    name = excluded.name,
    provider = excluded.provider,
    enable_ipv4 = excluded.enable_ipv4,
    enable_ipv6 = excluded.enable_ipv6,
    max_retries = excluded.max_retries,
    domains_json = excluded.domains_json,
    access_id = excluded.access_id,
    access_secret = excluded.access_secret,
    webhook_url = excluded.webhook_url,
    webhook_method = excluded.webhook_method,
    webhook_request_type = excluded.webhook_request_type,
    webhook_request_body = excluded.webhook_request_body,
    webhook_headers = excluded.webhook_headers,
    ipv4_source = excluded.ipv4_source,
    ipv4_interface = excluded.ipv4_interface,
    ipv4_match = excluded.ipv4_match,
    ipv6_source = excluded.ipv6_source,
    ipv6_interface = excluded.ipv6_interface,
    ipv6_match = excluded.ipv6_match,
    notify_success_group_id = excluded.notify_success_group_id,
    notify_failure_group_id = excluded.notify_failure_group_id,
    updated_ms = excluded.updated_ms
"#;

/// 删除一个 DDNS 配置
/// Delete one DDNS profile
pub(super) const DELETE_DDNS_PROFILE: &str = "DELETE FROM ddns_profiles WHERE id = ?1";
