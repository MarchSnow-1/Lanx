//! 存储驱动抽象与摘要类型
//! Storage driver abstraction and summary types

use std::collections::BTreeMap;
use std::sync::Arc;

use lanx_proto::AgentReport;

use crate::Result;

/// 单个 agent 的汇总信息
/// Summary information for one agent
#[derive(Debug, Clone, PartialEq)]
pub struct AgentSummary {
    /// agent 的唯一标识
    /// Unique agent identifier
    pub agent_id: String,
    /// 最近一次上报的主机名
    /// Hostname from the most recent report
    pub hostname: String,
    /// 最近一次上报的操作系统
    /// Operating system from the most recent report
    pub os: String,
    /// 最近一次上报的 CPU 架构
    /// CPU architecture from the most recent report
    pub arch: String,
    /// 最近一次上报的 agent 版本
    /// Agent version from the most recent report
    pub agent_version: String,
    /// 首次入库时刻的 Unix 毫秒时间戳
    /// Unix timestamp in milliseconds when the agent was first stored
    pub first_seen_ms: u64,
    /// 最近入库时刻的 Unix 毫秒时间戳
    /// Unix timestamp in milliseconds when the agent was last stored
    pub last_seen_ms: u64,
    /// 已保存的最新一份上报，没有可解析的上报时为 None
    /// Newest stored report, or None when no report can be parsed
    pub latest: Option<AgentReport>,
}

/// 某个 agent 在一天的流量合计
/// Traffic totals of one agent for one day
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrafficDay {
    /// UTC 日期，格式为 `YYYY-MM-DD`
    /// UTC date in `YYYY-MM-DD` form
    pub day: String,
    /// 当日累计接收字节数
    /// Bytes received during the day
    pub rx_bytes: u64,
    /// 当日累计发送字节数
    /// Bytes transmitted during the day
    pub tx_bytes: u64,
}

/// 数据库托管凭证的元数据，不包含 token 或其摘要
/// Metadata of a database-managed credential, without the token or its digest
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentCredentialMeta {
    /// agent 的唯一标识
    /// Unique agent identifier
    pub agent_id: String,
    /// 凭证首次写入的 Unix 毫秒时间戳
    /// Unix timestamp in milliseconds when the credential was first stored
    pub created_at_ms: u64,
}

/// 一段在线区间，`ongoing` 表示该区间延伸到了查询时刻
/// One online period; `ongoing` marks a period that reaches the query time
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlinePeriod {
    /// 区间起点，Unix 毫秒时间戳
    /// Period start as a Unix millisecond timestamp
    pub start_ms: u64,
    /// 区间终点，Unix 毫秒时间戳
    /// Period end as a Unix millisecond timestamp
    pub end_ms: u64,
    /// 会话在进行中且区间在窗口内延伸到 now 时为 true
    /// True when the session is active and the period reaches now inside the window
    pub ongoing: bool,
}

/// 某一天的在线时长
/// Online duration for one day
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlineDay {
    /// UTC 日期，格式为 `YYYY-MM-DD`
    /// UTC date in `YYYY-MM-DD` form
    pub day: String,
    /// 当日在线毫秒数
    /// Online milliseconds during the day
    pub online_ms: u64,
}

/// 在线历史查询结果
/// Result of an online history query
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OnlineHistoryData {
    /// 裁剪到查询窗口内的在线区间，按起点升序
    /// Online periods clipped to the query window, sorted by start ascending
    pub periods: Vec<OnlinePeriod>,
    /// 按 UTC 日拆分的在线时长，只含有在线时长的日期并按日期升序
    /// Online duration split by UTC day, only days with online time and sorted by day ascending
    pub daily: Vec<OnlineDay>,
}

/// 服务探测目标
/// Service probe target
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceTarget {
    /// 目标标识
    /// Target identifier
    pub id: String,
    /// 展示名称
    /// Display name
    pub name: String,
    /// 探测类型，例如 http、https、tcp 或 icmp
    /// Probe kind such as http, https, tcp or icmp
    pub kind: String,
    /// 探测地址
    /// Probe address
    pub target: String,
    /// 期望的探测间隔，单位秒
    /// Desired probe interval in seconds
    pub interval_seconds: u32,
    /// 单次探测超时，单位毫秒
    /// Per-probe timeout in milliseconds
    pub timeout_ms: u32,
    /// 是否启用
    /// Whether the target is enabled
    pub enabled: bool,
    /// 生效的分组名称，为空且 agents 为空时对全部 agent 生效
    /// Effective group names; when both this and agents are empty the target applies to all agents
    pub groups: Vec<String>,
    /// 生效的 agent 标识
    /// Effective agent identifiers
    pub agents: Vec<String>,
    /// 创建时刻的 Unix 毫秒时间戳
    /// Unix timestamp in milliseconds when the target was created
    pub created_ms: u64,
    /// 最近更新时刻的 Unix 毫秒时间戳
    /// Unix timestamp in milliseconds when the target was last updated
    pub updated_ms: u64,
}

/// 一条服务探测结果
/// One service probe result
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceResultRow {
    /// 对应的服务目标标识
    /// Identifier of the related service target
    pub service_id: String,
    /// 产生结果的 agent 标识
    /// Identifier of the agent that produced the result
    pub agent_id: String,
    /// 探测是否成功
    /// Whether the probe succeeded
    pub ok: bool,
    /// 探测耗时，单位毫秒，未知时为 None
    /// Probe latency in milliseconds, None when unknown
    pub latency_ms: Option<u64>,
    /// 探测时刻的 Unix 毫秒时间戳
    /// Unix timestamp in milliseconds when the probe ran
    pub checked_ms: u64,
}

