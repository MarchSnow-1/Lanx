//! MySQL 存储驱动与 `Store` 实现（基于 `mysql::Pool` 连接池，纯 Rust、无 OpenSSL 依赖）
//! MySQL storage driver and `Store` implementation (backed by `mysql::Pool`, pure Rust, no OpenSSL dependency)

mod schema;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lanx_proto::AgentReport;
use mysql::prelude::Queryable;
use mysql::{
    Opts, OptsBuilder, Params, Pool, PoolConstraints, PoolOpts, PooledConn, TxOpts, Value, params,
};

use crate::MAX_REPORT_JSON_BYTES;
use crate::dsn::parse_dsn;
use crate::error::{DbError, Result};
use crate::store::{
    AgentCredentialMeta, AgentMetadata, AgentMetadataInput, AgentSummary, AlertRule, AlertState,
    DdnsProfile, Driver, NotificationChannel, NotificationGroup, OnlineDay, OnlineHistoryData,
    OnlinePeriod, ServiceResultBucket, ServiceResultRow, ServiceTarget, Store, TrafficDay,
};

type AgentRow = (String, String, String, String, String, i64, i64, String);
type ServiceTargetRow = (
    String,
    String,
    String,
    String,
    i64,
    i64,
    i64,
    String,
    String,
    i64,
    i64,
);
type AlertStateRow = (
    String,
    String,
    i64,
    Option<i64>,
    Option<i64>,
    Option<String>,
);

const DAY_MS: u64 = 86_400_000;
const MYSQL_POOL_MIN: usize = 2;
const MYSQL_POOL_MAX: usize = 32;

/// MySQL 驱动，处理 `mysql://...` DSN
/// MySQL driver handling `mysql://...` DSNs
#[derive(Debug, Default, Clone, Copy)]
pub struct MysqlDriver;

impl Driver for MysqlDriver {
    fn scheme(&self) -> &'static str {
        "mysql"
    }

    fn open(&self, dsn: &str) -> Result<Arc<dyn Store>> {
        let parsed = parse_dsn(dsn)?;
        if !parsed.scheme.eq_ignore_ascii_case("mysql") {
            return Err(DbError::InvalidDsn {
                reason: "expected a `mysql://` DSN",
            });
        }
        let opts = Opts::from_url(dsn).map_err(|_| DbError::InvalidDsn {
            reason: "invalid mysql connection URL",
        })?;
        // 限制最小/最大连接数，降低空闲内存占用并保持突发并发能力
        // Bound min/max pooled connections to cut idle memory while preserving burst concurrency
        let constraints =
            PoolConstraints::new(MYSQL_POOL_MIN, MYSQL_POOL_MAX).ok_or(DbError::InvalidDsn {
                reason: "invalid mysql pool constraints",
            })?;
        let pool_opts = PoolOpts::default().with_constraints(constraints);
        let builder = OptsBuilder::from_opts(opts)
            .prefer_socket(false)
            .pool_opts(pool_opts);
        let pool = Pool::new(builder)?;
        let store = MysqlStore { pool };
        store.migrate()?;
        Ok(Arc::new(store))
    }
}

/// 基于连接池的 MySQL `Store` 实现
/// Connection-pooled MySQL `Store` implementation
pub struct MysqlStore {
    pool: Pool,
}

impl fmt::Debug for MysqlStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MysqlStore").finish_non_exhaustive()
    }
}

impl MysqlStore {
    fn conn(&self) -> Result<PooledConn> {
        Ok(self.pool.get_conn()?)
    }
}

impl Store for MysqlStore {
    fn migrate(&self) -> Result<()> {
        let mut conn = self.conn()?;
        for stmt in schema::INITIAL_STATEMENTS {
            conn.query_drop(*stmt)?;
        }
        let version: Option<i64> =
            conn.query_first("SELECT version FROM schema_meta WHERE id = 1")?;
        match version {
            Some(found) if found > schema::SCHEMA_VERSION => {
                return Err(DbError::SchemaTooNew {
                    found,
                    supported: schema::SCHEMA_VERSION,
                });
            }
            Some(found) if found < schema::SCHEMA_VERSION => {
                conn.exec_drop(
                    "UPDATE schema_meta SET version = :v WHERE id = 1",
                    params! { "v" => schema::SCHEMA_VERSION },
                )?;
            }
            Some(_) => {}
            None => {
                conn.exec_drop(
                    "INSERT INTO schema_meta (id, version) VALUES (1, :v)",
                    params! { "v" => schema::SCHEMA_VERSION },
                )?;
            }
        }
        Ok(())
    }

    fn save_report(&self, report: &AgentReport, received_ms: u64) -> Result<()> {
        self.ingest_report_inner(report, received_ms, None, &[], None)
    }

    fn ingest_report(
        &self,
        report: &AgentReport,
        received_ms: u64,
        online_window_ms: u64,
        service_results: &[ServiceResultRow],
        prune_reports: Option<(usize, usize)>,
    ) -> Result<()> {
        self.ingest_report_inner(
            report,
            received_ms,
            Some(online_window_ms),
            service_results,
            prune_reports,
        )
    }

    fn list_agents(&self) -> Result<Vec<AgentSummary>> {
        let mut conn = self.conn()?;
        let rows: Vec<AgentRow> = conn.query(
            "SELECT agent_id, hostname, os, arch, agent_version, first_seen_ms, last_seen_ms, latest_report_json
             FROM agents ORDER BY last_seen_ms DESC, agent_id ASC",
        )?;
        let mut out = Vec::with_capacity(rows.len());
        for (agent_id, hostname, os, arch, agent_version, first_seen, last_seen, json) in rows {
            let latest = serde_json::from_str::<AgentReport>(&json).ok();
            out.push(AgentSummary {
                agent_id,
                hostname,
                os,
                arch,
                agent_version,
                first_seen_ms: to_u64(first_seen, "agents.first_seen_ms")?,
                last_seen_ms: to_u64(last_seen, "agents.last_seen_ms")?,
                latest,
            });
        }
        Ok(out)
    }

    fn find_agent(&self, agent_id: &str) -> Result<Option<AgentSummary>> {
        let mut conn = self.conn()?;
        let row: Option<AgentRow> = conn.exec_first(
                "SELECT agent_id, hostname, os, arch, agent_version, first_seen_ms, last_seen_ms, latest_report_json
                 FROM agents WHERE agent_id = :id",
                params! { "id" => agent_id },
            )?;
        match row {
            Some((agent_id, hostname, os, arch, agent_version, first_seen, last_seen, json)) => {
                let latest = serde_json::from_str::<AgentReport>(&json).ok();
                Ok(Some(AgentSummary {
                    agent_id,
                    hostname,
                    os,
                    arch,
                    agent_version,
                    first_seen_ms: to_u64(first_seen, "agents.first_seen_ms")?,
                    last_seen_ms: to_u64(last_seen, "agents.last_seen_ms")?,
                    latest,
                }))
            }
            None => Ok(None),
        }
    }

    fn latest_report(&self, agent_id: &str) -> Result<Option<AgentReport>> {
        let mut conn = self.conn()?;
        let json: Option<String> = conn.exec_first(
            "SELECT latest_report_json FROM agents WHERE agent_id = :id",
            params! { "id" => agent_id },
        )?;
        match json {
            Some(text) => {
                let report = serde_json::from_str::<AgentReport>(&text).map_err(|_| {
                    DbError::CorruptData {
                        context: "agents.latest_report_json",
                    }
                })?;
                Ok(Some(report))
            }
            None => Ok(None),
        }
    }

    fn report_history(&self, agent_id: &str, limit: usize) -> Result<Vec<AgentReport>> {
        let limit = limit.min(crate::MAX_HISTORY_LIMIT);
        if limit == 0 {
            return Ok(Vec::new());
        }
        let mut conn = self.conn()?;
        let rows: Vec<String> = conn.exec(
            "SELECT report_json FROM reports WHERE agent_id = :id ORDER BY id DESC LIMIT :lim",
            params! { "id" => agent_id, "lim" => limit },
        )?;
        let mut out = Vec::with_capacity(rows.len());
        for text in rows {
            let report =
                serde_json::from_str::<AgentReport>(&text).map_err(|_| DbError::CorruptData {
                    context: "reports.report_json",
                })?;
            out.push(report);
        }
        Ok(out)
    }

    fn report_history_bounded(
        &self,
        agent_id: &str,
        limit: usize,
        max_bytes: usize,
    ) -> Result<Vec<AgentReport>> {
        let limit = limit.min(crate::MAX_HISTORY_LIMIT);
        if limit == 0 || max_bytes < 2 {
            return Ok(Vec::new());
        }
        let mut conn = self.conn()?;
        let rows: Vec<String> = conn.exec(
            "SELECT report_json FROM reports WHERE agent_id = :id ORDER BY id DESC LIMIT :lim",
            params! { "id" => agent_id, "lim" => limit },
        )?;
        let mut out = Vec::new();
        let mut used = 2_usize; // "[]"
        for text in rows {
            let sep = usize::from(!out.is_empty());
            let next = used.saturating_add(sep).saturating_add(text.len());
            if next > max_bytes {
                break;
            }
            let report =
                serde_json::from_str::<AgentReport>(&text).map_err(|_| DbError::CorruptData {
                    context: "reports.report_json",
                })?;
            used = next;
            out.push(report);
        }
        Ok(out)
    }

    fn prune_agent_reports(&self, agent_id: &str, keep: usize) -> Result<u64> {
        let mut conn = self.conn()?;
        prune_reports_exec(&mut conn, agent_id, keep)
    }

    fn prune_agent_reports_to_bytes(&self, agent_id: &str, max_bytes: usize) -> Result<u64> {
        let mut conn = self.conn()?;
        prune_reports_bytes_exec(&mut conn, agent_id, max_bytes)
    }

    fn prune_reports_before(&self, before_ms: u64) -> Result<u64> {
        let mut conn = self.conn()?;
        let before = i64::try_from(before_ms).unwrap_or(i64::MAX);
        let result = conn.exec_iter(
            "DELETE FROM reports WHERE received_ms < :before",
            params! { "before" => before },
        )?;
        Ok(result.affected_rows())
    }

