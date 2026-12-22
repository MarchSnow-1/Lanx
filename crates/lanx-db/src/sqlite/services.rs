//! 服务监控目标与探测结果
//! Service monitoring targets and probe results

use rusqlite::{Connection, Row, params};

use crate::error::{DbError, Result};
use crate::sqlite::schema;
use crate::store::{ServiceResultBucket, ServiceResultRow, ServiceTarget};

/// 按 id 升序列出全部服务目标
/// List all service targets in ascending id order
pub(super) fn list_targets(connection: &Connection) -> Result<Vec<ServiceTarget>> {
    let mut statement = connection.prepare_cached(schema::LIST_SERVICE_TARGETS)?;
    let mut rows = statement.query([])?;
    let mut targets = Vec::new();
    while let Some(row) = rows.next()? {
        targets.push(read_target(row)?);
    }
    Ok(targets)
}

/// 写入或更新一个服务目标，已存在时保留创建时间
/// Insert or update one service target, keeping the creation time when it exists
pub(super) fn upsert_target(connection: &Connection, target: &ServiceTarget) -> Result<()> {
    let created_ms = super::to_i64(target.created_ms, "created_ms")?;
    let updated_ms = super::to_i64(target.updated_ms, "updated_ms")?;
    let enabled = if target.enabled { 1_i64 } else { 0 };
    let groups_json = serde_json::to_string(&target.groups)?;
    let agents_json = serde_json::to_string(&target.agents)?;
    let mut statement = connection.prepare_cached(schema::UPSERT_SERVICE_TARGET)?;
    statement.execute(params![
        target.id,
        target.name,
        target.kind,
        target.target,
        i64::from(target.interval_seconds),
        i64::from(target.timeout_ms),
        enabled,
        groups_json,
        agents_json,
        created_ms,
        updated_ms,
    ])?;
    Ok(())
}

/// 删除一个服务目标，返回是否删除了行
/// Delete one service target, returning whether a row was removed
pub(super) fn delete_target(connection: &Connection, id: &str) -> Result<bool> {
    let mut statement = connection.prepare_cached(schema::DELETE_SERVICE_TARGET)?;
    Ok(statement.execute([id])? > 0)
}

/// 在一个事务内保存一批服务结果，归属取认证后的 agent_id
/// Save a batch of service results in one transaction, using the authenticated agent_id as owner
pub(super) fn save_results(
    connection: &mut Connection,
    agent_id: &str,
    results: &[ServiceResultRow],
) -> Result<()> {
    if results.is_empty() {
        return Ok(());
    }
    let transaction = connection.transaction()?;
    save_results_in_tx(&transaction, agent_id, results)?;
    transaction.commit()?;
    Ok(())
}

/// 在调用方事务内批量写入服务探测结果，供单事务批量入库复用
/// Persist a batch of service probe results inside the caller's transaction, reused by single-transaction ingestion
pub(super) fn save_results_in_tx(
    connection: &Connection,
    agent_id: &str,
    results: &[ServiceResultRow],
) -> Result<()> {
    if results.is_empty() {
        return Ok(());
    }
    let received_ms = super::to_i64(super::current_time_ms(), "received_ms")?;
    let mut statement = connection.prepare_cached(schema::INSERT_SERVICE_RESULT)?;
    for result in results {
        let latency_ms = match result.latency_ms {
            Some(value) => Some(super::to_i64(value, "latency_ms")?),
            None => None,
        };
        let checked_ms = super::to_i64(result.checked_ms, "checked_ms")?;
        let ok = if result.ok { 1_i64 } else { 0 };
        statement.execute(params![
            result.service_id,
            agent_id,
            ok,
            latency_ms,
            checked_ms,
            received_ms,
        ])?;
    }
    Ok(())
}

/// 读取不早于给定探测时间的结果，最新在前
/// Read results not older than the given probe time, newest first
pub(super) fn results_since(
    connection: &Connection,
    since_ms: u64,
    limit: usize,
) -> Result<Vec<ServiceResultRow>> {
    let limit_value = i64::try_from(limit).unwrap_or(i64::MAX);
    if limit_value == 0 {
        return Ok(Vec::new());
    }
    let since_value = i64::try_from(since_ms).unwrap_or(i64::MAX);
    let mut statement = connection.prepare_cached(schema::SELECT_SERVICE_RESULTS_SINCE)?;
    let mut rows = statement.query(params![since_value, limit_value])?;
    let mut results = Vec::new();
    while let Some(row) = rows.next()? {
        let ok: i64 = row.get(2)?;
        let latency_ms: Option<i64> = row.get(3)?;
        let latency_ms = match latency_ms {
            Some(value) => Some(super::to_u64(value, "service_results.latency_ms")?),
            None => None,
        };
        results.push(ServiceResultRow {
            service_id: row.get(0)?,
            agent_id: row.get(1)?,
            ok: ok != 0,
            latency_ms,
            checked_ms: super::to_u64(row.get(4)?, "service_results.checked_ms")?,
        });
    }
    Ok(results)
}