/// 服务探测结果按时间桶聚合后的汇总
/// Aggregated service probe results within one time bucket
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceResultBucket {
    /// 对应的服务目标标识
    /// Identifier of the related service target
    pub service_id: String,
    /// 产生结果的 agent 标识
    /// Identifier of the agent that produced the result
    pub agent_id: String,
    /// 桶起点的 Unix 毫秒时间戳
    /// Unix timestamp in milliseconds at the start of the bucket
    pub bucket_ms: u64,
    /// 桶内成功的探测次数
    /// Number of successful probes in the bucket
    pub up: u64,
    /// 桶内失败的探测次数
    /// Number of failed probes in the bucket
    pub down: u64,
    /// 桶内已记录延迟的总和
    /// Sum of recorded latencies in the bucket
    pub latency_sum: u64,
    /// 桶内已记录延迟的样本数
    /// Number of latency samples in the bucket
    pub latency_count: u64,
}

/// 可编辑的 agent 元数据字段，更新时间由存储层写入
/// Editable agent metadata fields; the update time is written by the storage layer
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentMetadataInput {
    /// 自定义展示名
    /// Custom display name
    pub display_name: Option<String>,
    /// 标签列表
    /// Tag list
    pub tags: Vec<String>,
    /// 分组名称
    /// Group name
    pub group_name: Option<String>,
    /// 展示排序值，越小越靠前
    /// Display order value, smaller values come first
    pub display_index: i64,
    /// 是否对访客隐藏
    /// Whether the agent is hidden from guests
    pub hide_for_guest: bool,
    /// 备注
    /// Note
    pub note: Option<String>,
    /// 公开备注
    /// Public note
    pub public_note: Option<String>,
    /// 手动指定的地区代码，为空时使用上报值
    /// Manually chosen region code, using the reported value when empty
    pub region: Option<String>,
    /// 是否启用该 agent 的 DDNS 更新
    /// Whether DDNS updates are enabled for the agent
    pub enable_ddns: bool,
    /// 绑定到该 agent 的 DDNS 配置标识，按绑定顺序保存
    /// DDNS profile identifiers bound to the agent, kept in binding order
    pub ddns_profiles: Vec<String>,
    /// 服务端下发的可选上报间隔（秒），None 表示不下发
    /// Optional server-pushed report interval in seconds; None omits it
    pub report_interval_seconds: Option<u64>,
}

/// 已保存的 agent 元数据
/// Stored agent metadata
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentMetadata {
    /// 自定义展示名
    /// Custom display name
    pub display_name: Option<String>,
    /// 标签列表
    /// Tag list
    pub tags: Vec<String>,
    /// 分组名称
    /// Group name
    pub group_name: Option<String>,
    /// 展示排序值，越小越靠前
    /// Display order value, smaller values come first
    pub display_index: i64,
    /// 是否对访客隐藏
    /// Whether the agent is hidden from guests
    pub hide_for_guest: bool,
    /// 备注
    /// Note
    pub note: Option<String>,
    /// 公开备注
    /// Public note
    pub public_note: Option<String>,
    /// 手动指定的地区代码，为空时使用上报值
    /// Manually chosen region code, using the reported value when empty
    pub region: Option<String>,
    /// 是否启用该 agent 的 DDNS 更新
    /// Whether DDNS updates are enabled for the agent
    pub enable_ddns: bool,
    /// 绑定到该 agent 的 DDNS 配置标识，按绑定顺序保存
    /// DDNS profile identifiers bound to the agent, kept in binding order
    pub ddns_profiles: Vec<String>,
    /// 服务端下发的可选上报间隔（秒），None 表示不下发
    /// Optional server-pushed report interval in seconds; None omits it
    pub report_interval_seconds: Option<u64>,
    /// 最近更新时刻的 Unix 毫秒时间戳
    /// Unix timestamp in milliseconds when the metadata was last updated
    pub updated_ms: u64,
}

/// 可持久化上报的存储后端
/// Storage backend that persists reports
pub trait Store: Send + Sync {
    /// 创建或升级表结构，可重复调用
    /// Create or upgrade the schema; safe to call repeatedly
    fn migrate(&self) -> Result<()>;

    /// 校验并保存一份上报，`received_ms` 是服务端收到它的时刻
    /// Validate and save one report; `received_ms` is when the server received it
    fn save_report(&self, report: &AgentReport, received_ms: u64) -> Result<()>;

    /// 在单次存储调用内完成上报入库、流量聚合、在线状态记录、服务结果写入，并按需执行历史裁剪
    /// 默认实现依次调用已有方法以保持后端与测试 mock 兼容；具体后端可覆写为单事务以减少锁竞争与往返开销
    ///
    /// Store a report, aggregate traffic, update online state, persist service results and optionally prune in one call
    /// The default implementation delegates to existing methods for backend and mock compatibility; backends may override it with a single transaction to reduce lock contention and round trips
    #[allow(clippy::too_many_arguments)]
    fn ingest_report(
        &self,
        report: &AgentReport,
        received_ms: u64,
        online_window_ms: u64,
        service_results: &[ServiceResultRow],
        prune_reports: Option<(usize, usize)>,
    ) -> Result<()> {
        self.save_report(report, received_ms)?;
        self.record_online(&report.agent_id, received_ms, online_window_ms)?;
        if !service_results.is_empty() {
            self.save_service_results(&report.agent_id, service_results)?;
        }
        if let Some((keep, max_bytes)) = prune_reports {
            self.prune_agent_reports(&report.agent_id, keep)?;
            self.prune_agent_reports_to_bytes(&report.agent_id, max_bytes)?;
        }
        Ok(())
    }

    /// 列出全部 agent，按最近入库时间倒序
    /// List all agents, most recently stored first
    fn list_agents(&self) -> Result<Vec<AgentSummary>>;

    /// 查找单个 agent 的汇总信息，不存在时返回 Ok(None)
    /// 默认实现遍历 `list_agents`，SQLite 实现按主键读取单行
    ///
    /// Find the summary of one agent, returning Ok(None) when it does not exist
    /// The default implementation scans `list_agents`; the SQLite implementation reads one row by primary key
    fn find_agent(&self, agent_id: &str) -> Result<Option<AgentSummary>> {
        Ok(self
            .list_agents()?
            .into_iter()
            .find(|agent| agent.agent_id == agent_id))
    }

