//! 服务目标、动作修订号与下发动作的共享逻辑
//! 修订号保存在设置表中，任何服务目标变更后递增，agent 用它与本地动作列表对齐
//!
//! Shared logic for service targets, the action revision and delivered actions
//! The revision lives in the settings table and increases after any service target change so agents can align their local action list

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use lanx_db::{DbError, ServiceTarget, Store};
use lanx_proto::{MAX_SERVICE_ACTIONS, ServiceAction};

/// 保存服务动作修订号的设置键
/// Settings key holding the service action revision
pub const ACTIONS_REVISION_KEY: &str = "service_actions_revision";

/// 上报热路径复用服务目标与修订号快照的内存缓存有效期
/// Cache TTL for service targets and action revision snapshots on the report hot path
const SERVICE_SNAPSHOT_TTL: Duration = Duration::from_secs(2);

struct CachedServiceSnapshot {
    expires_at: Instant,
    revision: u64,
    targets: Arc<[ServiceTarget]>,
}

/// 进程级轻量缓存，避免高并发上报反复读取 service_targets 与修订号
/// Lightweight process-wide cache avoiding repeated reads of service_targets and revision on concurrent reports
#[derive(Default)]
pub struct ServiceSnapshotCache {
    inner: RwLock<Option<CachedServiceSnapshot>>,
}

impl ServiceSnapshotCache {
    pub fn new() -> Self {
        Self::default()
    }

    fn load(&self, store: &dyn Store) -> Result<(u64, Arc<[ServiceTarget]>), DbError> {
        let now = Instant::now();
        if let Some(cached) = self
            .inner
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .filter(|entry| now < entry.expires_at)
        {
            return Ok((cached.revision, Arc::clone(&cached.targets)));
        }
        let revision = actions_revision(store)?;
        let targets: Arc<[ServiceTarget]> = store.list_service_targets()?.into();
        *self
            .inner
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(CachedServiceSnapshot {
            expires_at: now + SERVICE_SNAPSHOT_TTL,
            revision,
            targets: Arc::clone(&targets),
        });
        Ok((revision, targets))
    }
}

/// 读取当前服务动作修订号，缺失或无法解析时按 0 处理
/// Read the current service action revision, treating a missing or unparsable value as 0
pub fn actions_revision(store: &dyn Store) -> Result<u64, DbError> {
    match store.setting(ACTIONS_REVISION_KEY)? {
        Some(value) => Ok(value.parse::<u64>().unwrap_or(0)),
        None => Ok(0),
    }
}

/// 在进程内锁的保护下递增修订号并写回设置表
/// Increase the revision under an in-process lock and write it back to the settings table
pub fn bump_actions_revision(
    store: &dyn Store,
    lock: &Mutex<()>,
    now_ms: u64,
) -> Result<u64, DbError> {
    let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let next = actions_revision(store)?.saturating_add(1);
    let mut settings = BTreeMap::new();
    settings.insert(ACTIONS_REVISION_KEY.to_owned(), next.to_string());
    store.set_settings(&settings, now_ms)?;
    Ok(next)
}

/// 读取当前启用的服务动作与修订号，动作按 id 升序
/// Read the currently enabled service actions and the revision, with actions sorted by id ascending
pub fn current_actions(store: &dyn Store) -> Result<(Vec<ServiceAction>, u64), DbError> {
    let revision = actions_revision(store)?;
    let targets = store.list_service_targets()?;
    let mut actions: Vec<ServiceAction> = targets
        .into_iter()
        .filter(|target| target.enabled)
        .map(action_from_target)
        .filter(|action| action.validate().is_ok())
        .take(MAX_SERVICE_ACTIONS)
        .collect();
    actions.sort_by(|left, right| left.id.cmp(&right.id));
    Ok((actions, revision))
}

/// 上报确认所需的动作、修订号与单次查询复用的元数据结果
/// Actions, revision and metadata reused across a single report handling pass
pub struct AgentReportContext {
    pub actions: Vec<ServiceAction>,
    pub actions_revision: u64,
    pub report_interval_seconds: Option<u64>,
    pub enabled_service_ids: Vec<String>,
}