    fn clear_reports(&self, agent_id: Option<&str>) -> Result<u64> {
        let mut conn = self.conn()?;
        let affected = match agent_id {
            Some(id) => conn
                .exec_iter(
                    "DELETE FROM reports WHERE agent_id = :id",
                    params! { "id" => id },
                )?
                .affected_rows(),
            None => conn.exec_iter("DELETE FROM reports", ())?.affected_rows(),
        };
        Ok(affected)
    }

    fn traffic_daily(
        &self,
        agent_id: &str,
        from_day: &str,
        to_day: &str,
        interface: Option<&str>,
    ) -> Result<Vec<TrafficDay>> {
        let mut conn = self.conn()?;
        let rows: Vec<(String, i64, i64)> = match interface {
            Some(iface) => conn.exec(
                "SELECT day, rx_bytes, tx_bytes FROM traffic_daily
                 WHERE agent_id = :id AND day >= :from_d AND day <= :to_d AND interface = :iface
                 ORDER BY day ASC, interface ASC",
                params! { "id" => agent_id, "from_d" => from_day, "to_d" => to_day, "iface" => iface },
            )?,
            None => conn.exec(
                "SELECT day, rx_bytes, tx_bytes FROM traffic_daily
                 WHERE agent_id = :id AND day >= :from_d AND day <= :to_d
                 ORDER BY day ASC, interface ASC",
                params! { "id" => agent_id, "from_d" => from_day, "to_d" => to_day },
            )?,
        };
        let mut days: Vec<TrafficDay> = Vec::new();
        for (day, rx, tx) in rows {
            let rx_bytes = to_u64(rx, "traffic_daily.rx_bytes")?;
            let tx_bytes = to_u64(tx, "traffic_daily.tx_bytes")?;
            match days.last_mut() {
                Some(entry) if entry.day == day => {
                    entry.rx_bytes = entry.rx_bytes.saturating_add(rx_bytes);
                    entry.tx_bytes = entry.tx_bytes.saturating_add(tx_bytes);
                }
                _ => days.push(TrafficDay {
                    day,
                    rx_bytes,
                    tx_bytes,
                }),
            }
        }
        Ok(days)
    }

    fn prune_traffic_before(&self, before_day: &str) -> Result<u64> {
        let mut conn = self.conn()?;
        let res = conn.exec_iter(
            "DELETE FROM traffic_daily WHERE day < :day",
            params! { "day" => before_day },
        )?;
        Ok(res.affected_rows())
    }

    fn agent_credential_digest(&self, agent_id: &str) -> Result<Option<[u8; 32]>> {
        let mut conn = self.conn()?;
        let raw: Option<Vec<u8>> = conn.exec_first(
            "SELECT token_digest FROM agent_credentials WHERE agent_id = :id",
            params! { "id" => agent_id },
        )?;
        match raw {
            Some(bytes) => {
                let digest = bytes.try_into().map_err(|_| DbError::CorruptData {
                    context: "agent_credentials.token_digest",
                })?;
                Ok(Some(digest))
            }
            None => Ok(None),
        }
    }

    fn upsert_agent_credential(
        &self,
        agent_id: &str,
        digest: &[u8; 32],
        now_ms: u64,
    ) -> Result<()> {
        let mut conn = self.conn()?;
        let now = to_i64(now_ms, "created_at_ms")?;
        conn.exec_drop(
            "INSERT INTO agent_credentials (agent_id, token_digest, created_at_ms, token)
             VALUES (:id, :digest, :ts, NULL)
             ON DUPLICATE KEY UPDATE token_digest = VALUES(token_digest), token = NULL",
            params! { "id" => agent_id, "digest" => digest.as_slice(), "ts" => now },
        )?;
        Ok(())
    }

    fn upsert_agent_credential_with_token(
        &self,
        agent_id: &str,
        digest: &[u8; 32],
        token: &str,
        created_ms: u64,
    ) -> Result<()> {
        let mut conn = self.conn()?;
        let created = to_i64(created_ms, "created_at_ms")?;
        conn.exec_drop(
            "INSERT INTO agent_credentials (agent_id, token_digest, created_at_ms, token)
             VALUES (:id, :digest, :ts, :token)
             ON DUPLICATE KEY UPDATE token_digest = VALUES(token_digest), token = VALUES(token)",
            params! { "id" => agent_id, "digest" => digest.as_slice(), "ts" => created, "token" => token },
        )?;
        Ok(())
    }

    fn agent_credential_token(&self, agent_id: &str) -> Result<Option<String>> {
        let mut conn = self.conn()?;
        let raw: Option<Option<String>> = conn.exec_first(
            "SELECT token FROM agent_credentials WHERE agent_id = :id",
            params! { "id" => agent_id },
        )?;
        Ok(raw.flatten())
    }

    fn list_agent_credentials(&self) -> Result<Vec<AgentCredentialMeta>> {
        let mut conn = self.conn()?;
        let rows: Vec<(String, i64)> = conn
            .query("SELECT agent_id, created_at_ms FROM agent_credentials ORDER BY agent_id ASC")?;
        let mut out = Vec::with_capacity(rows.len());
        for (agent_id, created) in rows {
            out.push(AgentCredentialMeta {
                agent_id,
                created_at_ms: to_u64(created, "agent_credentials.created_at_ms")?,
            });
        }
        Ok(out)
    }

    fn remove_agent_credential(&self, agent_id: &str) -> Result<bool> {
        let mut conn = self.conn()?;
        let n = conn
            .exec_iter(
                "DELETE FROM agent_credentials WHERE agent_id = :id",
                params! { "id" => agent_id },
            )?
            .affected_rows();
        Ok(n > 0)
    }

    fn delete_agent_data(&self, agent_id: &str) -> Result<bool> {
        let mut conn = self.conn()?;
        let mut tx = conn.start_transaction(TxOpts::default())?;
        let mut affected = 0_u64;
        for sql in [
            "DELETE FROM agent_credentials WHERE agent_id = :id",
            "DELETE FROM agent_metadata WHERE agent_id = :id",
            "DELETE FROM online_sessions WHERE agent_id = :id",
            "DELETE FROM service_results WHERE agent_id = :id",
            "DELETE FROM reports WHERE agent_id = :id",
            "DELETE FROM traffic_daily WHERE agent_id = :id",
            "DELETE FROM traffic_state WHERE agent_id = :id",
            "DELETE FROM agents WHERE agent_id = :id",
        ] {
            affected = affected.saturating_add(
                tx.exec_iter(sql, params! { "id" => agent_id })?
                    .affected_rows(),
            );
        }
        tx.commit()?;
        Ok(affected > 0)
    }

    fn record_online(&self, agent_id: &str, now_ms: u64, online_window_ms: u64) -> Result<()> {
        let mut conn = self.conn()?;
        let mut tx = conn.start_transaction(TxOpts::default())?;
        record_online_in_tx(&mut tx, agent_id, now_ms, online_window_ms)?;
        tx.commit()?;
        Ok(())
    }

    fn online_history(
        &self,
        agent_id: &str,
        from_ms: u64,
        to_ms: u64,
        now_ms: u64,
        online_window_ms: u64,
    ) -> Result<OnlineHistoryData> {
        if to_ms < from_ms {
            return Ok(OnlineHistoryData::default());
        }
        let mut conn = self.conn()?;
        let from_v = i64::try_from(from_ms).unwrap_or(i64::MAX);
        let to_v = i64::try_from(to_ms).unwrap_or(i64::MAX);
        let rows: Vec<(i64, Option<i64>, i64, i64)> = conn.exec(
            "SELECT started_ms, ended_ms, last_active_ms, ongoing FROM online_sessions
             WHERE agent_id = :id AND started_ms <= :to_v
               AND (ongoing <> 0 OR ended_ms >= :from_v)
             ORDER BY started_ms ASC, id ASC",
            params! { "id" => agent_id, "to_v" => to_v, "from_v" => from_v },
        )?;
        let mut periods = Vec::new();
        for (started, ended, last_active, ongoing) in rows {
            let started_ms = to_u64(started, "online_sessions.started_ms")?;
            let last_active_ms = to_u64(last_active, "online_sessions.last_active_ms")?;
            let (effective_end_ms, is_ongoing) = if ongoing != 0 {
                if now_ms.saturating_sub(last_active_ms) > online_window_ms {
                    (last_active_ms, false)
                } else {
                    (now_ms.max(last_active_ms), true)
                }
            } else {
                let ended_ms = to_u64(
                    ended.ok_or(DbError::CorruptData {
                        context: "online_sessions.ended_ms",
                    })?,
                    "online_sessions.ended_ms",
                )?;
                (ended_ms.max(last_active_ms), false)
            };
            let start_ms = started_ms.max(from_ms);
            let end_ms = effective_end_ms.min(to_ms);
            if end_ms < start_ms {
                continue;
            }
            periods.push(OnlinePeriod {
                start_ms,
                end_ms,
                ongoing: is_ongoing && end_ms >= now_ms,
            });
        }
        let mut merged: Vec<OnlinePeriod> = Vec::new();
        for p in periods {
            match merged.last_mut() {
                Some(last) if p.start_ms <= last.end_ms => {
                    last.end_ms = last.end_ms.max(p.end_ms);
                    last.ongoing |= p.ongoing;
                }
                _ => merged.push(p),
            }
        }
        let mut daily: BTreeMap<String, u64> = BTreeMap::new();
        for p in &merged {
            let mut cursor = p.start_ms;
            while cursor < p.end_ms {
                let day_start = cursor / DAY_MS * DAY_MS;
                let seg_end = p.end_ms.min(day_start.saturating_add(DAY_MS));
                let entry = daily.entry(utc_day_from_ms(cursor)).or_insert(0);
                *entry = entry.saturating_add(seg_end - cursor);
                cursor = seg_end;
            }
        }
        Ok(OnlineHistoryData {
            periods: merged,
            daily: daily
                .into_iter()
                .map(|(day, online_ms)| OnlineDay { day, online_ms })
                .collect(),
        })
    }