    /// 读取某个 agent 的最新上报，不存在时返回 Ok(None)
    /// Read the newest report of one agent; returns Ok(None) when it does not exist
    fn latest_report(&self, agent_id: &str) -> Result<Option<AgentReport>>;

    /// 读取某个 agent 的上报历史，最新在前，最多 `limit` 条
    /// Read the report history of one agent, newest first, at most `limit` entries
    fn report_history(&self, agent_id: &str, limit: usize) -> Result<Vec<AgentReport>>;

    /// 读取某个 agent 的上报历史，同时受条数与序列化字节预算限制，最新在前
    /// `max_bytes` 是返回结果按 JSON 数组紧凑序列化后的字节上限，即各报告 JSON 字节之和加逗号与方括号，不是内存中 `Vec` 或结构体大小的估算
    /// 从最新一条开始累计，首条就超过预算时返回空列表；默认实现委托 `report_history` 且不执行字节限制
    ///
    /// Read the report history of one agent bounded by entry count and serialized bytes, newest first
    /// `max_bytes` bounds the compact JSON array serialization of the result, meaning the sum of each report JSON plus commas and brackets, not an estimate of the in-memory `Vec` or struct size
    /// Entries are accumulated from the newest one and an oversized first entry yields an empty list; the default implementation delegates to `report_history` without enforcing the byte cap
    fn report_history_bounded(
        &self,
        agent_id: &str,
        limit: usize,
        max_bytes: usize,
    ) -> Result<Vec<AgentReport>> {
        let _ = max_bytes;
        self.report_history(agent_id, limit)
    }

    /// 按插入顺序保留某个 agent 最近的 `keep` 条上报并删除其余，返回删除行数
    /// `keep = 0` 会删除该 agent 的全部历史，未知 agent 返回 0
    ///
    /// Keep the newest `keep` reports of one agent in insertion order and delete the rest, returning the deleted row count
    /// `keep = 0` deletes all history of the agent, and an unknown agent returns 0
    fn prune_agent_reports(&self, agent_id: &str, keep: usize) -> Result<u64>;

    /// 按字节预算保留某个 agent 最新的上报，返回删除行数
    /// 从最旧的行开始删除，直到保留行的 `report_json` 字节数之和不超过 `max_bytes` 或历史为空；`max_bytes = 0` 删除全部历史，未知 agent 返回 0
    ///
    /// Keep the newest reports of one agent within a byte budget, returning the deleted row count
    /// Delete from the oldest rows until the kept `report_json` byte sum is at most `max_bytes` or the history is empty; `max_bytes = 0` deletes all history, and an unknown agent returns 0
    fn prune_agent_reports_to_bytes(&self, agent_id: &str, max_bytes: usize) -> Result<u64>;

    /// 删除接收时间早于 `before_ms` 的上报历史，返回删除行数
    /// 默认实现不删除任何行并返回 0，供不存储历史时间的测试 mock 使用
    ///
    /// Delete report history received before `before_ms`, returning the deleted row count
    /// The default implementation deletes nothing and returns 0 for test mocks that do not store report timestamps
    fn prune_reports_before(&self, _before_ms: u64) -> Result<u64> {
        Ok(0)
    }

    /// 手动清除服务器监测历史；`agent_id` 为 None 时清空全部，返回删除行数
    /// 默认实现不删除任何行并返回 0
    ///
    /// Manually clear server monitoring history; clears all when `agent_id` is None and returns the deleted row count
    /// The default implementation deletes nothing and returns 0
    fn clear_reports(&self, _agent_id: Option<&str>) -> Result<u64> {
        Ok(0)
    }

    /// 查询某个 agent 在日期区间内的按日流量，区间两端都包含
    /// 日期为 `YYYY-MM-DD` 字符串并按字典序比较；`interface` 为 Some 时只统计该接口，为 None 时按日汇总全部接口，结果按 day 升序
    /// 默认实现返回空列表，供不存储流量的后端或测试 mock 使用
    ///
    /// Query daily traffic of one agent within a date range, both ends inclusive
    /// Days are `YYYY-MM-DD` strings compared lexicographically; with `interface` as Some only that interface is counted, with None all interfaces are summed per day, and results are sorted by day ascending
    /// The default implementation returns an empty list for backends or test mocks that do not store traffic
    fn traffic_daily(
        &self,
        _agent_id: &str,
        _from_day: &str,
        _to_day: &str,
        _interface: Option<&str>,
    ) -> Result<Vec<TrafficDay>> {
        Ok(Vec::new())
    }

    /// 删除早于 `before_day` 的按日流量，返回删除行数
    /// 默认实现不删除任何行并返回 0，供不存储流量的后端或测试 mock 使用
    ///
    /// Delete daily traffic older than `before_day`, returning the deleted row count
    /// The default implementation deletes nothing and returns 0 for backends or test mocks that do not store traffic
    fn prune_traffic_before(&self, _before_day: &str) -> Result<u64> {
        Ok(0)
    }

    /// 读取某个 agent 的 token 摘要，没有数据库凭证时返回 None
    /// 默认实现返回 None，供不管理凭证的后端或测试 mock 使用
    ///
    /// Read the token digest of one agent, returning None when no database credential exists
    /// The default implementation returns None for backends or test mocks that do not manage credentials
    fn agent_credential_digest(&self, _agent_id: &str) -> Result<Option<[u8; 32]>> {
        Ok(None)
    }

    /// 写入或更新某个 agent 的 token 摘要，已存在时保留最早的创建时间
    /// 默认实现不做任何事，供不管理凭证的后端或测试 mock 使用
    /// SQLite 实现会把已存的 token 清空，避免摘要与 token 不一致
    ///
    /// Insert or update the token digest of one agent, keeping the earliest creation time when it exists
    /// The default implementation does nothing for backends or test mocks that do not manage credentials
    /// The SQLite implementation clears any stored token so the digest and token cannot disagree
    fn upsert_agent_credential(
        &self,
        _agent_id: &str,
        _digest: &[u8; 32],
        _now_ms: u64,
    ) -> Result<()> {
        Ok(())
    }