/// 按 agent 与时间桶聚合服务探测结果
/// Aggregate service probe results per agent and time bucket
pub(super) fn result_buckets_for_agent(
    connection: &Connection,
    agent_id: &str,
    since_ms: u64,
    bucket_ms: u64,
) -> Result<Vec<ServiceResultBucket>> {
    if bucket_ms == 0 {
        return Ok(Vec::new());
    }
    let since_value = super::to_i64(since_ms, "since_ms")?;
    let bucket_value = super::to_i64(bucket_ms, "bucket_ms")?;
    let mut statement =
        connection.prepare_cached(schema::SELECT_SERVICE_RESULT_BUCKETS_FOR_AGENT)?;
    let mut rows = statement.query(params![agent_id, since_value, bucket_value])?;
    let mut results = Vec::new();
    while let Some(row) = rows.next()? {
        results.push(ServiceResultBucket {
            service_id: row.get(0)?,
            agent_id: row.get(1)?,
            bucket_ms: super::to_u64(row.get(2)?, "service_results.bucket_ms")?,
            up: super::to_u64(row.get(3)?, "service_results.up")?,
            down: super::to_u64(row.get(4)?, "service_results.down")?,
            latency_sum: super::to_u64(row.get(5)?, "service_results.latency_sum")?,
            latency_count: super::to_u64(row.get(6)?, "service_results.latency_count")?,
        });
    }
    Ok(results)
}

/// 按接收时间清理服务结果，返回删除行数
/// Prune service results by receipt time, returning the deleted row count
pub(super) fn prune_results(connection: &Connection, before_ms: u64) -> Result<u64> {
    let before_value = i64::try_from(before_ms).unwrap_or(i64::MAX);
    let mut statement = connection.prepare_cached(schema::PRUNE_SERVICE_RESULTS)?;
    let deleted = statement.execute([before_value])?;
    Ok(u64::try_from(deleted).unwrap_or(u64::MAX))
}

/// 手动清除探测目标历史，返回删除行数
/// Manually clear probe target history, returning the deleted row count
pub(super) fn clear_results(connection: &Connection, service_id: Option<&str>) -> Result<u64> {
    let deleted = match service_id {
        Some(id) => {
            let mut statement =
                connection.prepare_cached(schema::DELETE_SERVICE_RESULTS_BY_TARGET)?;
            statement.execute([id])?
        }
        None => {
            let mut statement = connection.prepare_cached(schema::DELETE_ALL_SERVICE_RESULTS)?;
            statement.execute([])?
        }
    };
    Ok(u64::try_from(deleted).unwrap_or(u64::MAX))
}

/// 从查询行读取一个服务目标并校验整数范围
/// Read one service target from a query row and check the integer ranges
fn read_target(row: &Row<'_>) -> Result<ServiceTarget> {
    let interval_seconds: i64 = row.get(4)?;
    let timeout_ms: i64 = row.get(5)?;
    let enabled: i64 = row.get(6)?;
    let groups_json: String = row.get(7)?;
    let agents_json: String = row.get(8)?;
    let created_ms: i64 = row.get(9)?;
    let updated_ms: i64 = row.get(10)?;
    let groups: Vec<String> =
        serde_json::from_str(&groups_json).map_err(|_| DbError::CorruptData {
            context: "service_targets.groups_json",
        })?;
    let agents: Vec<String> =
        serde_json::from_str(&agents_json).map_err(|_| DbError::CorruptData {
            context: "service_targets.agents_json",
        })?;
    Ok(ServiceTarget {
        id: row.get(0)?,
        name: row.get(1)?,
        kind: row.get(2)?,
        target: row.get(3)?,
        interval_seconds: u32::try_from(interval_seconds).map_err(|_| DbError::CorruptData {
            context: "service_targets.interval_seconds",
        })?,
        timeout_ms: u32::try_from(timeout_ms).map_err(|_| DbError::CorruptData {
            context: "service_targets.timeout_ms",
        })?,
        enabled: enabled != 0,
        groups,
        agents,
        created_ms: super::to_u64(created_ms, "service_targets.created_ms")?,
        updated_ms: super::to_u64(updated_ms, "service_targets.updated_ms")?,
    })
}