    fn prune_online_before(&self, before_ms: u64) -> Result<u64> {
        let mut conn = self.conn()?;
        let before = i64::try_from(before_ms).unwrap_or(i64::MAX);
        let n = conn
            .exec_iter(
                "DELETE FROM online_sessions WHERE ongoing = 0 AND ended_ms < :before",
                params! { "before" => before },
            )?
            .affected_rows();
        Ok(n)
    }

    fn record_server_shutdown(&self, ts_ms: u64) -> Result<()> {
        let mut conn = self.conn()?;
        let ts = to_i64(ts_ms, "server_downtime_periods.start_ms")?;
        conn.exec_drop(
            "INSERT INTO server_downtime_periods (start_ms, end_ms) VALUES (:ts, NULL)",
            params! { "ts" => ts },
        )?;
        Ok(())
    }

    fn record_server_startup(&self, ts_ms: u64) -> Result<()> {
        let mut conn = self.conn()?;
        let ts = to_i64(ts_ms, "server_downtime_periods.end_ms")?;
        conn.exec_drop(
            "UPDATE server_downtime_periods SET end_ms = :ts WHERE end_ms IS NULL",
            params! { "ts" => ts },
        )?;
        Ok(())
    }

    fn list_server_downtime_periods(&self, from_ms: u64, to_ms: u64) -> Result<Vec<(u64, u64)>> {
        if to_ms <= from_ms {
            return Ok(Vec::new());
        }
        let mut conn = self.conn()?;
        let from_v = i64::try_from(from_ms).unwrap_or(i64::MAX);
        let to_v = i64::try_from(to_ms).unwrap_or(i64::MAX);
        let rows: Vec<(i64, Option<i64>)> = conn.exec(
            "SELECT start_ms, end_ms FROM server_downtime_periods
             WHERE start_ms < :to_v AND (end_ms IS NULL OR end_ms > :from_v)
             ORDER BY start_ms ASC, id ASC",
            params! { "from_v" => from_v, "to_v" => to_v },
        )?;
        let mut periods: Vec<(u64, u64)> = Vec::new();
        for (raw_start, raw_end) in rows {
            let start_ms = to_u64(raw_start, "server_downtime_periods.start_ms")?;
            let end_ms = match raw_end {
                Some(v) => to_u64(v, "server_downtime_periods.end_ms")?,
                None => to_ms,
            };
            let cs = start_ms.max(from_ms);
            let ce = end_ms.min(to_ms);
            if ce <= cs {
                continue;
            }
            if let Some(last) = periods.last_mut()
                && cs <= last.1
            {
                last.1 = last.1.max(ce);
            } else {
                periods.push((cs, ce));
            }
        }
        Ok(periods)
    }

    fn list_service_targets(&self) -> Result<Vec<ServiceTarget>> {
        let mut conn = self.conn()?;
        let rows: Vec<ServiceTargetRow> = conn.query(
            "SELECT id, name, kind, target, interval_seconds, timeout_ms, enabled,
                    groups_json, agents_json, created_ms, updated_ms
             FROM service_targets ORDER BY id ASC",
        )?;
        let mut out = Vec::with_capacity(rows.len());
        for (
            id,
            name,
            kind,
            target,
            interval_s,
            timeout_ms,
            enabled,
            groups_json,
            agents_json,
            created,
            updated,
        ) in rows
        {
            let groups = serde_json::from_str(&groups_json).map_err(|_| DbError::CorruptData {
                context: "service_targets.groups_json",
            })?;
            let agents = serde_json::from_str(&agents_json).map_err(|_| DbError::CorruptData {
                context: "service_targets.agents_json",
            })?;
            out.push(ServiceTarget {
                id,
                name,
                kind,
                target,
                interval_seconds: u32::try_from(interval_s).map_err(|_| DbError::CorruptData {
                    context: "service_targets.interval_seconds",
                })?,
                timeout_ms: u32::try_from(timeout_ms).map_err(|_| DbError::CorruptData {
                    context: "service_targets.timeout_ms",
                })?,
                enabled: enabled != 0,
                groups,
                agents,
                created_ms: to_u64(created, "service_targets.created_ms")?,
                updated_ms: to_u64(updated, "service_targets.updated_ms")?,
            });
        }
        Ok(out)
    }

    fn upsert_service_target(&self, target: &ServiceTarget) -> Result<()> {
        let mut conn = self.conn()?;
        let groups_json = serde_json::to_string(&target.groups)?;
        let agents_json = serde_json::to_string(&target.agents)?;
        conn.exec_drop(
            "INSERT INTO service_targets (id, name, kind, target, interval_seconds, timeout_ms, enabled, groups_json, agents_json, created_ms, updated_ms)
             VALUES (:id, :name, :kind, :target, :interval_s, :timeout_ms, :enabled, :groups_json, :agents_json, :created, :updated)
             ON DUPLICATE KEY UPDATE
               name = VALUES(name), kind = VALUES(kind), target = VALUES(target),
               interval_seconds = VALUES(interval_seconds), timeout_ms = VALUES(timeout_ms),
               enabled = VALUES(enabled), groups_json = VALUES(groups_json),
               agents_json = VALUES(agents_json), updated_ms = VALUES(updated_ms)",
            params! {
                "id" => &target.id,
                "name" => &target.name,
                "kind" => &target.kind,
                "target" => &target.target,
                "interval_s" => i64::from(target.interval_seconds),
                "timeout_ms" => i64::from(target.timeout_ms),
                "enabled" => i64::from(target.enabled),
                "groups_json" => groups_json,
                "agents_json" => agents_json,
                "created" => to_i64(target.created_ms, "created_ms")?,
                "updated" => to_i64(target.updated_ms, "updated_ms")?,
            },
        )?;
        Ok(())
    }

    fn delete_service_target(&self, id: &str) -> Result<bool> {
        let mut conn = self.conn()?;
        Ok(conn
            .exec_iter(
                "DELETE FROM service_targets WHERE id = :id",
                params! { "id" => id },
            )?
            .affected_rows()
            > 0)
    }

    fn save_service_results(&self, agent_id: &str, results: &[ServiceResultRow]) -> Result<()> {
        if results.is_empty() {
            return Ok(());
        }
        let mut conn = self.conn()?;
        let mut tx = conn.start_transaction(TxOpts::default())?;
        save_service_results_in_tx(&mut tx, agent_id, results)?;
        tx.commit()?;
        Ok(())
    }