    /// 写入或更新某个 agent 的 token 摘要与明文 token，已存在时保留最早的创建时间
    /// 默认实现不做任何事，供不管理凭证的后端或测试 mock 使用
    ///
    /// Insert or update the token digest and plaintext token of one agent, keeping the earliest creation time when it exists
    /// The default implementation does nothing for backends or test mocks that do not manage credentials
    fn upsert_agent_credential_with_token(
        &self,
        _agent_id: &str,
        _digest: &[u8; 32],
        _token: &str,
        _created_ms: u64,
    ) -> Result<()> {
        Ok(())
    }

    /// 读取某个 agent 已保存的明文 token，没有 token 时返回 None
    /// 默认实现返回 None，供不管理凭证的后端或测试 mock 使用
    ///
    /// Read the stored plaintext token of one agent, returning None when there is no token
    /// The default implementation returns None for backends or test mocks that do not manage credentials
    fn agent_credential_token(&self, _agent_id: &str) -> Result<Option<String>> {
        Ok(None)
    }

    /// 列出全部数据库托管凭证的元数据，按 agent_id 升序
    /// 默认实现返回空列表，供不管理凭证的后端或测试 mock 使用
    ///
    /// List the metadata of all database-managed credentials in ascending agent_id order
    /// The default implementation returns an empty list for backends or test mocks that do not manage credentials
    fn list_agent_credentials(&self) -> Result<Vec<AgentCredentialMeta>> {
        Ok(Vec::new())
    }

    /// 删除某个 agent 的数据库凭证，返回是否删除了行
    /// 默认实现返回 false，供不管理凭证的后端或测试 mock 使用
    ///
    /// Delete the database credential of one agent, returning whether a row was removed
    /// The default implementation returns false for backends or test mocks that do not manage credentials
    fn remove_agent_credential(&self, _agent_id: &str) -> Result<bool> {
        Ok(false)
    }

    /// 删除某个 agent 的凭证与已存数据，返回是否有任何内容被删除
    /// 默认实现返回 false，供不管理凭证的后端或测试 mock 使用
    ///
    /// Delete the credential and stored data of one agent, returning whether anything was removed
    /// The default implementation returns false for backends or test mocks that do not manage credentials
    fn delete_agent_data(&self, _agent_id: &str) -> Result<bool> {
        Ok(false)
    }

    /// 记录一次活跃上报，窗口内续接会话，窗口外关闭旧会话并开启新会话
    /// `online_window_ms` 是允许的报告间隔，`now_ms` 是本次接收时刻
    /// 默认实现不做任何事，供不记录在线状态的测试 mock 使用
    ///
    /// Record one active report: continue the session inside the window, otherwise close the old session and open a new one
    /// `online_window_ms` is the allowed report gap and `now_ms` is the current receipt time
    /// The default implementation does nothing for test mocks that do not track online state
    fn record_online(&self, _agent_id: &str, _now_ms: u64, _online_window_ms: u64) -> Result<()> {
        Ok(())
    }

    /// 查询某个 agent 在时间窗口内的在线历史
    /// 会话被裁剪到 `from_ms..=to_ms`，进行中的会话在 `now_ms` 前有活动时延续到 `now_ms`，超过 `online_window_ms` 的会话按最后活跃时刻逻辑关闭
    /// 默认实现返回空结果，供不记录在线状态的测试 mock 使用
    ///
    /// Query the online history of one agent within a time window
    /// Sessions are clipped to `from_ms..=to_ms`, an ongoing session with activity within `online_window_ms` of `now_ms` extends to `now_ms`, and a session older than the window is logically closed at its last active time
    /// The default implementation returns an empty result for test mocks that do not track online state
    fn online_history(
        &self,
        _agent_id: &str,
        _from_ms: u64,
        _to_ms: u64,
        _now_ms: u64,
        _online_window_ms: u64,
    ) -> Result<OnlineHistoryData> {
        Ok(OnlineHistoryData::default())
    }

    /// 删除早于 `before_ms` 的在线会话，返回删除行数
    /// 默认实现不删除任何行并返回 0，供不记录在线状态的测试 mock 使用
    ///
    /// Delete online sessions older than `before_ms`, returning the deleted row count
    /// The default implementation deletes nothing and returns 0 for test mocks that do not track online state
    fn prune_online_before(&self, _before_ms: u64) -> Result<u64> {
        Ok(0)
    }

    /// 记录服务端开始优雅关闭或重启的停机起点
    /// Record the start timestamp of a graceful server shutdown or restart
    fn record_server_shutdown(&self, ts_ms: u64) -> Result<()>;

    /// 记录服务端启动完成，关闭未闭合的停机时段
    /// Record server startup, closing any open downtime periods
    fn record_server_startup(&self, ts_ms: u64) -> Result<()>;

    /// 查询与 `[from_ms, to_ms]` 相交且已合并的服务端停机（无数据）时段
    /// List merged server downtime (no-data) periods overlapping `[from_ms, to_ms]`
    fn list_server_downtime_periods(&self, from_ms: u64, to_ms: u64) -> Result<Vec<(u64, u64)>>;

    /// 列出全部服务探测目标，按 id 升序
    /// 默认实现返回空列表，供不管理服务目标的测试 mock 使用
    ///
    /// List all service probe targets in ascending id order
    /// The default implementation returns an empty list for test mocks that do not manage service targets
    fn list_service_targets(&self) -> Result<Vec<ServiceTarget>> {
        Ok(Vec::new())
    }

    /// 写入或更新一个服务探测目标，已存在时保留创建时间
    /// 默认实现不做任何事，供不管理服务目标的测试 mock 使用
    ///
    /// Insert or update one service probe target, keeping the creation time when it exists
    /// The default implementation does nothing for test mocks that do not manage service targets
    fn upsert_service_target(&self, _target: &ServiceTarget) -> Result<()> {
        Ok(())
    }