/// 一次查询同时取得某 agent 适用的动作、修订号、上报间隔与启用服务 id 集合，优先复用内存快照避免重复读锁
/// Load applicable actions, revision, report interval and enabled service ids for one agent, reusing the cached snapshot to cut read lock contention
pub fn load_agent_report_context_cached(
    store: &dyn Store,
    agent_id: &str,
    cache: &ServiceSnapshotCache,
) -> Result<AgentReportContext, DbError> {
    let (revision, targets) = cache.load(store)?;
    let metadata = store.agent_metadata(agent_id)?;
    let (group, report_interval_seconds) = metadata
        .as_ref()
        .map(|entry| (entry.group_name.as_deref(), entry.report_interval_seconds))
        .unwrap_or((None, None));
    let mut actions = Vec::new();
    let mut enabled_service_ids = Vec::new();
    for target in targets.iter() {
        if !target.enabled || !service_applies(target, agent_id, group) {
            continue;
        }
        enabled_service_ids.push(target.id.clone());
        if actions.len() < MAX_SERVICE_ACTIONS {
            let action = action_from_target(target.clone());
            if action.validate().is_ok() {
                actions.push(action);
            }
        }
    }
    actions.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(AgentReportContext {
        actions,
        actions_revision: revision,
        report_interval_seconds,
        enabled_service_ids,
    })
}

/// 一次查询同时取得某 agent 适用的动作、修订号、上报间隔与启用服务 id 集合，避免重复全表扫描
/// Load applicable actions, revision, report interval and enabled service ids for one agent in one pass to avoid repeated full table scans
pub fn load_agent_report_context(
    store: &dyn Store,
    agent_id: &str,
) -> Result<AgentReportContext, DbError> {
    let revision = actions_revision(store)?;
    let metadata = store.agent_metadata(agent_id)?;
    let (group, report_interval_seconds) = metadata
        .as_ref()
        .map(|entry| (entry.group_name.as_deref(), entry.report_interval_seconds))
        .unwrap_or((None, None));
    let targets = store.list_service_targets()?;
    let mut actions = Vec::new();
    let mut enabled_service_ids = Vec::new();
    for target in targets {
        if !target.enabled || !service_applies(&target, agent_id, group) {
            continue;
        }
        enabled_service_ids.push(target.id.clone());
        if actions.len() < MAX_SERVICE_ACTIONS {
            let action = action_from_target(target);
            if action.validate().is_ok() {
                actions.push(action);
            }
        }
    }
    actions.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(AgentReportContext {
        actions,
        actions_revision: revision,
        report_interval_seconds,
        enabled_service_ids,
    })
}

/// 读取某个 agent 当前适用的启用动作与修订号，覆盖范围为空的按全部 agent 处理
/// Read the enabled actions and revision that apply to one agent, treating empty coverage as all agents
pub fn current_actions_for_agent(
    store: &dyn Store,
    agent_id: &str,
) -> Result<(Vec<ServiceAction>, u64), DbError> {
    let ctx = load_agent_report_context(store, agent_id)?;
    Ok((ctx.actions, ctx.actions_revision))
}

/// 判断服务目标是否覆盖某个 agent：空覆盖表示全部，否则按 agent 标识或所属分组匹配
/// Check whether a service target covers an agent: empty coverage means all, otherwise match by agent id or its group
pub fn service_applies(target: &ServiceTarget, agent_id: &str, group_name: Option<&str>) -> bool {
    if target.agents.is_empty() && target.groups.is_empty() {
        return true;
    }
    if target.agents.iter().any(|id| id == agent_id) {
        return true;
    }
    match group_name {
        Some(group) if !group.is_empty() => target.groups.iter().any(|name| name == group),
        _ => false,
    }
}

