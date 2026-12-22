//! SQLite 驱动
//! SQLite driver

mod ddns;
mod notifications;
mod online;
mod preferences;
mod schema;
mod services;
#[cfg(test)]
mod tests;
mod traffic;

use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use lanx_proto::AgentReport;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, params};

use crate::dsn::parse_dsn;
use crate::error::{DbError, Result};
use crate::store::{
    AgentCredentialMeta, AgentMetadata, AgentMetadataInput, AgentSummary, AlertRule, AlertState,
    DdnsProfile, Driver, NotificationChannel, NotificationGroup, OnlineHistoryData,
    ServiceResultBucket, ServiceResultRow, ServiceTarget, Store, TrafficDay,
};
use crate::{MAX_HISTORY_LIMIT, MAX_REPORT_JSON_BYTES};

/// SQLite 忙等待超时，其他连接持有锁时最多等待这么久
/// SQLite busy timeout; when another connection holds the lock, wait at most this long
const BUSY_TIMEOUT: Duration = Duration::from_millis(5000);

/// WAL 文件大小上限，超过后 SQLite 在检查点截断日志
/// Upper bound for the WAL file size; SQLite truncates the log at a checkpoint once it grows past this
const JOURNAL_SIZE_LIMIT: i64 = 64 * 1024 * 1024;

/// 基于 rusqlite 的 SQLite 驱动
/// SQLite driver backed by rusqlite
#[derive(Debug, Default, Clone, Copy)]
pub struct SqliteDriver;

impl Driver for SqliteDriver {
    fn scheme(&self) -> &'static str {
        "sqlite"
    }

    fn open(&self, dsn: &str) -> Result<Arc<dyn Store>> {
        let parsed = parse_dsn(dsn)?;
        let store = SqliteStore::open(parsed.location)?;
        Ok(Arc::new(store))
    }
}

/// WAL 文件数据库启用的只读连接数量，让并发读与写入事务互不阻塞
/// Number of read-only connections opened for WAL file databases so concurrent reads do not block on the writer
const READER_POOL_SIZE: usize = 4;

/// SQLite 存储：写操作走单一写连接；文件库确认处于 WAL 模式时额外启用只读连接池实现读写分离
/// SQLite store: writes use one writer connection; file databases confirmed to be in WAL mode also open a read-only pool for reader-writer separation
pub struct SqliteStore {
    connection: Mutex<Connection>,
    readers: Vec<Mutex<Connection>>,
    reader_cursor: AtomicUsize,
}

impl fmt::Debug for SqliteStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SqliteStore").finish_non_exhaustive()
    }
}

impl SqliteStore {
    /// 打开数据库，设置连接参数并执行迁移；WAL 文件库迁移完成后建立只读连接池
    /// Open a database, configure the connection and run migrations; open the read-only pool after migrations on WAL file databases
    pub fn open(location: &str) -> Result<Self> {
        // 显式固定打开标志：不启用 URI 解析，连接已由 Mutex 串行化，因此 NO_MUTEX 足够
        // Pin the open flags: URI parsing stays off, and NO_MUTEX suffices because the mutex already serializes the connection
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let connection = Connection::open_with_flags(location, flags)?;
        let wal_enabled = configure(&connection, location)?;
        let mut store = Self {
            connection: Mutex::new(connection),
            readers: Vec::new(),
            reader_cursor: AtomicUsize::new(0),
        };
        store.migrate()?;
        if wal_enabled {
            store.readers = open_reader_pool(location, READER_POOL_SIZE);
        }
        Ok(store)
    }

    fn lock(&self) -> Result<MutexGuard<'_, Connection>> {
        self.connection.lock().map_err(|_| DbError::LockPoisoned)
    }

    /// 获取只读连接锁：WAL 只读连接池可用时轮询分发，否则回退到写连接
    /// Acquire a read connection lock: round-robin across the WAL read-only pool when present, otherwise fall back to the writer
    fn read_lock(&self) -> Result<MutexGuard<'_, Connection>> {
        if self.readers.is_empty() {
            return self.lock();
        }
        let idx = self.reader_cursor.fetch_add(1, Ordering::Relaxed) % self.readers.len();
        self.readers[idx].lock().map_err(|_| DbError::LockPoisoned)
    }
}

impl Store for SqliteStore {
    fn migrate(&self) -> Result<()> {
        let mut connection = self.lock()?;
        run_migrations(&mut connection)
    }