    /// 删除一个服务探测目标，返回是否删除了行
    /// 默认实现返回 false，供不管理服务目标的测试 mock 使用
    ///
    /// Delete one service probe target, returning whether a row was removed
    /// The default implementation returns false for test mocks that do not manage service targets
    fn delete_service_target(&self, _id: &str) -> Result<bool> {
        Ok(false)
    }

    /// 保存一批服务探测结果，`agent_id` 是认证后的权威归属
    /// 默认实现不做任何事，供不保存服务结果的测试 mock 使用
    ///
    /// Save a batch of service probe results; `agent_id` is the authoritative owner from authentication
    /// The default implementation does nothing for test mocks that do not save service results
    fn save_service_results(&self, _agent_id: &str, _results: &[ServiceResultRow]) -> Result<()> {
        Ok(())
    }

    /// 读取不早于 `since_ms` 的服务探测结果，最新在前，最多 `limit` 条
    /// 默认实现返回空列表，供不保存服务结果的测试 mock 使用
    ///
    /// Read service probe results not older than `since_ms`, newest first, at most `limit` entries
    /// The default implementation returns an empty list for test mocks that do not save service results
    fn service_results_since(
        &self,
        _since_ms: u64,
        _limit: usize,
    ) -> Result<Vec<ServiceResultRow>> {
        Ok(Vec::new())
    }

    /// 按 agent 与时间桶聚合服务探测结果，桶按时间升序排列
    /// 默认实现返回空列表，供不保存服务结果的测试 mock 使用
    ///
    /// Aggregate service probe results per agent and time bucket in ascending bucket order
    /// The default implementation returns an empty list for test mocks that do not save service results
    fn service_result_buckets_for_agent(
        &self,
        _agent_id: &str,
        _since_ms: u64,
        _bucket_ms: u64,
    ) -> Result<Vec<ServiceResultBucket>> {
        Ok(Vec::new())
    }

    /// 删除早于 `before_ms` 的服务探测结果，返回删除行数
    /// 默认实现不删除任何行并返回 0，供不保存服务结果的测试 mock 使用
    ///
    /// Delete service probe results older than `before_ms`, returning the deleted row count
    /// The default implementation deletes nothing and returns 0 for test mocks that do not save service results
    fn prune_service_results_before(&self, _before_ms: u64) -> Result<u64> {
        Ok(0)
    }

    /// 手动清除探测目标监测历史；`service_id` 为 None 时清空全部，返回删除行数
    /// 默认实现不删除任何行并返回 0
    ///
    /// Manually clear probe target monitoring history; clears all when `service_id` is None and returns the deleted row count
    /// The default implementation deletes nothing and returns 0
    fn clear_service_results(&self, _service_id: Option<&str>) -> Result<u64> {
        Ok(0)
    }

    /// 查询单个 agent 的元数据，不存在时返回 None
    /// 默认实现回退到 `list_agent_metadata`，具体后端应覆写为按主键点查
    ///
    /// Fetch metadata for one agent, returning None when absent
    /// The default implementation falls back to `list_agent_metadata`; backends should override it with a primary-key lookup
    fn agent_metadata(&self, agent_id: &str) -> Result<Option<AgentMetadata>> {
        Ok(self
            .list_agent_metadata()?
            .into_iter()
            .find(|(id, _)| id == agent_id)
            .map(|(_, metadata)| metadata))
    }

    /// 列出全部 agent 元数据，按 agent_id 升序
    /// 默认实现返回空列表，供不保存元数据的测试 mock 使用
    ///
    /// List all agent metadata in ascending agent_id order
    /// The default implementation returns an empty list for test mocks that do not save metadata
    fn list_agent_metadata(&self) -> Result<Vec<(String, AgentMetadata)>> {
        Ok(Vec::new())
    }

    /// 写入或更新一个 agent 的元数据，返回带更新时间的已存值
    /// 默认实现不持久化，回显输入并把 `updated_ms` 置为 0，供不保存元数据的测试 mock 使用
    ///
    /// Insert or update the metadata of one agent, returning the stored value with its update time
    /// The default implementation does not persist, echoing the input with `updated_ms` set to 0 for test mocks that do not save metadata
    fn upsert_agent_metadata(
        &self,
        _agent_id: &str,
        metadata: &AgentMetadataInput,
    ) -> Result<AgentMetadata> {
        Ok(AgentMetadata {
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
            updated_ms: 0,
        })
    }

    /// 删除一个 agent 的元数据，返回是否删除了行
    /// 默认实现返回 false，供不保存元数据的测试 mock 使用
    ///
    /// Delete the metadata of one agent, returning whether a row was removed
    /// The default implementation returns false for test mocks that do not save metadata
    fn delete_agent_metadata(&self, _agent_id: &str) -> Result<bool> {
        Ok(false)
    }

    /// 列出全部分组名称，按 name 升序
    /// 默认实现返回空列表，供不管理分组的测试 mock 使用
    ///
    /// List all group names in ascending name order
    /// The default implementation returns an empty list for test mocks that do not manage groups
    fn list_agent_groups(&self) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    /// 写入或更新一个分组，已存在时保留创建时间
    /// 默认实现不做任何事，供不管理分组的测试 mock 使用
    ///
    /// Insert or update one group, keeping the creation time when it exists
    /// The default implementation does nothing for test mocks that do not manage groups
    fn upsert_agent_group(&self, _name: &str, _now_ms: u64) -> Result<()> {
        Ok(())
    }

    /// 删除一个分组，返回是否删除了行
    /// 默认实现返回 false，供不管理分组的测试 mock 使用
    ///
    /// Delete one group, returning whether a row was removed
    /// The default implementation returns false for test mocks that do not manage groups
    fn delete_agent_group(&self, _name: &str) -> Result<bool> {
        Ok(false)
    }

    /// 读取全部设置项，按 key 升序
    /// 默认实现返回空映射，供不保存设置的测试 mock 使用
    ///
    /// Read all settings in ascending key order
    /// The default implementation returns an empty map for test mocks that do not save settings
    fn all_settings(&self) -> Result<BTreeMap<String, String>> {
        Ok(BTreeMap::new())
    }