    fn service_results_since(&self, since_ms: u64, limit: usize) -> Result<Vec<ServiceResultRow>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let mut conn = self.conn()?;
        let since_v = i64::try_from(since_ms).unwrap_or(i64::MAX);
        let rows: Vec<(String, String, i64, Option<i64>, i64)> = conn.exec(
            "SELECT service_id, agent_id, ok, latency_ms, checked_ms FROM service_results
             WHERE checked_ms >= :since_v ORDER BY checked_ms DESC, id DESC LIMIT :lim",
            params! { "since_v" => since_v, "lim" => limit },
        )?;
        let mut out = Vec::with_capacity(rows.len());
        for (service_id, agent_id, ok, latency_ms, checked_ms) in rows {
            out.push(ServiceResultRow {
                service_id,
                agent_id,
                ok: ok != 0,
                latency_ms: latency_ms
                    .map(|v| to_u64(v, "service_results.latency_ms"))
                    .transpose()?,
                checked_ms: to_u64(checked_ms, "service_results.checked_ms")?,
            });
        }
        Ok(out)
    }

    fn service_result_buckets_for_agent(
        &self,
        agent_id: &str,
        since_ms: u64,
        bucket_ms: u64,
    ) -> Result<Vec<ServiceResultBucket>> {
        if bucket_ms == 0 {
            return Ok(Vec::new());
        }
        let mut conn = self.conn()?;
        let since_v = to_i64(since_ms, "since_ms")?;
        let bucket_v = to_i64(bucket_ms, "bucket_ms")?;
        let rows: Vec<(String, String, i64, i64, i64, i64, i64)> = conn.exec(
            "SELECT service_id, agent_id,
                    (checked_ms DIV :bucket_v) * :bucket_v AS bucket_ms,
                    CAST(SUM(CASE WHEN ok <> 0 THEN 1 ELSE 0 END) AS SIGNED) AS up_cnt,
                    CAST(SUM(CASE WHEN ok = 0 THEN 1 ELSE 0 END) AS SIGNED) AS down_cnt,
                    CAST(COALESCE(SUM(CASE WHEN latency_ms IS NOT NULL THEN latency_ms ELSE 0 END), 0) AS SIGNED) AS lat_sum,
                    CAST(COUNT(latency_ms) AS SIGNED) AS lat_cnt
             FROM service_results
             WHERE agent_id = :id AND checked_ms >= :since_v
             GROUP BY service_id, agent_id, bucket_ms
             ORDER BY bucket_ms ASC, service_id ASC",
            params! { "id" => agent_id, "since_v" => since_v, "bucket_v" => bucket_v },
        )?;
        let mut out = Vec::with_capacity(rows.len());
        for (service_id, agent_id, bucket_ms, up, down, lat_sum, lat_cnt) in rows {
            out.push(ServiceResultBucket {
                service_id,
                agent_id,
                bucket_ms: to_u64(bucket_ms, "service_results.bucket_ms")?,
                up: to_u64(up, "service_results.up")?,
                down: to_u64(down, "service_results.down")?,
                latency_sum: to_u64(lat_sum, "service_results.latency_sum")?,
                latency_count: to_u64(lat_cnt, "service_results.latency_count")?,
            });
        }
        Ok(out)
    }

    fn prune_service_results_before(&self, before_ms: u64) -> Result<u64> {
        let mut conn = self.conn()?;
        let before = i64::try_from(before_ms).unwrap_or(i64::MAX);
        Ok(conn
            .exec_iter(
                "DELETE FROM service_results WHERE received_ms < :before",
                params! { "before" => before },
            )?
            .affected_rows())
    }

    fn clear_service_results(&self, service_id: Option<&str>) -> Result<u64> {
        let mut conn = self.conn()?;
        let n = match service_id {
            Some(id) => conn
                .exec_iter(
                    "DELETE FROM service_results WHERE service_id = :id",
                    params! { "id" => id },
                )?
                .affected_rows(),
            None => conn
                .exec_iter("DELETE FROM service_results", ())?
                .affected_rows(),
        };
        Ok(n)
    }

    fn agent_metadata(&self, agent_id: &str) -> Result<Option<AgentMetadata>> {
        let mut conn = self.conn()?;
        let row: Option<mysql::Row> = conn.exec_first(
            "SELECT agent_id, display_name, tags_json, group_name, display_index, hide_for_guest,
                    note, public_note, updated_ms, region, enable_ddns, ddns_profiles_json,
                    report_interval_seconds
             FROM agent_metadata WHERE agent_id = :id",
            params! { "id" => agent_id },
        )?;
        row.map(|r| decode_metadata(r).map(|(_, m)| m)).transpose()
    }

    fn list_agent_metadata(&self) -> Result<Vec<(String, AgentMetadata)>> {
        let mut conn = self.conn()?;
        let rows: Vec<mysql::Row> = conn.query(
            "SELECT agent_id, display_name, tags_json, group_name, display_index, hide_for_guest,
                    note, public_note, updated_ms, region, enable_ddns, ddns_profiles_json,
                    report_interval_seconds
             FROM agent_metadata ORDER BY agent_id ASC",
        )?;
        rows.into_iter().map(decode_metadata).collect()
    }

    fn upsert_agent_metadata(
        &self,
        agent_id: &str,
        metadata: &AgentMetadataInput,
    ) -> Result<AgentMetadata> {
        let tags_json = serde_json::to_string(&metadata.tags)?;
        let ddns_profiles_json = serde_json::to_string(&metadata.ddns_profiles)?;
        let updated_ms = current_time_ms();
        let updated_v = to_i64(updated_ms, "updated_ms")?;
        let interval_v = metadata
            .report_interval_seconds
            .map(|v| i64::try_from(v).unwrap_or(i64::MAX));
        let mut conn = self.conn()?;
        conn.exec_drop(
            "INSERT INTO agent_metadata (agent_id, display_name, tags_json, group_name, display_index,
                hide_for_guest, note, public_note, updated_ms, region, enable_ddns, ddns_profiles_json,
                report_interval_seconds)
             VALUES (:id, :display_name, :tags_json, :group_name, :display_index,
                :hide_for_guest, :note, :public_note, :updated_ms, :region, :enable_ddns,
                :ddns_profiles_json, :report_interval_seconds)
             ON DUPLICATE KEY UPDATE
               display_name = VALUES(display_name), tags_json = VALUES(tags_json),
               group_name = VALUES(group_name), display_index = VALUES(display_index),
               hide_for_guest = VALUES(hide_for_guest), note = VALUES(note),
               public_note = VALUES(public_note), updated_ms = VALUES(updated_ms),
               region = VALUES(region), enable_ddns = VALUES(enable_ddns),
               ddns_profiles_json = VALUES(ddns_profiles_json),
               report_interval_seconds = VALUES(report_interval_seconds)",
            params! {
                "id" => agent_id,
                "display_name" => metadata.display_name.as_deref(),
                "tags_json" => tags_json,
                "group_name" => metadata.group_name.as_deref(),
                "display_index" => metadata.display_index,
                "hide_for_guest" => i64::from(metadata.hide_for_guest),
                "note" => metadata.note.as_deref(),
                "public_note" => metadata.public_note.as_deref(),
                "updated_ms" => updated_v,
                "region" => metadata.region.as_deref(),
                "enable_ddns" => i64::from(metadata.enable_ddns),
                "ddns_profiles_json" => ddns_profiles_json,
                "report_interval_seconds" => interval_v,
            },
        )?;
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
            updated_ms,
        })
    }

    fn delete_agent_metadata(&self, agent_id: &str) -> Result<bool> {
        let mut conn = self.conn()?;
        Ok(conn
            .exec_iter(
                "DELETE FROM agent_metadata WHERE agent_id = :id",
                params! { "id" => agent_id },
            )?
            .affected_rows()
            > 0)
    }

    fn list_agent_groups(&self) -> Result<Vec<String>> {
        let mut conn = self.conn()?;
        Ok(conn.query("SELECT name FROM agent_groups ORDER BY name ASC")?)
    }

    fn upsert_agent_group(&self, name: &str, now_ms: u64) -> Result<()> {
        let mut conn = self.conn()?;
        let now_v = to_i64(now_ms, "now_ms")?;
        conn.exec_drop(
            "INSERT INTO agent_groups (name, created_ms, updated_ms)
             VALUES (:name, :ts, :ts)
             ON DUPLICATE KEY UPDATE updated_ms = VALUES(updated_ms)",
            params! { "name" => name, "ts" => now_v },
        )?;
        Ok(())
    }

    fn delete_agent_group(&self, name: &str) -> Result<bool> {
        let mut conn = self.conn()?;
        Ok(conn
            .exec_iter(
                "DELETE FROM agent_groups WHERE name = :name",
                params! { "name" => name },
            )?
            .affected_rows()
            > 0)
    }

    fn all_settings(&self) -> Result<BTreeMap<String, String>> {
        let mut conn = self.conn()?;
        let rows: Vec<(String, String)> =
            conn.query("SELECT `key`, value FROM settings ORDER BY `key` ASC")?;
        Ok(rows.into_iter().collect())
    }

    fn set_settings(&self, settings: &BTreeMap<String, String>, updated_ms: u64) -> Result<()> {
        if settings.is_empty() {
            return Ok(());
        }
        let updated_v = to_i64(updated_ms, "updated_ms")?;
        let mut conn = self.conn()?;
        let mut tx = conn.start_transaction(TxOpts::default())?;
        for (key, value) in settings {
            tx.exec_drop(
                "INSERT INTO settings (`key`, value, updated_ms) VALUES (:k, :v, :ts)
                 ON DUPLICATE KEY UPDATE value = VALUES(value), updated_ms = VALUES(updated_ms)",
                params! { "k" => key, "v" => value, "ts" => updated_v },
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    fn delete_setting(&self, key: &str) -> Result<bool> {
        let mut conn = self.conn()?;
        Ok(conn
            .exec_iter(
                "DELETE FROM settings WHERE `key` = :k",
                params! { "k" => key },
            )?
            .affected_rows()
            > 0)
    }

    fn setting(&self, key: &str) -> Result<Option<String>> {
        let mut conn = self.conn()?;
        Ok(conn.exec_first(
            "SELECT value FROM settings WHERE `key` = :k",
            params! { "k" => key },
        )?)
    }

    fn list_notification_channels(&self) -> Result<Vec<NotificationChannel>> {
        let mut conn = self.conn()?;
        let rows: Vec<(String, String, String, i64, String, i64, i64)> = conn.query(
            "SELECT id, name, kind, enabled, config_json, created_at_ms, updated_at_ms
             FROM notification_channels ORDER BY created_at_ms ASC, id ASC",
        )?;
        let mut out = Vec::with_capacity(rows.len());
        for (id, name, kind, enabled, config_json, created, updated) in rows {
            out.push(NotificationChannel {
                id,
                name,
                kind,
                enabled: enabled != 0,
                config_json,
                created_at_ms: to_u64(created, "notification_channels.created_at_ms")?,
                updated_at_ms: to_u64(updated, "notification_channels.updated_at_ms")?,
            });
        }
        Ok(out)
    }

    fn upsert_notification_channel(&self, channel: &NotificationChannel) -> Result<()> {
        let mut conn = self.conn()?;
        conn.exec_drop(
            "INSERT INTO notification_channels (id, name, kind, enabled, config_json, created_at_ms, updated_at_ms)
             VALUES (:id, :name, :kind, :enabled, :cfg, :created, :updated)
             ON DUPLICATE KEY UPDATE
               name = VALUES(name), kind = VALUES(kind), enabled = VALUES(enabled),
               config_json = VALUES(config_json), updated_at_ms = VALUES(updated_at_ms)",
            params! {
                "id" => &channel.id,
                "name" => &channel.name,
                "kind" => &channel.kind,
                "enabled" => i64::from(channel.enabled),
                "cfg" => &channel.config_json,
                "created" => to_i64(channel.created_at_ms, "created_at_ms")?,
                "updated" => to_i64(channel.updated_at_ms, "updated_at_ms")?,
            },
        )?;
        Ok(())
    }

    fn delete_notification_channel(&self, id: &str) -> Result<bool> {
        let mut conn = self.conn()?;
        Ok(conn
            .exec_iter(
                "DELETE FROM notification_channels WHERE id = :id",
                params! { "id" => id },
            )?
            .affected_rows()
            > 0)
    }

    fn list_notification_groups(&self) -> Result<Vec<NotificationGroup>> {
        let mut conn = self.conn()?;
        let rows: Vec<(String, String, String, i64, i64)> = conn.query(
            "SELECT id, name, channel_ids_json, created_at_ms, updated_at_ms
             FROM notification_groups ORDER BY created_at_ms ASC, id ASC",
        )?;
        let mut out = Vec::with_capacity(rows.len());
        for (id, name, channel_ids_json, created, updated) in rows {
            let channel_ids =
                serde_json::from_str(&channel_ids_json).map_err(|_| DbError::CorruptData {
                    context: "notification_groups.channel_ids_json",
                })?;
            out.push(NotificationGroup {
                id,
                name,
                channel_ids,
                created_at_ms: to_u64(created, "notification_groups.created_at_ms")?,
                updated_at_ms: to_u64(updated, "notification_groups.updated_at_ms")?,
            });
        }
        Ok(out)
    }

    fn upsert_notification_group(&self, group: &NotificationGroup) -> Result<()> {
        let mut conn = self.conn()?;
        let channel_ids_json = serde_json::to_string(&group.channel_ids)?;
        conn.exec_drop(
            "INSERT INTO notification_groups (id, name, channel_ids_json, created_at_ms, updated_at_ms)
             VALUES (:id, :name, :cids, :created, :updated)
             ON DUPLICATE KEY UPDATE
               name = VALUES(name), channel_ids_json = VALUES(channel_ids_json),
               updated_at_ms = VALUES(updated_at_ms)",
            params! {
                "id" => &group.id,
                "name" => &group.name,
                "cids" => channel_ids_json,
                "created" => to_i64(group.created_at_ms, "created_at_ms")?,
                "updated" => to_i64(group.updated_at_ms, "updated_at_ms")?,
            },
        )?;
        Ok(())
    }

    fn delete_notification_group(&self, id: &str) -> Result<bool> {
        let mut conn = self.conn()?;
        Ok(conn
            .exec_iter(
                "DELETE FROM notification_groups WHERE id = :id",
                params! { "id" => id },
            )?
            .affected_rows()
            > 0)
    }

    fn list_alert_rules(&self) -> Result<Vec<AlertRule>> {
        let mut conn = self.conn()?;
        let rows: Vec<mysql::Row> = conn.query(
            "SELECT id, name, enabled, rule_type, params_json, scope_groups_json,
                    scope_agents_json, scope_services_json, notification_group_id,
                    cooldown_seconds, notify_recovery, created_at_ms, updated_at_ms
             FROM alert_rules ORDER BY created_at_ms ASC, id ASC",
        )?;
        rows.into_iter().map(decode_alert_rule).collect()
    }

    fn upsert_alert_rule(&self, rule: &AlertRule) -> Result<()> {
        let mut conn = self.conn()?;
        conn.exec_drop(
            "INSERT INTO alert_rules (id, name, enabled, rule_type, params_json, scope_groups_json,
                scope_agents_json, scope_services_json, notification_group_id, cooldown_seconds,
                notify_recovery, created_at_ms, updated_at_ms)
             VALUES (:id, :name, :enabled, :rule_type, :params_json, :sg, :sa, :ss, :ng, :cd, :nr, :created, :updated)
             ON DUPLICATE KEY UPDATE
               name = VALUES(name), enabled = VALUES(enabled), rule_type = VALUES(rule_type),
               params_json = VALUES(params_json), scope_groups_json = VALUES(scope_groups_json),
               scope_agents_json = VALUES(scope_agents_json), scope_services_json = VALUES(scope_services_json),
               notification_group_id = VALUES(notification_group_id), cooldown_seconds = VALUES(cooldown_seconds),
               notify_recovery = VALUES(notify_recovery), updated_at_ms = VALUES(updated_at_ms)",
            params! {
                "id" => &rule.id,
                "name" => &rule.name,
                "enabled" => i64::from(rule.enabled),
                "rule_type" => &rule.rule_type,
                "params_json" => &rule.params_json,
                "sg" => serde_json::to_string(&rule.scope_groups)?,
                "sa" => serde_json::to_string(&rule.scope_agents)?,
                "ss" => serde_json::to_string(&rule.scope_services)?,
                "ng" => &rule.notification_group_id,
                "cd" => i64::from(rule.cooldown_seconds),
                "nr" => i64::from(rule.notify_recovery),
                "created" => to_i64(rule.created_at_ms, "created_at_ms")?,
                "updated" => to_i64(rule.updated_at_ms, "updated_at_ms")?,
            },
        )?;
        Ok(())
    }

    fn delete_alert_rule(&self, id: &str) -> Result<bool> {
        let mut conn = self.conn()?;
        let mut tx = conn.start_transaction(TxOpts::default())?;
        tx.exec_drop(
            "DELETE FROM alert_states WHERE rule_id = :id",
            params! { "id" => id },
        )?;
        let removed = tx
            .exec_iter(
                "DELETE FROM alert_rules WHERE id = :id",
                params! { "id" => id },
            )?
            .affected_rows()
            > 0;
        tx.commit()?;
        Ok(removed)
    }

    fn alert_state(&self, rule_id: &str, target_key: &str) -> Result<Option<AlertState>> {
        let mut conn = self.conn()?;
        let row: Option<AlertStateRow> = conn.exec_first(
            "SELECT rule_id, target_key, firing, last_triggered_at_ms, last_recovered_at_ms, last_value_json
             FROM alert_states WHERE rule_id = :rid AND target_key = :tk",
            params! { "rid" => rule_id, "tk" => target_key },
        )?;
        row.map(decode_alert_state).transpose()
    }

    fn list_alert_states(&self, rule_id: &str) -> Result<Vec<AlertState>> {
        let mut conn = self.conn()?;
        let rows: Vec<AlertStateRow> = conn.exec(
            "SELECT rule_id, target_key, firing, last_triggered_at_ms, last_recovered_at_ms, last_value_json
             FROM alert_states WHERE rule_id = :rid ORDER BY target_key ASC",
            params! { "rid" => rule_id },
        )?;
        rows.into_iter().map(decode_alert_state).collect()
    }

    fn upsert_alert_state(&self, state: &AlertState) -> Result<()> {
        let mut conn = self.conn()?;
        conn.exec_drop(
            "INSERT INTO alert_states (rule_id, target_key, firing, last_triggered_at_ms, last_recovered_at_ms, last_value_json)
             VALUES (:rid, :tk, :firing, :trig, :rec, :val)
             ON DUPLICATE KEY UPDATE
               firing = VALUES(firing), last_triggered_at_ms = VALUES(last_triggered_at_ms),
               last_recovered_at_ms = VALUES(last_recovered_at_ms), last_value_json = VALUES(last_value_json)",
            params! {
                "rid" => &state.rule_id,
                "tk" => &state.target_key,
                "firing" => i64::from(state.firing),
                "trig" => state.last_triggered_at_ms.map(|v| to_i64(v, "last_triggered_at_ms")).transpose()?,
                "rec" => state.last_recovered_at_ms.map(|v| to_i64(v, "last_recovered_at_ms")).transpose()?,
                "val" => state.last_value_json.as_deref(),
            },
        )?;
        Ok(())
    }

    fn delete_alert_states_by_rule(&self, rule_id: &str) -> Result<u64> {
        let mut conn = self.conn()?;
        Ok(conn
            .exec_iter(
                "DELETE FROM alert_states WHERE rule_id = :rid",
                params! { "rid" => rule_id },
            )?
            .affected_rows())
    }

    fn list_ddns_profiles(&self) -> Result<Vec<DdnsProfile>> {
        let mut conn = self.conn()?;
        let rows: Vec<mysql::Row> = conn.query(
            "SELECT id, name, provider, enable_ipv4, enable_ipv6, max_retries, domains_json,
                    access_id, access_secret, webhook_url, webhook_method, webhook_request_type,
                    webhook_request_body, webhook_headers, ipv4_source, ipv4_interface, ipv4_match,
                    ipv6_source, ipv6_interface, ipv6_match, notify_success_group_id,
                    notify_failure_group_id, created_ms, updated_ms
             FROM ddns_profiles ORDER BY created_ms ASC, id ASC",
        )?;
        rows.into_iter().map(decode_ddns_profile).collect()
    }

    fn upsert_ddns_profile(&self, profile: &DdnsProfile) -> Result<()> {
        let mut conn = self.conn()?;
        conn.exec_drop(
            "INSERT INTO ddns_profiles (id, name, provider, enable_ipv4, enable_ipv6, max_retries,
                domains_json, access_id, access_secret, webhook_url, webhook_method, webhook_request_type,
                webhook_request_body, webhook_headers, ipv4_source, ipv4_interface, ipv4_match,
                ipv6_source, ipv6_interface, ipv6_match, notify_success_group_id,
                notify_failure_group_id, created_ms, updated_ms)
             VALUES (:id, :name, :provider, :e4, :e6, :mr, :dom, :aid, :asec, :wurl, :wm, :wrt,
                :wrb, :wh, :s4, :i4, :m4, :s6, :i6, :m6, :ns, :nf, :created, :updated)
             ON DUPLICATE KEY UPDATE
               name = VALUES(name), provider = VALUES(provider), enable_ipv4 = VALUES(enable_ipv4),
               enable_ipv6 = VALUES(enable_ipv6), max_retries = VALUES(max_retries),
               domains_json = VALUES(domains_json), access_id = VALUES(access_id),
               access_secret = VALUES(access_secret), webhook_url = VALUES(webhook_url),
               webhook_method = VALUES(webhook_method), webhook_request_type = VALUES(webhook_request_type),
               webhook_request_body = VALUES(webhook_request_body), webhook_headers = VALUES(webhook_headers),
               ipv4_source = VALUES(ipv4_source), ipv4_interface = VALUES(ipv4_interface),
               ipv4_match = VALUES(ipv4_match), ipv6_source = VALUES(ipv6_source),
               ipv6_interface = VALUES(ipv6_interface), ipv6_match = VALUES(ipv6_match),
               notify_success_group_id = VALUES(notify_success_group_id),
               notify_failure_group_id = VALUES(notify_failure_group_id),
               updated_ms = VALUES(updated_ms)",
            params! {
                "id" => &profile.id,
                "name" => &profile.name,
                "provider" => &profile.provider,
                "e4" => i64::from(profile.enable_ipv4),
                "e6" => i64::from(profile.enable_ipv6),
                "mr" => i64::from(profile.max_retries),
                "dom" => serde_json::to_string(&profile.domains)?,
                "aid" => &profile.access_id,
                "asec" => &profile.access_secret,
                "wurl" => &profile.webhook_url,
                "wm" => i64::from(profile.webhook_method),
                "wrt" => i64::from(profile.webhook_request_type),
                "wrb" => &profile.webhook_request_body,
                "wh" => &profile.webhook_headers,
                "s4" => &profile.ipv4_source,
                "i4" => &profile.ipv4_interface,
                "m4" => &profile.ipv4_match,
                "s6" => &profile.ipv6_source,
                "i6" => &profile.ipv6_interface,
                "m6" => &profile.ipv6_match,
                "ns" => &profile.notify_success_group_id,
                "nf" => &profile.notify_failure_group_id,
                "created" => to_i64(profile.created_ms, "created_ms")?,
                "updated" => to_i64(profile.updated_ms, "updated_ms")?,
            },
        )?;
        Ok(())
    }

    fn delete_ddns_profiles(&self, ids: &[String]) -> Result<u64> {
        if ids.is_empty() {
            return Ok(0);
        }
        let mut conn = self.conn()?;
        let mut tx = conn.start_transaction(TxOpts::default())?;
        let mut deleted = 0_u64;
        for id in ids {
            deleted = deleted.saturating_add(
                tx.exec_iter(
                    "DELETE FROM ddns_profiles WHERE id = :id",
                    params! { "id" => id },
                )?
                .affected_rows(),
            );
        }
        tx.commit()?;
        Ok(deleted)
    }

    fn supports_persistent_sessions(&self) -> bool {
        true
    }

    fn create_session(
        &self,
        digest: &[u8; 32],
        expires_at_ms: u64,
        now_ms: u64,
        max_sessions: usize,
    ) -> Result<bool> {
        let now_v = to_i64(now_ms, "admin_sessions.created_at_ms")?;
        let exp_v = to_i64(expires_at_ms, "admin_sessions.expires_at_ms")?;
        let mut conn = self.conn()?;
        let mut tx = conn.start_transaction(TxOpts::default())?;
        tx.exec_drop(
            "DELETE FROM admin_sessions WHERE expires_at_ms <= :now_v",
            params! { "now_v" => now_v },
        )?;
        let count: i64 = tx
            .query_first("SELECT COUNT(*) FROM admin_sessions FOR UPDATE")?
            .unwrap_or(0);
        let count = usize::try_from(count.max(0)).unwrap_or(usize::MAX);
        if count >= max_sessions {
            let exists: i64 = tx
                .exec_first(
                    "SELECT COUNT(*) FROM admin_sessions WHERE digest = :d",
                    params! { "d" => digest.as_slice() },
                )?
                .unwrap_or(0);
            if exists == 0 {
                return Ok(false);
            }
        }
        tx.exec_drop(
            "INSERT INTO admin_sessions (digest, expires_at_ms, created_at_ms)
             VALUES (:d, :exp, :now_v)
             ON DUPLICATE KEY UPDATE expires_at_ms = VALUES(expires_at_ms)",
            params! { "d" => digest.as_slice(), "exp" => exp_v, "now_v" => now_v },
        )?;
        tx.commit()?;
        Ok(true)
    }

    fn lookup_session(&self, digest: &[u8; 32], now_ms: u64) -> Result<Option<u64>> {
        let now_v = to_i64(now_ms, "now_ms")?;
        let mut conn = self.conn()?;
        let _ = conn.exec_drop(
            "DELETE FROM admin_sessions WHERE expires_at_ms <= :now_v",
            params! { "now_v" => now_v },
        );
        let raw: Option<i64> = conn.exec_first(
            "SELECT expires_at_ms FROM admin_sessions WHERE digest = :d AND expires_at_ms > :now_v",
            params! { "d" => digest.as_slice(), "now_v" => now_v },
        )?;
        raw.map(|v| to_u64(v, "admin_sessions.expires_at_ms"))
            .transpose()
    }

    fn delete_session(&self, digest: &[u8; 32]) -> Result<bool> {
        let mut conn = self.conn()?;
        Ok(conn
            .exec_iter(
                "DELETE FROM admin_sessions WHERE digest = :d",
                params! { "d" => digest.as_slice() },
            )?
            .affected_rows()
            > 0)
    }

    fn clear_sessions(&self) -> Result<u64> {
        let mut conn = self.conn()?;
        Ok(conn
            .exec_iter("DELETE FROM admin_sessions", ())?
            .affected_rows())
    }

    fn try_acquire_lease(
        &self,
        name: &str,
        owner_id: &str,
        now_ms: u64,
        ttl_ms: u64,
    ) -> Result<bool> {
        let now_v = to_i64(now_ms, "now_ms")?;
        let until_v = to_i64(
            now_ms.saturating_add(ttl_ms),
            "worker_leases.lease_until_ms",
        )?;
        let mut conn = self.conn()?;
        conn.exec_drop(
            "INSERT INTO worker_leases (name, owner_id, lease_until_ms)
             VALUES (:name, :owner, :until_v)
             ON DUPLICATE KEY UPDATE
               owner_id = IF(lease_until_ms <= :now_v OR owner_id = :owner, VALUES(owner_id), owner_id),
               lease_until_ms = IF(lease_until_ms <= :now_v OR owner_id = :owner, VALUES(lease_until_ms), lease_until_ms)",
            params! { "name" => name, "owner" => owner_id, "until_v" => until_v, "now_v" => now_v },
        )?;
        let holder: Option<String> = conn.exec_first(
            "SELECT owner_id FROM worker_leases WHERE name = :name",
            params! { "name" => name },
        )?;
        Ok(holder.as_deref() == Some(owner_id))
    }

    fn release_lease(&self, name: &str, owner_id: &str) -> Result<()> {
        let mut conn = self.conn()?;
        let _ = conn.exec_drop(
            "DELETE FROM worker_leases WHERE name = :name AND owner_id = :owner",
            params! { "name" => name, "owner" => owner_id },
        );
        Ok(())
    }
}