    fn save_report(&self, report: &AgentReport, received_ms: u64) -> Result<()> {
        report.validate().map_err(DbError::InvalidReport)?;
        let report_json = serde_json::to_string(report)?;
        if report_json.len() > MAX_REPORT_JSON_BYTES {
            return Err(DbError::ReportTooLarge {
                size: report_json.len(),
                limit: MAX_REPORT_JSON_BYTES,
            });
        }
        let timestamp_ms = to_i64(report.timestamp_ms, "timestamp_ms")?;
        let received_ms_value = to_i64(received_ms, "received_ms")?;
        let mut connection = self.lock()?;
        let transaction = connection.transaction()?;
        {
            let mut statement = transaction.prepare_cached(schema::UPSERT_AGENT)?;
            statement.execute(params![
                report.agent_id,
                report.hostname,
                report.os,
                report.arch,
                report.agent_version,
                received_ms_value,
                timestamp_ms,
                report_json,
            ])?;
        }
        {
            let mut statement = transaction.prepare_cached(schema::INSERT_REPORT)?;
            statement.execute(params![
                report.agent_id,
                timestamp_ms,
                received_ms_value,
                report_json
            ])?;
        }
        // 流量聚合与报告入库共用一个事务，任一步失败都整体回滚
        // Traffic aggregation shares one transaction with report storage, so a failure in either step rolls back both
        traffic::aggregate(&transaction, report, received_ms)?;
        transaction.commit()?;
        Ok(())
    }

    fn ingest_report(
        &self,
        report: &AgentReport,
        received_ms: u64,
        online_window_ms: u64,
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
        let timestamp_ms = to_i64(report.timestamp_ms, "timestamp_ms")?;
        let received_ms_value = to_i64(received_ms, "received_ms")?;
        let mut connection = self.lock()?;
        let transaction = connection.transaction()?;
        {
            let mut statement = transaction.prepare_cached(schema::UPSERT_AGENT)?;
            statement.execute(params![
                report.agent_id,
                report.hostname,
                report.os,
                report.arch,
                report.agent_version,
                received_ms_value,
                timestamp_ms,
                report_json,
            ])?;
        }
        {
            let mut statement = transaction.prepare_cached(schema::INSERT_REPORT)?;
            statement.execute(params![
                report.agent_id,
                timestamp_ms,
                received_ms_value,
                report_json
            ])?;
        }
        traffic::aggregate(&transaction, report, received_ms)?;
        online::record_in_tx(
            &transaction,
            &report.agent_id,
            received_ms,
            online_window_ms,
        )?;
        if !service_results.is_empty() {
            services::save_results_in_tx(&transaction, &report.agent_id, service_results)?;
        }
        if let Some((keep, max_bytes)) = prune_reports {
            let keep_value = i64::try_from(keep).unwrap_or(i64::MAX);
            let mut statement = transaction.prepare_cached(schema::PRUNE_REPORTS)?;
            statement.execute(params![report.agent_id, keep_value])?;
            prune_reports_to_bytes_in_tx(&transaction, &report.agent_id, max_bytes)?;
        }
        transaction.commit()?;
        Ok(())
    }

    fn list_agents(&self) -> Result<Vec<AgentSummary>> {
        let connection = self.read_lock()?;
        let mut statement = connection.prepare_cached(schema::LIST_AGENTS)?;
        let mut rows = statement.query([])?;
        let mut agents = Vec::new();
        while let Some(row) = rows.next()? {
            agents.push(read_agent_summary(row)?);
        }
        Ok(agents)
    }

    fn find_agent(&self, agent_id: &str) -> Result<Option<AgentSummary>> {
        let connection = self.read_lock()?;
        let mut statement = connection.prepare_cached(schema::SELECT_AGENT)?;
        let mut rows = statement.query([agent_id])?;
        match rows.next()? {
            Some(row) => Ok(Some(read_agent_summary(row)?)),
            None => Ok(None),
        }
    }

    fn latest_report(&self, agent_id: &str) -> Result<Option<AgentReport>> {
        let latest_json: Option<String> = {
            let connection = self.read_lock()?;
            let mut statement = connection.prepare_cached(schema::LATEST_REPORT)?;
            statement
                .query_row([agent_id], |row| row.get(0))
                .optional()?
        };
        let Some(latest_json) = latest_json else {
            return Ok(None);
        };
        let report = serde_json::from_str(&latest_json).map_err(|_| DbError::CorruptData {
            context: "agents.latest_report_json",
        })?;
        Ok(Some(report))
    }