    /// 逐项写入或更新设置，不删除未出现的 key
    /// 默认实现不做任何事，供不保存设置的测试 mock 使用
    ///
    /// Insert or update settings one by one without deleting keys that are absent
    /// The default implementation does nothing for test mocks that do not save settings
    fn set_settings(&self, _settings: &BTreeMap<String, String>, _updated_ms: u64) -> Result<()> {
        Ok(())
    }

    /// 删除一个设置项，返回是否删除了行
    /// 默认实现返回 false，供不保存设置的测试 mock 使用
    ///
    /// Delete one setting, returning whether a row was removed
    /// The default implementation returns false for test mocks that do not save settings
    fn delete_setting(&self, _key: &str) -> Result<bool> {
        Ok(false)
    }

    /// 读取一个设置项，不存在时返回 Ok(None)
    /// 默认实现返回 None，供不保存设置的测试 mock 使用
    ///
    /// Read one setting, returning Ok(None) when it does not exist
    /// The default implementation returns None for test mocks that do not save settings
    fn setting(&self, _key: &str) -> Result<Option<String>> {
        Ok(None)
    }

    /// 列出全部通知渠道，按创建时间升序
    /// 默认实现返回空列表，供不管理通知渠道的测试 mock 使用
    ///
    /// List all notification channels in ascending creation order
    /// The default implementation returns an empty list for test mocks that do not manage notification channels
    fn list_notification_channels(&self) -> Result<Vec<NotificationChannel>> {
        Ok(Vec::new())
    }

    /// 写入或更新一个通知渠道，已存在时保留创建时间
    /// 默认实现不做任何事，供不管理通知渠道的测试 mock 使用
    ///
    /// Insert or update one notification channel, keeping the creation time when it exists
    /// The default implementation does nothing for test mocks that do not manage notification channels
    fn upsert_notification_channel(&self, _channel: &NotificationChannel) -> Result<()> {
        Ok(())
    }

    /// 删除一个通知渠道，返回是否删除了行
    /// 默认实现返回 false，供不管理通知渠道的测试 mock 使用
    ///
    /// Delete one notification channel, returning whether a row was removed
    /// The default implementation returns false for test mocks that do not manage notification channels
    fn delete_notification_channel(&self, _id: &str) -> Result<bool> {
        Ok(false)
    }

    /// 列出全部通知分组，按创建时间升序
    /// 默认实现返回空列表，供不管理通知分组的测试 mock 使用
    ///
    /// List all notification groups in ascending creation order
    /// The default implementation returns an empty list for test mocks that do not manage notification groups
    fn list_notification_groups(&self) -> Result<Vec<NotificationGroup>> {
        Ok(Vec::new())
    }

    /// 写入或更新一个通知分组，已存在时保留创建时间
    /// 默认实现不做任何事，供不管理通知分组的测试 mock 使用
    ///
    /// Insert or update one notification group, keeping the creation time when it exists
    /// The default implementation does nothing for test mocks that do not manage notification groups
    fn upsert_notification_group(&self, _group: &NotificationGroup) -> Result<()> {
        Ok(())
    }

    /// 删除一个通知分组，返回是否删除了行
    /// 默认实现返回 false，供不管理通知分组的测试 mock 使用
    ///
    /// Delete one notification group, returning whether a row was removed
    /// The default implementation returns false for test mocks that do not manage notification groups
    fn delete_notification_group(&self, _id: &str) -> Result<bool> {
        Ok(false)
    }

    /// 列出全部告警规则，按创建时间升序
    /// 默认实现返回空列表，供不管理告警规则的测试 mock 使用
    ///
    /// List all alert rules in ascending creation order
    /// The default implementation returns an empty list for test mocks that do not manage alert rules
    fn list_alert_rules(&self) -> Result<Vec<AlertRule>> {
        Ok(Vec::new())
    }

    /// 写入或更新一条告警规则，已存在时保留创建时间
    /// 默认实现不做任何事，供不管理告警规则的测试 mock 使用
    ///
    /// Insert or update one alert rule, keeping the creation time when it exists
    /// The default implementation does nothing for test mocks that do not manage alert rules
    fn upsert_alert_rule(&self, _rule: &AlertRule) -> Result<()> {
        Ok(())
    }

    /// 删除一条告警规则并级联清理其告警状态，返回是否删除了规则行
    /// 默认实现返回 false，供不管理告警规则的测试 mock 使用
    ///
    /// Delete one alert rule and cascade-delete its alert states, returning whether a rule row was removed
    /// The default implementation returns false for test mocks that do not manage alert rules
    fn delete_alert_rule(&self, _id: &str) -> Result<bool> {
        Ok(false)
    }

    /// 读取指定规则与目标的告警状态，不存在时返回 Ok(None)
    /// 默认实现返回 None，供不管理告警状态的测试 mock 使用
    ///
    /// Read the alert state for one rule and target, returning Ok(None) when absent
    /// The default implementation returns None for test mocks that do not manage alert states
    fn alert_state(&self, _rule_id: &str, _target_key: &str) -> Result<Option<AlertState>> {
        Ok(None)
    }

    /// 列出指定规则下的全部告警状态，按 target_key 升序
    /// 默认实现返回空列表，供不管理告警状态的测试 mock 使用
    ///
    /// List all alert states for one rule in ascending target_key order
    /// The default implementation returns an empty list for test mocks that do not manage alert states
    fn list_alert_states(&self, _rule_id: &str) -> Result<Vec<AlertState>> {
        Ok(Vec::new())
    }

    /// 写入或更新一条告警状态
    /// 默认实现不做任何事，供不管理告警状态的测试 mock 使用
    ///
    /// Insert or update one alert state
    /// The default implementation does nothing for test mocks that do not manage alert states
    fn upsert_alert_state(&self, _state: &AlertState) -> Result<()> {
        Ok(())
    }

    /// 删除指定规则下的全部告警状态，返回删除行数
    /// 默认实现返回 0，供不管理告警状态的测试 mock 使用
    ///
    /// Delete all alert states for one rule, returning the deleted row count
    /// The default implementation returns 0 for test mocks that do not manage alert states
    fn delete_alert_states_by_rule(&self, _rule_id: &str) -> Result<u64> {
        Ok(0)
    }