impl MysqlStore {
    fn ingest_report_inner(
        &self,
        report: &AgentReport,
        received_ms: u64,
        online_window_ms: Option<u64>,
        service_results: &[ServiceResultRow],
        prune_reports: Option<(usize, usize)>,
    ) -> Result<()> {
        report.validate().map_err(DbError::InvalidReport)?;
        let report_json = serde_json::to_string(report)?;
        if report_json.len() > MAX_REPORT_JSON_BYTES {
            return Err(DbError::ReportTooLarge {
                size: report_json.len(),
                limit: MAX_REPORT_JSON_BYTES,
            });
        }
        let ts_v = to_i64(report.timestamp_ms, "timestamp_ms")?;
        let recv_v = to_i64(received_ms, "received_ms")?;
        let mut retry = 0_u32;
        loop {
            match self.ingest_report_tx(
                report,
                received_ms,
                online_window_ms,
                service_results,
                prune_reports,
                &report_json,
                ts_v,
                recv_v,
            ) {
                Ok(()) => return Ok(()),
                Err(DbError::Mysql(mysql::Error::MySqlError(ref db_err)))
                    if matches!(db_err.code, 1213 | 1205) && retry < 5 =>
                {
                    // 并发首次上报在 online_sessions 等二级索引上可能死锁，重试整个事务即可恢复
                    // Concurrent first reports may deadlock on secondary indexes such as online_sessions; retry the whole transaction
                    retry += 1;
                    let backoff_ms = u64::from(retry) * 8 + received_ms % 7;
                    std::thread::sleep(Duration::from_millis(backoff_ms));
                }
                Err(error) => return Err(error),
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn ingest_report_tx(
        &self,
        report: &AgentReport,
        received_ms: u64,
        online_window_ms: Option<u64>,
        service_results: &[ServiceResultRow],
        prune_reports: Option<(usize, usize)>,
        report_json: &str,
        ts_v: i64,
        recv_v: i64,
    ) -> Result<()> {
        let mut conn = self.conn()?;
        let mut tx = conn.start_transaction(TxOpts::default())?;

        // MySQL 的 ON DUPLICATE KEY UPDATE 从左到右求值，必须把 latest_report_ts_ms 放在最后，确保前面所有比较都读取更新前的旧时间戳
        // MySQL evaluates ON DUPLICATE KEY UPDATE left to right; keep latest_report_ts_ms last so earlier comparisons read the pre-update value
        tx.exec_drop(
            "INSERT INTO agents (agent_id, hostname, os, arch, agent_version, first_seen_ms,
                last_seen_ms, latest_report_ts_ms, latest_report_json)
             VALUES (:id, :host, :os, :arch, :ver, :recv, :recv, :ts, :json)
             ON DUPLICATE KEY UPDATE
               hostname = IF(VALUES(latest_report_ts_ms) >= latest_report_ts_ms, VALUES(hostname), hostname),
               os = IF(VALUES(latest_report_ts_ms) >= latest_report_ts_ms, VALUES(os), os),
               arch = IF(VALUES(latest_report_ts_ms) >= latest_report_ts_ms, VALUES(arch), arch),
               agent_version = IF(VALUES(latest_report_ts_ms) >= latest_report_ts_ms, VALUES(agent_version), agent_version),
               latest_report_json = IF(VALUES(latest_report_ts_ms) >= latest_report_ts_ms, VALUES(latest_report_json), latest_report_json),
               last_seen_ms = GREATEST(last_seen_ms, VALUES(last_seen_ms)),
               latest_report_ts_ms = GREATEST(latest_report_ts_ms, VALUES(latest_report_ts_ms))",
            params! {
                "id" => &report.agent_id,
                "host" => &report.hostname,
                "os" => &report.os,
                "arch" => &report.arch,
                "ver" => &report.agent_version,
                "recv" => recv_v,
                "ts" => ts_v,
                "json" => report_json,
            },
        )?;
        tx.exec_drop(
            "INSERT INTO reports (agent_id, timestamp_ms, received_ms, report_json)
             VALUES (:id, :ts, :recv, :json)",
            params! { "id" => &report.agent_id, "ts" => ts_v, "recv" => recv_v, "json" => report_json },
        )?;
        aggregate_traffic_in_tx(&mut tx, report, received_ms)?;
        if let Some(win_ms) = online_window_ms {
            record_online_in_tx(&mut tx, &report.agent_id, received_ms, win_ms)?;
        }
        if !service_results.is_empty() {
            save_service_results_in_tx(&mut tx, &report.agent_id, service_results)?;
        }
        if let Some((keep, max_bytes)) = prune_reports {
            prune_reports_exec(&mut tx, &report.agent_id, keep)?;
            prune_reports_bytes_exec(&mut tx, &report.agent_id, max_bytes)?;
        }
        tx.commit()?;
        Ok(())
    }
}

fn aggregate_traffic_in_tx<Q: Queryable>(
    q: &mut Q,
    report: &AgentReport,
    received_ms: u64,
) -> Result<()> {
    let day = utc_day_from_ms(received_ms);
    let uptime = report.metrics.uptime_seconds.min(i64::MAX as u64);
    let timestamp = report.timestamp_ms.min(i64::MAX as u64);

    // 同一 Agent 的上报事务已由外层 agents 行的 X 锁串行化，因此这里的普通读能看到上一事务提交后的基线
    // Same-agent report transactions are serialized by the outer agents row X lock, so this plain read sees the baseline committed by the previous transaction
    let existing_rows: Vec<(String, i64, i64, i64, i64)> = q.exec(
        "SELECT interface, rx_bytes, tx_bytes, last_report_ts_ms, last_uptime_seconds
         FROM traffic_state WHERE agent_id = :id",
        params! { "id" => &report.agent_id },
    )?;
    let mut existing: BTreeMap<String, (u64, u64, u64, u64)> = BTreeMap::new();
    for (iface, prx, ptx, pts, pup) in existing_rows {
        existing.insert(
            iface,
            (
                to_u64(prx, "traffic_state.rx_bytes")?,
                to_u64(ptx, "traffic_state.tx_bytes")?,
                to_u64(pts, "traffic_state.last_report_ts_ms")?,
                to_u64(pup, "traffic_state.last_uptime_seconds")?,
            ),
        );
    }

    let mut seen: Vec<&str> = Vec::with_capacity(report.metrics.networks.len());
    let mut state_updates: Vec<(&str, u64, u64, u64, u64)> =
        Vec::with_capacity(report.metrics.networks.len());
    let mut daily_deltas: Vec<(&str, i64, i64)> = Vec::new();
    for net in &report.metrics.networks {
        let iface = net.interface.as_str();
        let lower = iface.to_ascii_lowercase();
        if lower == "lo" || lower == "lo0" || lower.starts_with("loopback") {
            continue;
        }
        if seen.contains(&iface) {
            continue;
        }
        seen.push(iface);
        let rx = net.rx_bytes.min(i64::MAX as u64);
        let tx = net.tx_bytes.min(i64::MAX as u64);
        let Some(&(prx, ptx, pts, pup)) = existing.get(iface) else {
            state_updates.push((iface, rx, tx, timestamp, uptime));
            continue;
        };
        if timestamp < pts {
            continue;
        }
        let elapsed_s = (timestamp - pts) / 1_000;
        let uptime_delta = uptime.saturating_sub(pup);
        let reset =
            uptime < pup || rx < prx || tx < ptx || uptime_delta > elapsed_s.saturating_add(3_600);
        state_updates.push((iface, rx, tx, timestamp, uptime));
        if reset {
            continue;
        }
        let drx = rx - prx;
        let dtx = tx - ptx;
        if drx > 0 || dtx > 0 {
            daily_deltas.push((
                iface,
                i64::try_from(drx).unwrap_or(i64::MAX),
                i64::try_from(dtx).unwrap_or(i64::MAX),
            ));
        }
    }

    if !state_updates.is_empty() {
        let mut sql = String::from(
            "INSERT INTO traffic_state (agent_id, interface, rx_bytes, tx_bytes, last_report_ts_ms, last_uptime_seconds) VALUES ",
        );
        let mut values: Vec<Value> = Vec::with_capacity(state_updates.len() * 6);
        for (idx, &(iface, rx, tx, ts, up)) in state_updates.iter().enumerate() {
            if idx > 0 {
                sql.push(',');
            }
            sql.push_str("(?,?,?,?,?,?)");
            values.push(Value::from(report.agent_id.as_str()));
            values.push(Value::from(iface));
            values.push(Value::from(i64::try_from(rx).unwrap_or(i64::MAX)));
            values.push(Value::from(i64::try_from(tx).unwrap_or(i64::MAX)));
            values.push(Value::from(i64::try_from(ts).unwrap_or(i64::MAX)));
            values.push(Value::from(i64::try_from(up).unwrap_or(i64::MAX)));
        }
        sql.push_str(
            " ON DUPLICATE KEY UPDATE
              rx_bytes = VALUES(rx_bytes), tx_bytes = VALUES(tx_bytes),
              last_report_ts_ms = VALUES(last_report_ts_ms),
              last_uptime_seconds = VALUES(last_uptime_seconds)",
        );
        q.exec_drop(sql, Params::Positional(values))?;
    }

    if !daily_deltas.is_empty() {
        let mut sql = String::from(
            "INSERT INTO traffic_daily (agent_id, day, interface, rx_bytes, tx_bytes) VALUES ",
        );
        let mut values: Vec<Value> = Vec::with_capacity(daily_deltas.len() * 5);
        for (idx, &(iface, drx, dtx)) in daily_deltas.iter().enumerate() {
            if idx > 0 {
                sql.push(',');
            }
            sql.push_str("(?,?,?,?,?)");
            values.push(Value::from(report.agent_id.as_str()));
            values.push(Value::from(day.as_str()));
            values.push(Value::from(iface));
            values.push(Value::from(drx));
            values.push(Value::from(dtx));
        }
        sql.push_str(
            " ON DUPLICATE KEY UPDATE
              rx_bytes = LEAST(9223372036854775807, rx_bytes + VALUES(rx_bytes)),
              tx_bytes = LEAST(9223372036854775807, tx_bytes + VALUES(tx_bytes))",
        );
        q.exec_drop(sql, Params::Positional(values))?;
    }

    let stale: Vec<String> = existing
        .into_keys()
        .filter(|iface| !seen.contains(&iface.as_str()))
        .collect();
    if !stale.is_empty() {
        let mut sql =
            String::from("DELETE FROM traffic_state WHERE agent_id = ? AND interface IN (");
        let mut values: Vec<Value> = Vec::with_capacity(stale.len() + 1);
        values.push(Value::from(report.agent_id.as_str()));
        for (idx, iface) in stale.into_iter().enumerate() {
            if idx > 0 {
                sql.push(',');
            }
            sql.push('?');
            values.push(Value::from(iface));
        }
        sql.push(')');
        q.exec_drop(sql, Params::Positional(values))?;
    }
    Ok(())
}

fn record_online_in_tx<Q: Queryable>(
    q: &mut Q,
    agent_id: &str,
    now_ms: u64,
    online_window_ms: u64,
) -> Result<()> {
    let now_v = to_i64(now_ms, "now_ms")?;
    let ongoing: Option<(i64, i64)> = q.exec_first(
        "SELECT id, last_active_ms FROM online_sessions
         WHERE agent_id = :id AND ongoing <> 0 ORDER BY id DESC LIMIT 1",
        params! { "id" => agent_id },
    )?;
    let continues = match ongoing {
        Some((_, last_active)) => {
            now_ms.saturating_sub(to_u64(last_active, "online_sessions.last_active_ms")?)
                <= online_window_ms
        }
        None => false,
    };
    match (continues, ongoing) {
        (true, Some((id, _))) => {
            q.exec_drop(
                "UPDATE online_sessions SET last_active_ms = :now WHERE id = :id",
                params! { "now" => now_v, "id" => id },
            )?;
        }
        _ => {
            q.exec_drop(
                "UPDATE online_sessions SET ongoing = 0, ended_ms = last_active_ms
                 WHERE agent_id = :id AND ongoing <> 0",
                params! { "id" => agent_id },
            )?;
            q.exec_drop(
                "INSERT INTO online_sessions (agent_id, started_ms, ended_ms, last_active_ms, ongoing)
                 VALUES (:id, :now, NULL, :now, 1)",
                params! { "id" => agent_id, "now" => now_v },
            )?;
        }
    }
    Ok(())
}

fn save_service_results_in_tx<Q: Queryable>(
    q: &mut Q,
    agent_id: &str,
    results: &[ServiceResultRow],
) -> Result<()> {
    if results.is_empty() {
        return Ok(());
    }
    let recv_v = to_i64(current_time_ms(), "received_ms")?;
    let mut sql = String::from(
        "INSERT INTO service_results (service_id, agent_id, ok, latency_ms, checked_ms, received_ms) VALUES ",
    );
    let mut values: Vec<Value> = Vec::with_capacity(results.len() * 6);
    for (idx, r) in results.iter().enumerate() {
        if idx > 0 {
            sql.push(',');
        }
        sql.push_str("(?,?,?,?,?,?)");
        let lat_v = r.latency_ms.map(|v| to_i64(v, "latency_ms")).transpose()?;
        let checked_v = to_i64(r.checked_ms, "checked_ms")?;
        values.push(Value::from(r.service_id.as_str()));
        values.push(Value::from(agent_id));
        values.push(Value::from(i64::from(r.ok)));
        values.push(match lat_v {
            Some(v) => Value::from(v),
            None => Value::NULL,
        });
        values.push(Value::from(checked_v));
        values.push(Value::from(recv_v));
    }
    q.exec_drop(sql, Params::Positional(values))?;
    Ok(())
}

fn prune_reports_exec<Q: Queryable>(q: &mut Q, agent_id: &str, keep: usize) -> Result<u64> {
    if keep == 0 {
        return Ok(q
            .exec_iter(
                "DELETE FROM reports WHERE agent_id = :id",
                params! { "id" => agent_id },
            )?
            .affected_rows());
    }
    let cutoff: Option<i64> = q.exec_first(
        "SELECT id FROM reports WHERE agent_id = :id ORDER BY id DESC LIMIT 1 OFFSET :off",
        params! { "id" => agent_id, "off" => keep },
    )?;
    let Some(cutoff_id) = cutoff else {
        return Ok(0);
    };
    Ok(q.exec_iter(
        "DELETE FROM reports WHERE agent_id = :id AND id <= :cutoff",
        params! { "id" => agent_id, "cutoff" => cutoff_id },
    )?
    .affected_rows())
}

fn prune_reports_bytes_exec<Q: Queryable>(
    q: &mut Q,
    agent_id: &str,
    max_bytes: usize,
) -> Result<u64> {
    let rows: Vec<(i64, i64)> = q.exec(
        "SELECT id, OCTET_LENGTH(report_json) FROM reports WHERE agent_id = :id ORDER BY id DESC",
        params! { "id" => agent_id },
    )?;
    let mut used = 0_usize;
    let mut cutoff_id: Option<i64> = None;
    for (id, len) in rows {
        let len = usize::try_from(len.max(0)).unwrap_or(0);
        if used == 0 && len > max_bytes {
            // 至少保留最新一条时由调用方决定，这里与 SQLite 语义一致删除超出上限的旧记录
            used = len;
            continue;
        }
        let next = used.saturating_add(len);
        if next > max_bytes {
            cutoff_id = Some(id);
            break;
        }
        used = next;
    }
    let Some(cutoff) = cutoff_id else {
        return Ok(0);
    };
    Ok(q.exec_iter(
        "DELETE FROM reports WHERE agent_id = :id AND id <= :cutoff",
        params! { "id" => agent_id, "cutoff" => cutoff },
    )?
    .affected_rows())
}

fn take_col<T: mysql::prelude::FromValue>(
    row: &mut mysql::Row,
    index: usize,
    context: &'static str,
) -> Result<T> {
    row.take_opt::<T, _>(index)
        .ok_or(DbError::CorruptData { context })?
        .map_err(|_| DbError::CorruptData { context })
}

fn decode_metadata(mut row: mysql::Row) -> Result<(String, AgentMetadata)> {
    let agent_id: String = take_col(&mut row, 0, "agent_metadata.agent_id")?;
    let display_name: Option<String> = take_col(&mut row, 1, "agent_metadata.display_name")?;
    let tags_json: String = take_col(&mut row, 2, "agent_metadata.tags_json")?;
    let group_name: Option<String> = take_col(&mut row, 3, "agent_metadata.group_name")?;
    let display_index: i64 = take_col(&mut row, 4, "agent_metadata.display_index")?;
    let hide_for_guest: i64 = take_col(&mut row, 5, "agent_metadata.hide_for_guest")?;
    let note: Option<String> = take_col(&mut row, 6, "agent_metadata.note")?;
    let public_note: Option<String> = take_col(&mut row, 7, "agent_metadata.public_note")?;
    let updated_ms: i64 = take_col(&mut row, 8, "agent_metadata.updated_ms")?;
    let region: Option<String> = take_col(&mut row, 9, "agent_metadata.region")?;
    let enable_ddns: i64 = take_col(&mut row, 10, "agent_metadata.enable_ddns")?;
    let ddns_profiles_json: String = take_col(&mut row, 11, "agent_metadata.ddns_profiles_json")?;
    let raw_interval: Option<i64> =
        take_col(&mut row, 12, "agent_metadata.report_interval_seconds")?;
    let tags = serde_json::from_str(&tags_json).map_err(|_| DbError::CorruptData {
        context: "agent_metadata.tags_json",
    })?;
    let ddns_profiles =
        serde_json::from_str(&ddns_profiles_json).map_err(|_| DbError::CorruptData {
            context: "agent_metadata.ddns_profiles_json",
        })?;
    Ok((
        agent_id,
        AgentMetadata {
            display_name,
            tags,
            group_name,
            display_index,
            hide_for_guest: hide_for_guest != 0,
            note,
            public_note,
            region,
            enable_ddns: enable_ddns != 0,
            ddns_profiles,
            report_interval_seconds: raw_interval
                .map(|v| to_u64(v, "agent_metadata.report_interval_seconds"))
                .transpose()?,
            updated_ms: to_u64(updated_ms, "agent_metadata.updated_ms")?,
        },
    ))
}

fn decode_alert_rule(mut row: mysql::Row) -> Result<AlertRule> {
    let id: String = take_col(&mut row, 0, "alert_rules.id")?;
    let name: String = take_col(&mut row, 1, "alert_rules.name")?;
    let enabled: i64 = take_col(&mut row, 2, "alert_rules.enabled")?;
    let rule_type: String = take_col(&mut row, 3, "alert_rules.rule_type")?;
    let params_json: String = take_col(&mut row, 4, "alert_rules.params_json")?;
    let sg: String = take_col(&mut row, 5, "alert_rules.scope_groups_json")?;
    let sa: String = take_col(&mut row, 6, "alert_rules.scope_agents_json")?;
    let ss: String = take_col(&mut row, 7, "alert_rules.scope_services_json")?;
    let ng: String = take_col(&mut row, 8, "alert_rules.notification_group_id")?;
    let cd: i64 = take_col(&mut row, 9, "alert_rules.cooldown_seconds")?;
    let nr: i64 = take_col(&mut row, 10, "alert_rules.notify_recovery")?;
    let created: i64 = take_col(&mut row, 11, "alert_rules.created_at_ms")?;
    let updated: i64 = take_col(&mut row, 12, "alert_rules.updated_at_ms")?;
    Ok(AlertRule {
        id,
        name,
        enabled: enabled != 0,
        rule_type,
        params_json,
        scope_groups: serde_json::from_str(&sg).map_err(|_| DbError::CorruptData {
            context: "alert_rules.scope_groups_json",
        })?,
        scope_agents: serde_json::from_str(&sa).map_err(|_| DbError::CorruptData {
            context: "alert_rules.scope_agents_json",
        })?,
        scope_services: serde_json::from_str(&ss).map_err(|_| DbError::CorruptData {
            context: "alert_rules.scope_services_json",
        })?,
        notification_group_id: ng,
        cooldown_seconds: u32::try_from(cd).map_err(|_| DbError::CorruptData {
            context: "alert_rules.cooldown_seconds",
        })?,
        notify_recovery: nr != 0,
        created_at_ms: to_u64(created, "alert_rules.created_at_ms")?,
        updated_at_ms: to_u64(updated, "alert_rules.updated_at_ms")?,
    })
}

fn decode_alert_state(
    row: (
        String,
        String,
        i64,
        Option<i64>,
        Option<i64>,
        Option<String>,
    ),
) -> Result<AlertState> {
    let (rule_id, target_key, firing, trig, rec, last_value_json) = row;
    Ok(AlertState {
        rule_id,
        target_key,
        firing: firing != 0,
        last_triggered_at_ms: trig
            .map(|v| to_u64(v, "alert_states.last_triggered_at_ms"))
            .transpose()?,
        last_recovered_at_ms: rec
            .map(|v| to_u64(v, "alert_states.last_recovered_at_ms"))
            .transpose()?,
        last_value_json,
    })
}

fn decode_ddns_profile(mut row: mysql::Row) -> Result<DdnsProfile> {
    let id: String = take_col(&mut row, 0, "ddns_profiles.id")?;
    let name: String = take_col(&mut row, 1, "ddns_profiles.name")?;
    let provider: String = take_col(&mut row, 2, "ddns_profiles.provider")?;
    let e4: i64 = take_col(&mut row, 3, "ddns_profiles.enable_ipv4")?;
    let e6: i64 = take_col(&mut row, 4, "ddns_profiles.enable_ipv6")?;
    let mr: i64 = take_col(&mut row, 5, "ddns_profiles.max_retries")?;
    let dom: String = take_col(&mut row, 6, "ddns_profiles.domains_json")?;
    let aid: String = take_col(&mut row, 7, "ddns_profiles.access_id")?;
    let asec: String = take_col(&mut row, 8, "ddns_profiles.access_secret")?;
    let wurl: String = take_col(&mut row, 9, "ddns_profiles.webhook_url")?;
    let wm: i64 = take_col(&mut row, 10, "ddns_profiles.webhook_method")?;
    let wrt: i64 = take_col(&mut row, 11, "ddns_profiles.webhook_request_type")?;
    let wrb: String = take_col(&mut row, 12, "ddns_profiles.webhook_request_body")?;
    let wh: String = take_col(&mut row, 13, "ddns_profiles.webhook_headers")?;
    let s4: String = take_col(&mut row, 14, "ddns_profiles.ipv4_source")?;
    let i4: String = take_col(&mut row, 15, "ddns_profiles.ipv4_interface")?;
    let m4: String = take_col(&mut row, 16, "ddns_profiles.ipv4_match")?;
    let s6: String = take_col(&mut row, 17, "ddns_profiles.ipv6_source")?;
    let i6: String = take_col(&mut row, 18, "ddns_profiles.ipv6_interface")?;
    let m6: String = take_col(&mut row, 19, "ddns_profiles.ipv6_match")?;
    let ns: String = take_col(&mut row, 20, "ddns_profiles.notify_success_group_id")?;
    let nf: String = take_col(&mut row, 21, "ddns_profiles.notify_failure_group_id")?;
    let created: i64 = take_col(&mut row, 22, "ddns_profiles.created_ms")?;
    let updated: i64 = take_col(&mut row, 23, "ddns_profiles.updated_ms")?;
    Ok(DdnsProfile {
        id,
        name,
        provider,
        enable_ipv4: e4 != 0,
        enable_ipv6: e6 != 0,
        max_retries: u32::try_from(mr).map_err(|_| DbError::CorruptData {
            context: "ddns_profiles.max_retries",
        })?,
        domains: serde_json::from_str(&dom).map_err(|_| DbError::CorruptData {
            context: "ddns_profiles.domains_json",
        })?,
        access_id: aid,
        access_secret: asec,
        webhook_url: wurl,
        webhook_method: u8::try_from(wm).map_err(|_| DbError::CorruptData {
            context: "ddns_profiles.webhook_method",
        })?,
        webhook_request_type: u8::try_from(wrt).map_err(|_| DbError::CorruptData {
            context: "ddns_profiles.webhook_request_type",
        })?,
        webhook_request_body: wrb,
        webhook_headers: wh,
        ipv4_source: s4,
        ipv4_interface: i4,
        ipv4_match: m4,
        ipv6_source: s6,
        ipv6_interface: i6,
        ipv6_match: m6,
        notify_success_group_id: ns,
        notify_failure_group_id: nf,
        created_ms: to_u64(created, "ddns_profiles.created_ms")?,
        updated_ms: to_u64(updated, "ddns_profiles.updated_ms")?,
    })
}

fn to_i64(value: u64, field: &'static str) -> Result<i64> {
    i64::try_from(value).map_err(|_| DbError::TimestampOutOfRange { field })
}

fn to_u64(value: i64, context: &'static str) -> Result<u64> {
    u64::try_from(value).map_err(|_| DbError::CorruptData { context })
}

fn current_time_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn utc_day_from_ms(timestamp_ms: u64) -> String {
    let days = i64::try_from(timestamp_ms / DAY_MS).unwrap_or(i64::MAX);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day:02}")
}