fn action_from_target(target: ServiceTarget) -> ServiceAction {
    ServiceAction {
        id: target.id,
        name: target.name,
        kind: target.kind,
        target: target.target,
        interval_seconds: target.interval_seconds,
        timeout_ms: target.timeout_ms,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::{
        ACTIONS_REVISION_KEY, actions_revision, bump_actions_revision, current_actions,
        current_actions_for_agent, service_applies,
    };

    fn memory_store() -> Arc<dyn lanx_db::Store> {
        let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
        store.migrate().expect("migrate the in-memory store");
        store
    }

    #[test]
    fn revision_starts_at_zero_and_increases_under_the_lock() {
        let store = memory_store();
        let lock = Mutex::new(());
        assert_eq!(
            actions_revision(store.as_ref()).expect("initial revision"),
            0
        );
        assert_eq!(
            bump_actions_revision(store.as_ref(), &lock, 1_000).expect("first bump"),
            1
        );
        assert_eq!(
            bump_actions_revision(store.as_ref(), &lock, 2_000).expect("second bump"),
            2
        );
        assert_eq!(
            store
                .setting(ACTIONS_REVISION_KEY)
                .expect("stored revision")
                .as_deref(),
            Some("2")
        );
    }

    #[test]
    fn current_actions_keep_only_enabled_targets_sorted_by_id() {
        let store = memory_store();
        for (id, enabled) in [("svc-b", false), ("svc-c", true), ("svc-a", true)] {
            store
                .upsert_service_target(&lanx_db::ServiceTarget {
                    id: id.to_owned(),
                    name: "Example".to_owned(),
                    kind: "tcp".to_owned(),
                    target: "example.com:443".to_owned(),
                    interval_seconds: 60,
                    timeout_ms: 3000,
                    enabled,
                    groups: Vec::new(),
                    agents: Vec::new(),
                    created_ms: 1_000,
                    updated_ms: 1_000,
                })
                .expect("store the example target");
        }
        let (actions, revision) = current_actions(store.as_ref()).expect("current actions");
        assert_eq!(revision, 0);
        assert_eq!(
            actions
                .iter()
                .map(|action| action.id.as_str())
                .collect::<Vec<_>>(),
            vec!["svc-a", "svc-c"]
        );
    }

    fn target(id: &str, groups: &[&str], agents: &[&str]) -> lanx_db::ServiceTarget {
        lanx_db::ServiceTarget {
            id: id.to_owned(),
            name: "Example".to_owned(),
            kind: "tcp".to_owned(),
            target: "example.com:443".to_owned(),
            interval_seconds: 60,
            timeout_ms: 3000,
            enabled: true,
            groups: groups.iter().map(|group| (*group).to_owned()).collect(),
            agents: agents.iter().map(|agent| (*agent).to_owned()).collect(),
            created_ms: 1_000,
            updated_ms: 1_000,
        }
    }

    #[test]
    fn coverage_matches_all_agents_or_listed_agents_and_groups() {
        let all = target("svc-all", &[], &[]);
        assert!(service_applies(&all, "example-agent", None));
        assert!(service_applies(
            &all,
            "example-agent",
            Some("example-group")
        ));

        let listed = target("svc-listed", &[], &["example-agent"]);
        assert!(service_applies(&listed, "example-agent", None));
        assert!(!service_applies(&listed, "example-other", None));
        assert!(!service_applies(
            &listed,
            "example-other",
            Some("example-group")
        ));

        let grouped = target("svc-grouped", &["example-group"], &[]);
        assert!(service_applies(
            &grouped,
            "example-agent",
            Some("example-group")
        ));
        assert!(!service_applies(&grouped, "example-agent", None));
        assert!(!service_applies(&grouped, "example-agent", Some("")));
    }

    #[test]
    fn actions_for_agent_follow_coverage_and_keep_the_revision() {
        let store = memory_store();
        store
            .upsert_service_target(&target("svc-all", &[], &[]))
            .expect("store the all-agent target");
        store
            .upsert_service_target(&target("svc-listed", &[], &["example-agent"]))
            .expect("store the listed target");
        store
            .upsert_service_target(&target("svc-grouped", &["example-group"], &[]))
            .expect("store the grouped target");
        store
            .upsert_agent_metadata(
                "example-agent",
                &lanx_db::AgentMetadataInput {
                    group_name: Some("example-group".to_owned()),
                    ..lanx_db::AgentMetadataInput::default()
                },
            )
            .expect("store the example metadata");
        let lock = Mutex::new(());
        bump_actions_revision(store.as_ref(), &lock, 2_000).expect("bump revision");

        let (actions, revision) =
            current_actions_for_agent(store.as_ref(), "example-agent").expect("agent actions");
        assert_eq!(revision, 1);
        assert_eq!(
            actions
                .iter()
                .map(|action| action.id.as_str())
                .collect::<Vec<_>>(),
            vec!["svc-all", "svc-grouped", "svc-listed"]
        );
        let (other_actions, _) =
            current_actions_for_agent(store.as_ref(), "example-other").expect("agent actions");
        assert_eq!(
            other_actions
                .iter()
                .map(|action| action.id.as_str())
                .collect::<Vec<_>>(),
            vec!["svc-all"]
        );
    }
}