    /// 列出全部 DDNS 配置，按创建时间升序
    /// 默认实现返回空列表，供不管理 DDNS 配置的测试 mock 使用
    ///
    /// List all DDNS profiles in ascending creation order
    /// The default implementation returns an empty list for test mocks that do not manage DDNS profiles
    fn list_ddns_profiles(&self) -> Result<Vec<DdnsProfile>> {
        Ok(Vec::new())
    }

    /// 写入或更新一个 DDNS 配置，已存在时保留创建时间
    /// 默认实现不做任何事，供不管理 DDNS 配置的测试 mock 使用
    ///
    /// Insert or update one DDNS profile, keeping the creation time when it exists
    /// The default implementation does nothing for test mocks that do not manage DDNS profiles
    fn upsert_ddns_profile(&self, _profile: &DdnsProfile) -> Result<()> {
        Ok(())
    }

    /// 删除一批 DDNS 配置，返回删除行数
    /// 默认实现不删除任何行并返回 0，供不管理 DDNS 配置的测试 mock 使用
    ///
    /// Delete a batch of DDNS profiles, returning the deleted row count
    /// The default implementation deletes nothing and returns 0 for test mocks that do not manage DDNS profiles
    fn delete_ddns_profiles(&self, _ids: &[String]) -> Result<u64> {
        Ok(0)
    }

    /// 该存储后端是否支持持久化管理员会话（SQLite 与 MySQL 返回 true；未实现的测试 mock 返回 false）
    /// Whether this backend persists admin sessions (true for SQLite and MySQL; false for minimal test mocks)
    fn supports_persistent_sessions(&self) -> bool {
        false
    }

    /// 创建管理员会话（仅保存会话 ID 摘要），先清理过期项再检查容量上限，返回是否成功创建
    /// Create an admin session (digest only), pruning expired rows before enforcing `max_sessions`; returns whether it was created
    fn create_session(
        &self,
        _digest: &[u8; 32],
        _expires_at_ms: u64,
        _now_ms: u64,
        _max_sessions: usize,
    ) -> Result<bool> {
        Ok(false)
    }

    /// 查找仍有效的管理员会话并返回过期时间戳（同时清理过期项）
    /// Look up a valid admin session and return its expiry timestamp while pruning expired rows
    fn lookup_session(&self, _digest: &[u8; 32], _now_ms: u64) -> Result<Option<u64>> {
        Ok(None)
    }

    /// 删除指定摘要的管理员会话，返回是否删除了行
    /// Delete the admin session with the given digest, returning whether a row was removed
    fn delete_session(&self, _digest: &[u8; 32]) -> Result<bool> {
        Ok(false)
    }

    /// 清空全部管理员会话，返回删除行数（修改/重置管理员密码时调用）
    /// Delete all admin sessions and return the removed count (used on password change/reset)
    fn clear_sessions(&self) -> Result<u64> {
        Ok(0)
    }

    /// 尝试抢占或续租后台任务租约；仅当租约不存在、已过期或当前已由 `owner_id` 持有时成功
    /// Try to acquire or renew a background worker lease; succeeds only when absent, expired, or already owned by `owner_id`
    fn try_acquire_lease(
        &self,
        _name: &str,
        _owner_id: &str,
        _now_ms: u64,
        _ttl_ms: u64,
    ) -> Result<bool> {
        Ok(true)
    }

    /// 主动释放由 `owner_id` 持有的后台任务租约（优雅退出时调用）
    /// Release a background worker lease currently held by `owner_id` (called on graceful shutdown)
    fn release_lease(&self, _name: &str, _owner_id: &str) -> Result<()> {
        Ok(())
    }
}

/// 通知渠道配置
/// Notification channel configuration
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationChannel {
    /// 渠道唯一标识
    /// Unique channel identifier
    pub id: String,
    /// 展示名称
    /// Display name
    pub name: String,
    /// 渠道类型，例如 bark 或 webhook
    /// Channel kind such as bark or webhook
    pub kind: String,
    /// 是否启用
    /// Whether the channel is enabled
    pub enabled: bool,
    /// 渠道配置 JSON 字符串
    /// Channel configuration as a JSON string
    pub config_json: String,
    /// 创建时刻的 Unix 毫秒时间戳
    /// Unix timestamp in milliseconds when the channel was created
    pub created_at_ms: u64,
    /// 最近更新时刻的 Unix 毫秒时间戳
    /// Unix timestamp in milliseconds when the channel was last updated
    pub updated_at_ms: u64,
}

/// 通知分组配置
/// Notification group configuration
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationGroup {
    /// 分组唯一标识
    /// Unique group identifier
    pub id: String,
    /// 展示名称
    /// Display name
    pub name: String,
    /// 关联的通知渠道标识列表
    /// List of associated notification channel identifiers
    pub channel_ids: Vec<String>,
    /// 创建时刻的 Unix 毫秒时间戳
    /// Unix timestamp in milliseconds when the group was created
    pub created_at_ms: u64,
    /// 最近更新时刻的 Unix 毫秒时间戳
    /// Unix timestamp in milliseconds when the group was last updated
    pub updated_at_ms: u64,
}