    fn report_history(&self, agent_id: &str, limit: usize) -> Result<Vec<AgentReport>> {
        let limit = limit.min(MAX_HISTORY_LIMIT);
        if limit == 0 {
            return Ok(Vec::new());
        }
        let limit_value = i64::try_from(limit).unwrap_or(i64::MAX);
        let raw_reports: Vec<String> = {
            let connection = self.read_lock()?;
            let mut statement = connection.prepare_cached(schema::REPORT_HISTORY)?;
            let mut rows = statement.query(params![agent_id, limit_value])?;
            let mut items = Vec::new();
            while let Some(row) = rows.next()? {
                items.push(row.get(0)?);
            }
            items
        };
        let mut reports = Vec::with_capacity(raw_reports.len());
        for report_json in raw_reports {
            let report = serde_json::from_str(&report_json).map_err(|_| DbError::CorruptData {
                context: "reports.report_json",
            })?;
            reports.push(report);
        }
        Ok(reports)
    }

    fn report_history_bounded(
        &self,
        agent_id: &str,
        limit: usize,
        max_bytes: usize,
    ) -> Result<Vec<AgentReport>> {
        let limit = limit.min(MAX_HISTORY_LIMIT);
        if limit == 0 || max_bytes == 0 {
            return Ok(Vec::new());
        }
        let limit_value = i64::try_from(limit).unwrap_or(i64::MAX);
        let connection = self.read_lock()?;
        let mut statement = connection.prepare_cached(schema::REPORT_HISTORY)?;
        let mut rows = statement.query(params![agent_id, limit_value])?;
        let mut reports = Vec::new();
        // 预留 JSON 数组的方括号，每条再计入逗号，累计值即紧凑序列化后的长度
        // Reserve the JSON array brackets and count one comma per additional entry, so the total equals the compact serialized length
        let mut used_bytes = 2usize;
        while let Some(row) = rows.next()? {
            let report_json: String = row.get(0)?;
            let separator = if reports.is_empty() { 0 } else { 1 };
            let cost = report_json.len().saturating_add(separator);
            if used_bytes.saturating_add(cost) > max_bytes {
                break;
            }
            used_bytes += cost;
            let report = serde_json::from_str(&report_json).map_err(|_| DbError::CorruptData {
                context: "reports.report_json",
            })?;
            reports.push(report);
        }
        Ok(reports)
    }

    fn prune_agent_reports(&self, agent_id: &str, keep: usize) -> Result<u64> {
        let keep_value = i64::try_from(keep).unwrap_or(i64::MAX);
        let connection = self.lock()?;
        let mut statement = connection.prepare_cached(schema::PRUNE_REPORTS)?;
        let deleted = statement.execute(params![agent_id, keep_value])?;
        Ok(u64::try_from(deleted).unwrap_or(u64::MAX))
    }

    fn prune_agent_reports_to_bytes(&self, agent_id: &str, max_bytes: usize) -> Result<u64> {
        let mut connection = self.lock()?;
        let transaction = connection.transaction()?;
        let deleted = prune_reports_to_bytes_in_tx(&transaction, agent_id, max_bytes)?;
        transaction.commit()?;
        Ok(deleted)
    }

    fn prune_reports_before(&self, before_ms: u64) -> Result<u64> {
        let before_value = i64::try_from(before_ms).unwrap_or(i64::MAX);
        let connection = self.lock()?;
        let mut statement = connection.prepare_cached(schema::PRUNE_REPORTS_BEFORE)?;
        let deleted = statement.execute([before_value])?;
        Ok(u64::try_from(deleted).unwrap_or(u64::MAX))
    }

    fn clear_reports(&self, agent_id: Option<&str>) -> Result<u64> {
        let connection = self.lock()?;
        let deleted = match agent_id {
            Some(id) => {
                let mut statement = connection.prepare_cached(schema::DELETE_AGENT_REPORTS)?;
                statement.execute([id])?
            }
            None => {
                let mut statement = connection.prepare_cached(schema::DELETE_ALL_REPORTS)?;
                statement.execute([])?
            }
        };
        Ok(u64::try_from(deleted).unwrap_or(u64::MAX))
    }