/// 告警规则配置
/// Alert rule configuration
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertRule {
    /// 规则唯一标识
    /// Unique rule identifier
    pub id: String,
    /// 展示名称
    /// Display name
    pub name: String,
    /// 是否启用
    /// Whether the rule is enabled
    pub enabled: bool,
    /// 规则类型
    /// Rule type
    pub rule_type: String,
    /// 规则参数 JSON 字符串
    /// Rule parameters as a JSON string
    pub params_json: String,
    /// 生效的服务器分组名称列表，为空时表示不限分组
    /// Effective server group names; empty means all groups
    pub scope_groups: Vec<String>,
    /// 生效的 agent 标识列表，为空时表示不限 agent
    /// Effective agent identifiers; empty means all agents
    pub scope_agents: Vec<String>,
    /// 生效的服务标识列表，为空时表示不限服务
    /// Effective service identifiers; empty means all services
    pub scope_services: Vec<String>,
    /// 关联的通知分组标识
    /// Associated notification group identifier
    pub notification_group_id: String,
    /// 冷却时间，单位秒
    /// Cooldown duration in seconds
    pub cooldown_seconds: u32,
    /// 恢复时是否发送通知
    /// Whether to send a notification on recovery
    pub notify_recovery: bool,
    /// 创建时刻的 Unix 毫秒时间戳
    /// Unix timestamp in milliseconds when the rule was created
    pub created_at_ms: u64,
    /// 最近更新时刻的 Unix 毫秒时间戳
    /// Unix timestamp in milliseconds when the rule was last updated
    pub updated_at_ms: u64,
}

/// 单条告警规则在某个目标上的状态
/// Alert state of one rule on one target
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertState {
    /// 所属告警规则标识
    /// Owning alert rule identifier
    pub rule_id: String,
    /// 目标键，例如 `agent:<id>` 或 `service:<id>`
    /// Target key such as `agent:<id>` or `service:<id>`
    pub target_key: String,
    /// 当前是否处于告警触发状态
    /// Whether the alert is currently firing
    pub firing: bool,
    /// 最近一次触发告警的 Unix 毫秒时间戳
    /// Unix timestamp in milliseconds when the alert last fired
    pub last_triggered_at_ms: Option<u64>,
    /// 最近一次恢复正常的 Unix 毫秒时间戳
    /// Unix timestamp in milliseconds when the alert last recovered
    pub last_recovered_at_ms: Option<u64>,
    /// 最近一次评估时的值 JSON 字符串
    /// Last evaluated value as a JSON string
    pub last_value_json: Option<String>,
}

/// DDNS 配置
/// DDNS profile
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DdnsProfile {
    /// 配置唯一标识
    /// Unique profile identifier
    pub id: String,
    /// 展示名称
    /// Display name
    pub name: String,
    /// 解析服务提供方，例如 webhook、cloudflare、tencentcloud 或 he
    /// DNS provider such as webhook, cloudflare, tencentcloud or he
    pub provider: String,
    /// 是否更新 IPv4 的 A 记录
    /// Whether to update the IPv4 A record
    pub enable_ipv4: bool,
    /// 是否更新 IPv6 的 AAAA 记录
    /// Whether to update the IPv6 AAAA record
    pub enable_ipv6: bool,
    /// 单次期望状态允许的最大更新尝试次数
    /// Maximum update attempts allowed for one desired state
    pub max_retries: u32,
    /// 需要更新的域名列表
    /// Domains to update
    pub domains: Vec<String>,
    /// 第一个凭据字段，例如 SecretId
    /// First credential field, such as SecretId
    pub access_id: String,
    /// 第二个凭据字段，例如 API Token 或 SecretKey
    /// Second credential field, such as an API token or SecretKey
    pub access_secret: String,
    /// Webhook 请求地址
    /// Webhook request URL
    pub webhook_url: String,
    /// Webhook 请求方法编号，1 到 5 依次为 GET、POST、PATCH、DELETE、PUT
    /// Webhook method number, 1 to 5 meaning GET, POST, PATCH, DELETE and PUT
    pub webhook_method: u8,
    /// Webhook 请求体类型编号，1 为 JSON，2 为表单
    /// Webhook body type number, 1 for JSON and 2 for form
    pub webhook_request_type: u8,
    /// Webhook 请求体模板
    /// Webhook request body template
    pub webhook_request_body: String,
    /// Webhook 请求头 JSON 模板
    /// Webhook header JSON template
    pub webhook_headers: String,
    /// IPv4 地址来源，egress 使用上报出口地址，interface 使用指定网卡地址
    /// IPv4 address source: egress uses the reported egress address and interface uses a named NIC address
    pub ipv4_source: String,
    /// IPv4 指定网卡名称，来源为 interface 时生效
    /// Named IPv4 interface used when ipv4_source is interface
    pub ipv4_interface: String,
    /// IPv4 匹配规则，@1 表示第 1 个地址，也可使用正则表达式，为空时使用第 1 个地址
    /// IPv4 match rule: @1 selects the first address, a regular expression matches an address, and empty uses the first address
    pub ipv4_match: String,
    /// IPv6 地址来源，egress 使用上报出口地址，interface 使用指定网卡地址
    /// IPv6 address source: egress uses the reported egress address and interface uses a named NIC address
    pub ipv6_source: String,
    /// IPv6 指定网卡名称，来源为 interface 时生效
    /// Named IPv6 interface used when ipv6_source is interface
    pub ipv6_interface: String,
    /// IPv6 匹配规则，@1 表示第 1 个地址，也可使用正则表达式，为空时使用第 1 个地址
    /// IPv6 match rule: @1 selects the first address, a regular expression matches an address, and empty uses the first address
    pub ipv6_match: String,
    /// 更新成功时发送到的通知组标识，为空表示不发送
    /// Notification group identifier for successful updates; empty disables the notification
    pub notify_success_group_id: String,
    /// 更新失败时发送到的通知组标识，为空表示不发送
    /// Notification group identifier for failed updates; empty disables the notification
    pub notify_failure_group_id: String,
    /// 创建时刻的 Unix 毫秒时间戳
    /// Unix timestamp in milliseconds when the profile was created
    pub created_ms: u64,
    /// 最近更新时刻的 Unix 毫秒时间戳
    /// Unix timestamp in milliseconds when the profile was last updated
    pub updated_ms: u64,
}

/// 按 DSN scheme 创建 Store 的驱动
/// Driver that creates a Store for one DSN scheme
pub trait Driver: Send + Sync {
    /// 该驱动负责的 scheme 名称
    /// Scheme name handled by this driver
    fn scheme(&self) -> &'static str;

    /// 解析 DSN 并打开存储
    /// Parse a DSN and open the storage
    fn open(&self, dsn: &str) -> Result<Arc<dyn Store>>;
}