    fn traffic_daily(
        &self,
        agent_id: &str,
        from_day: &str,
        to_day: &str,
        interface: Option<&str>,
    ) -> Result<Vec<TrafficDay>> {
        let connection = self.read_lock()?;
        let mut statement = connection.prepare_cached(schema::SELECT_TRAFFIC_DAILY)?;
        let mut rows = statement.query(params![agent_id, from_day, to_day, interface])?;
        let mut days: Vec<TrafficDay> = Vec::new();
        while let Some(row) = rows.next()? {
            let day: String = row.get(0)?;
            let rx_bytes: i64 = row.get(1)?;
            let tx_bytes: i64 = row.get(2)?;
            let rx_bytes = to_u64(rx_bytes, "traffic_daily.rx_bytes")?;
            let tx_bytes = to_u64(tx_bytes, "traffic_daily.tx_bytes")?;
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
        let connection = self.lock()?;
        let mut statement = connection.prepare_cached(schema::PRUNE_TRAFFIC_DAILY)?;
        let deleted = statement.execute([before_day])?;
        Ok(u64::try_from(deleted).unwrap_or(u64::MAX))
    }

    fn agent_credential_digest(&self, agent_id: &str) -> Result<Option<[u8; 32]>> {
        let connection = self.read_lock()?;
        let mut statement = connection.prepare_cached(schema::SELECT_AGENT_CREDENTIAL_DIGEST)?;
        let digest: Option<Vec<u8>> = statement
            .query_row([agent_id], |row| row.get(0))
            .optional()?;
        match digest {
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
        let now_ms = to_i64(now_ms, "created_at_ms")?;
        let connection = self.lock()?;
        let mut statement = connection.prepare_cached(schema::UPSERT_AGENT_CREDENTIAL)?;
        statement.execute(params![agent_id, digest.as_slice(), now_ms])?;
        Ok(())
    }

    fn upsert_agent_credential_with_token(
        &self,
        agent_id: &str,
        digest: &[u8; 32],
        token: &str,
        created_ms: u64,
    ) -> Result<()> {
        let created_ms = to_i64(created_ms, "created_at_ms")?;
        let connection = self.lock()?;
        let mut statement =
            connection.prepare_cached(schema::UPSERT_AGENT_CREDENTIAL_WITH_TOKEN)?;
        statement.execute(params![agent_id, digest.as_slice(), created_ms, token])?;
        Ok(())
    }

    fn agent_credential_token(&self, agent_id: &str) -> Result<Option<String>> {
        let connection = self.read_lock()?;
        let mut statement = connection.prepare_cached(schema::SELECT_AGENT_CREDENTIAL_TOKEN)?;
        let token: Option<Option<String>> = statement
            .query_row([agent_id], |row| row.get(0))
            .optional()?;
        Ok(token.flatten())
    }

    fn list_agent_credentials(&self) -> Result<Vec<AgentCredentialMeta>> {
        let connection = self.read_lock()?;
        let mut statement = connection.prepare_cached(schema::LIST_AGENT_CREDENTIALS)?;
        let mut rows = statement.query([])?;
        let mut credentials = Vec::new();
        while let Some(row) = rows.next()? {
            let agent_id: String = row.get(0)?;
            let created_at_ms: i64 = row.get(1)?;
            let created_at_ms = to_u64(created_at_ms, "agent_credentials.created_at_ms")?;
            credentials.push(AgentCredentialMeta {
                agent_id,
                created_at_ms,
            });
        }
        Ok(credentials)
    }

    fn remove_agent_credential(&self, agent_id: &str) -> Result<bool> {
        let connection = self.lock()?;
        let mut statement = connection.prepare_cached(schema::DELETE_AGENT_CREDENTIAL)?;
        let deleted = statement.execute([agent_id])?;
        Ok(deleted > 0)
    }

    fn delete_agent_data(&self, agent_id: &str) -> Result<bool> {
        let mut connection = self.lock()?;
        let transaction = connection.transaction()?;
        let mut removed = transaction.execute(schema::DELETE_AGENT_CREDENTIAL, [agent_id])? > 0;
        removed |= transaction.execute(schema::DELETE_AGENT_ROW, [agent_id])? > 0;
        removed |= transaction.execute(schema::DELETE_AGENT_ONLINE_SESSIONS, [agent_id])? > 0;
        removed |= transaction.execute(schema::DELETE_AGENT_SERVICE_RESULTS, [agent_id])? > 0;
        removed |= transaction.execute(schema::DELETE_AGENT_METADATA, [agent_id])? > 0;
        transaction.commit()?;
        Ok(removed)
    }

    fn record_online(&self, agent_id: &str, now_ms: u64, online_window_ms: u64) -> Result<()> {
        let mut connection = self.lock()?;
        online::record(&mut connection, agent_id, now_ms, online_window_ms)
    }

    fn online_history(
        &self,
        agent_id: &str,
        from_ms: u64,
        to_ms: u64,
        now_ms: u64,
        online_window_ms: u64,
    ) -> Result<OnlineHistoryData> {
        let connection = self.read_lock()?;
        online::history(
            &connection,
            agent_id,
            from_ms,
            to_ms,
            now_ms,
            online_window_ms,
        )
    }

    fn prune_online_before(&self, before_ms: u64) -> Result<u64> {
        let connection = self.lock()?;
        online::prune(&connection, before_ms)
    }

    fn record_server_shutdown(&self, ts_ms: u64) -> Result<()> {
        let connection = self.lock()?;
        online::record_server_shutdown(&connection, ts_ms)
    }

    fn record_server_startup(&self, ts_ms: u64) -> Result<()> {
        let connection = self.lock()?;
        online::record_server_startup(&connection, ts_ms)
    }

    fn list_server_downtime_periods(&self, from_ms: u64, to_ms: u64) -> Result<Vec<(u64, u64)>> {
        let connection = self.read_lock()?;
        online::list_server_downtime_periods(&connection, from_ms, to_ms)
    }

    fn list_service_targets(&self) -> Result<Vec<ServiceTarget>> {
        let connection = self.read_lock()?;
        services::list_targets(&connection)
    }

    fn upsert_service_target(&self, target: &ServiceTarget) -> Result<()> {
        let connection = self.lock()?;
        services::upsert_target(&connection, target)
    }

    fn delete_service_target(&self, id: &str) -> Result<bool> {
        let connection = self.lock()?;
        services::delete_target(&connection, id)
    }

    fn save_service_results(&self, agent_id: &str, results: &[ServiceResultRow]) -> Result<()> {
        let mut connection = self.lock()?;
        services::save_results(&mut connection, agent_id, results)
    }

    fn service_results_since(&self, since_ms: u64, limit: usize) -> Result<Vec<ServiceResultRow>> {
        let connection = self.read_lock()?;
        services::results_since(&connection, since_ms, limit)
    }

    fn service_result_buckets_for_agent(
        &self,
        agent_id: &str,
        since_ms: u64,
        bucket_ms: u64,
    ) -> Result<Vec<ServiceResultBucket>> {
        let connection = self.read_lock()?;
        services::result_buckets_for_agent(&connection, agent_id, since_ms, bucket_ms)
    }

    fn prune_service_results_before(&self, before_ms: u64) -> Result<u64> {
        let connection = self.lock()?;
        services::prune_results(&connection, before_ms)
    }

    fn clear_service_results(&self, service_id: Option<&str>) -> Result<u64> {
        let connection = self.lock()?;
        services::clear_results(&connection, service_id)
    }

    fn agent_metadata(&self, agent_id: &str) -> Result<Option<AgentMetadata>> {
        let connection = self.read_lock()?;
        preferences::get_metadata(&connection, agent_id)
    }

    fn list_agent_metadata(&self) -> Result<Vec<(String, AgentMetadata)>> {
        let connection = self.read_lock()?;
        preferences::list_metadata(&connection)
    }

    fn upsert_agent_metadata(
        &self,
        agent_id: &str,
        metadata: &AgentMetadataInput,
    ) -> Result<AgentMetadata> {
        let connection = self.lock()?;
        preferences::upsert_metadata(&connection, agent_id, metadata)
    }

    fn delete_agent_metadata(&self, agent_id: &str) -> Result<bool> {
        let connection = self.lock()?;
        preferences::delete_metadata(&connection, agent_id)
    }

    fn list_agent_groups(&self) -> Result<Vec<String>> {
        let connection = self.read_lock()?;
        preferences::list_groups(&connection)
    }

    fn upsert_agent_group(&self, name: &str, now_ms: u64) -> Result<()> {
        let connection = self.lock()?;
        preferences::upsert_group(&connection, name, now_ms)
    }

    fn delete_agent_group(&self, name: &str) -> Result<bool> {
        let connection = self.lock()?;
        preferences::delete_group(&connection, name)
    }

    fn all_settings(&self) -> Result<BTreeMap<String, String>> {
        let connection = self.read_lock()?;
        preferences::all_settings(&connection)
    }

    fn set_settings(&self, settings: &BTreeMap<String, String>, updated_ms: u64) -> Result<()> {
        let mut connection = self.lock()?;
        preferences::set_settings(&mut connection, settings, updated_ms)
    }

    fn delete_setting(&self, key: &str) -> Result<bool> {
        let connection = self.lock()?;
        preferences::delete_setting(&connection, key)
    }

    fn setting(&self, key: &str) -> Result<Option<String>> {
        let connection = self.read_lock()?;
        preferences::setting(&connection, key)
    }

    fn list_notification_channels(&self) -> Result<Vec<NotificationChannel>> {
        let connection = self.read_lock()?;
        notifications::list_channels(&connection)
    }

    fn upsert_notification_channel(&self, channel: &NotificationChannel) -> Result<()> {
        let connection = self.lock()?;
        notifications::upsert_channel(&connection, channel)
    }

    fn delete_notification_channel(&self, id: &str) -> Result<bool> {
        let connection = self.lock()?;
        notifications::delete_channel(&connection, id)
    }

    fn list_notification_groups(&self) -> Result<Vec<NotificationGroup>> {
        let connection = self.read_lock()?;
        notifications::list_groups(&connection)
    }

    fn upsert_notification_group(&self, group: &NotificationGroup) -> Result<()> {
        let connection = self.lock()?;
        notifications::upsert_group(&connection, group)
    }

    fn delete_notification_group(&self, id: &str) -> Result<bool> {
        let connection = self.lock()?;
        notifications::delete_group(&connection, id)
    }

    fn list_alert_rules(&self) -> Result<Vec<AlertRule>> {
        let connection = self.read_lock()?;
        notifications::list_rules(&connection)
    }

    fn upsert_alert_rule(&self, rule: &AlertRule) -> Result<()> {
        let connection = self.lock()?;
        notifications::upsert_rule(&connection, rule)
    }

    fn delete_alert_rule(&self, id: &str) -> Result<bool> {
        let mut connection = self.lock()?;
        notifications::delete_rule(&mut connection, id)
    }

    fn alert_state(&self, rule_id: &str, target_key: &str) -> Result<Option<AlertState>> {
        let connection = self.read_lock()?;
        notifications::get_state(&connection, rule_id, target_key)
    }

    fn list_alert_states(&self, rule_id: &str) -> Result<Vec<AlertState>> {
        let connection = self.read_lock()?;
        notifications::list_states(&connection, rule_id)
    }

    fn upsert_alert_state(&self, state: &AlertState) -> Result<()> {
        let connection = self.lock()?;
        notifications::upsert_state(&connection, state)
    }

    fn delete_alert_states_by_rule(&self, rule_id: &str) -> Result<u64> {
        let connection = self.lock()?;
        notifications::delete_states_by_rule(&connection, rule_id)
    }

    fn list_ddns_profiles(&self) -> Result<Vec<DdnsProfile>> {
        let connection = self.read_lock()?;
        ddns::list_profiles(&connection)
    }

    fn upsert_ddns_profile(&self, profile: &DdnsProfile) -> Result<()> {
        let connection = self.lock()?;
        ddns::upsert_profile(&connection, profile)
    }

    fn delete_ddns_profiles(&self, ids: &[String]) -> Result<u64> {
        let mut connection = self.lock()?;
        ddns::delete_profiles(&mut connection, ids)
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
        let mut connection = self.lock()?;
        let tx = connection.transaction()?;
        tx.execute(
            "DELETE FROM admin_sessions WHERE expires_at_ms <= ?1",
            params![now_v],
        )?;
        let count: i64 =
            tx.query_row("SELECT COUNT(*) FROM admin_sessions", [], |row| row.get(0))?;
        let count = usize::try_from(count.max(0)).unwrap_or(usize::MAX);
        if count >= max_sessions {
            // 允许已存在同摘要会话覆盖续期，仅新会话受容量限制
            // Allow renewing an existing digest while enforcing the cap on new sessions
            let exists: i64 = tx.query_row(
                "SELECT COUNT(*) FROM admin_sessions WHERE digest = ?1",
                params![digest.as_slice()],
                |row| row.get(0),
            )?;
            if exists == 0 {
                return Ok(false);
            }
        }
        tx.execute(
            "INSERT INTO admin_sessions (digest, expires_at_ms, created_at_ms)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(digest) DO UPDATE SET expires_at_ms = excluded.expires_at_ms",
            params![digest.as_slice(), exp_v, now_v],
        )?;
        tx.commit()?;
        Ok(true)
    }

    fn lookup_session(&self, digest: &[u8; 32], now_ms: u64) -> Result<Option<u64>> {
        let now_v = to_i64(now_ms, "now_ms")?;
        let connection = self.lock()?;
        let _ = connection.execute(
            "DELETE FROM admin_sessions WHERE expires_at_ms <= ?1",
            params![now_v],
        );
        let raw: Option<i64> = connection
            .query_row(
                "SELECT expires_at_ms FROM admin_sessions WHERE digest = ?1 AND expires_at_ms > ?2",
                params![digest.as_slice(), now_v],
                |row| row.get(0),
            )
            .optional()?;
        raw.map(|v| to_u64(v, "admin_sessions.expires_at_ms"))
            .transpose()
    }

    fn delete_session(&self, digest: &[u8; 32]) -> Result<bool> {
        let connection = self.lock()?;
        Ok(connection.execute(
            "DELETE FROM admin_sessions WHERE digest = ?1",
            params![digest.as_slice()],
        )? > 0)
    }

    fn clear_sessions(&self) -> Result<u64> {
        let connection = self.lock()?;
        let deleted = connection.execute("DELETE FROM admin_sessions", [])?;
        Ok(u64::try_from(deleted).unwrap_or(0))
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
        let connection = self.lock()?;
        let changed = connection.execute(
            "INSERT INTO worker_leases (name, owner_id, lease_until_ms)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(name) DO UPDATE SET
               owner_id = excluded.owner_id,
               lease_until_ms = excluded.lease_until_ms
             WHERE worker_leases.lease_until_ms <= ?4 OR worker_leases.owner_id = ?2",
            params![name, owner_id, until_v, now_v],
        )?;
        Ok(changed > 0)
    }

    fn release_lease(&self, name: &str, owner_id: &str) -> Result<()> {
        let connection = self.lock()?;
        connection.execute(
            "DELETE FROM worker_leases WHERE name = ?1 AND owner_id = ?2",
            params![name, owner_id],
        )?;
        Ok(())
    }
}

/// 设置连接级的安全、性能与健壮性参数，返回是否确认启用了 WAL 模式
/// Apply connection-level safety, performance and robustness settings, returning whether WAL mode was confirmed active
fn configure(connection: &Connection, location: &str) -> Result<bool> {
    connection.busy_timeout(BUSY_TIMEOUT)?;
    connection.pragma_update(None, "foreign_keys", "ON")?;
    // 扩大预编译语句缓存容量（留足余量覆盖当前 60+ 条 SQL），避免每次上报反复解析 SQL 占用弱 CPU
    // Raise the prepared statement cache capacity with headroom above the current 60+ queries so repeated reports avoid reparsing SQL on weak CPUs
    connection.set_prepared_statement_cache_capacity(128);
    let _ = connection.pragma_update(None, "temp_store", "MEMORY");
    if location == ":memory:" {
        // 内存库没有 WAL 文件，PRAGMA 的特殊结果没有实际意义，忽略即可
        // An in-memory database has no WAL file, so the special PRAGMA result carries no meaning and is ignored
        let _ = connection.pragma_update(None, "journal_size_limit", JOURNAL_SIZE_LIMIT);
        return Ok(false);
    }
    // 读回 journal_mode 确认 WAL 实际生效，只有确认处于 WAL 模式时才降低 synchronous 为 NORMAL
    // WAL 下 synchronous=NORMAL 可显著减少 fsync 开销并保持崩溃后数据库结构一致，但 OS 级断电时可能丢失最近已提交事务
    // Read back journal_mode to verify WAL actually took effect, and only lower synchronous to NORMAL when WAL is active
    // Under WAL synchronous=NORMAL cuts fsync overhead and keeps the database structurally consistent after a crash, though recent commits may be lost on OS power failure
    let _ = connection.pragma_update(None, "journal_mode", "WAL");
    let journal_mode: String = connection
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .unwrap_or_default();
    let wal_enabled = journal_mode.eq_ignore_ascii_case("wal");
    if wal_enabled {
        let _ = connection.pragma_update(None, "synchronous", "NORMAL");
    }
    // 限制页缓存为 4 MiB，用适度内存换取更少的磁盘读与 CPU 开销
    // Cap the page cache at 4 MiB to trade modest memory for fewer disk reads and lower CPU usage
    let _ = connection.pragma_update(None, "cache_size", -4096);
    connection.pragma_update(None, "journal_size_limit", JOURNAL_SIZE_LIMIT)?;
    Ok(wal_enabled)
}

/// 为 WAL 文件数据库打开只读连接池，打开失败时静默缩容并在全空时回退写连接
/// Open a read-only connection pool for WAL file databases, shrinking gracefully on error and falling back to the writer if empty
fn open_reader_pool(location: &str, count: usize) -> Vec<Mutex<Connection>> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let mut readers = Vec::with_capacity(count);
    for _ in 0..count {
        let Ok(connection) = Connection::open_with_flags(location, flags) else {
            break;
        };
        if connection.busy_timeout(BUSY_TIMEOUT).is_err() {
            break;
        }
        let _ = connection.pragma_update(None, "query_only", "ON");
        let _ = connection.pragma_update(None, "temp_store", "MEMORY");
        let _ = connection.pragma_update(None, "cache_size", -2048);
        connection.set_prepared_statement_cache_capacity(128);
        readers.push(Mutex::new(connection));
    }
    readers
}

/// 按 `PRAGMA user_version` 初始化数据库结构，版本高于程序支持值时返回错误
/// Initialise the database schema according to `PRAGMA user_version`; return an error when the version is newer than this build supports
fn run_migrations(connection: &mut Connection) -> Result<()> {
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let supported = i64::from(schema::SCHEMA_VERSION);
    if version > supported {
        return Err(DbError::SchemaTooNew {
            found: version,
            supported,
        });
    }
    if version < 1 {
        apply_migration(connection, schema::INITIAL_SCHEMA, schema::SCHEMA_VERSION)?;
    } else {
        if version < 2 {
            apply_migration(connection, schema::MIGRATION_V2, 2)?;
        }
        if version < 3 {
            apply_migration(connection, schema::MIGRATION_V3, 3)?;
        }
        if version < 4 {
            apply_migration(connection, schema::MIGRATION_V4, 4)?;
        }
        if version < 5 {
            apply_migration(connection, schema::MIGRATION_V5, 5)?;
        }
        if version < 6 {
            apply_migration(connection, schema::MIGRATION_V6, 6)?;
        }
        if version < 7 {
            apply_migration(connection, schema::MIGRATION_V7, 7)?;
        }
        if version < 8 {
            apply_migration(connection, schema::MIGRATION_V8, 8)?;
        }
    }
    Ok(())
}

/// 在事务内执行一版迁移并写入版本号，失败时回滚
/// Run one migration version in a transaction and record the version, rolling back on failure
fn apply_migration(connection: &mut Connection, sql: &str, version: i32) -> Result<()> {
    let transaction = connection.transaction()?;
    transaction.execute_batch(sql)?;
    transaction.pragma_update(None, "user_version", version)?;
    transaction.commit()?;
    Ok(())
}

/// 把 u64 时间戳转换为 SQLite 的 i64，越界时返回错误
/// Convert a u64 timestamp to SQLite's i64, returning an error on overflow
fn to_i64(value: u64, field: &'static str) -> Result<i64> {
    i64::try_from(value).map_err(|_| DbError::TimestampOutOfRange { field })
}

/// 把数据库中的非负 INTEGER 转换为 u64，负值视为损坏数据
/// Convert a non-negative database INTEGER to u64, treating negative values as corrupt data
fn to_u64(value: i64, context: &'static str) -> Result<u64> {
    u64::try_from(value).map_err(|_| DbError::CorruptData { context })
}

/// 从查询行转换一个 agent 汇总，供列表与单行查询共用
/// Convert one agent summary from a query row, shared by the list and single-row queries
fn read_agent_summary(row: &Row<'_>) -> Result<AgentSummary> {
    let agent_id: String = row.get(0)?;
    let hostname: String = row.get(1)?;
    let os: String = row.get(2)?;
    let arch: String = row.get(3)?;
    let agent_version: String = row.get(4)?;
    let first_seen_ms: i64 = row.get(5)?;
    let last_seen_ms: i64 = row.get(6)?;
    let latest_json: String = row.get(7)?;
    let first_seen_ms = to_u64(first_seen_ms, "agents.first_seen_ms")?;
    let last_seen_ms = to_u64(last_seen_ms, "agents.last_seen_ms")?;
    let latest = serde_json::from_str(&latest_json).map_err(|_| DbError::CorruptData {
        context: "agents.latest_report_json",
    })?;
    Ok(AgentSummary {
        agent_id,
        hostname,
        os,
        arch,
        agent_version,
        first_seen_ms,
        last_seen_ms,
        latest: Some(latest),
    })
}

/// 当前 Unix 毫秒时间戳，系统时钟早于纪元时返回 0
/// Current Unix millisecond timestamp, returning 0 when the system clock is before the epoch
fn current_time_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// 在调用方事务内按字节预算保留某个 agent 最新的上报，返回删除行数
/// Prune reports of one agent to a byte budget inside the caller's transaction, returning the deleted row count
fn prune_reports_to_bytes_in_tx(
    connection: &Connection,
    agent_id: &str,
    max_bytes: usize,
) -> Result<u64> {
    let deleted = if max_bytes == 0 {
        let mut statement = connection.prepare_cached(schema::DELETE_AGENT_REPORTS)?;
        statement.execute([agent_id])?
    } else {
        let budget = i64::try_from(max_bytes).unwrap_or(i64::MAX);
        let cutoff = {
            let mut statement = connection.prepare_cached(schema::REPORT_BYTES_NEWEST_FIRST)?;
            let mut rows = statement.query([agent_id])?;
            let mut kept_bytes: i64 = 0;
            let mut cutoff = None;
            while let Some(row) = rows.next()? {
                let id: i64 = row.get(0)?;
                let bytes: i64 = row.get(1)?;
                kept_bytes = kept_bytes.saturating_add(bytes);
                if kept_bytes > budget {
                    cutoff = Some(id);
                    break;
                }
            }
            cutoff
        };
        match cutoff {
            Some(cutoff) => {
                let mut statement = connection.prepare_cached(schema::PRUNE_REPORTS_BEFORE_ID)?;
                statement.execute(params![agent_id, cutoff])?
            }
            None => 0,
        }
    };
    Ok(u64::try_from(deleted).unwrap_or(u64::MAX))
}
