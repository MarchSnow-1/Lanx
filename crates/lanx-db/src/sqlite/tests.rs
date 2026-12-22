//! SQLite 驱动的单元测试
//! Unit tests for the SQLite driver

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use lanx_proto::{
    AgentReport, CpuMetrics, DiskMetrics, LoadAvg, MemoryMetrics, Metrics, NetworkMetrics,
    SCHEMA_VERSION,
};
use rusqlite::{Connection, params};

use super::{SqliteDriver, SqliteStore};
use crate::error::DbError;
use crate::store::{Driver, Store};
use crate::{
    AgentMetadataInput, DdnsProfile, MAX_HISTORY_LIMIT, OnlineDay, OnlinePeriod, ServiceResultRow,
    ServiceTarget, TrafficDay, open,
};

/// 构造一份合法的示例上报
/// Build one valid example report
fn sample_report(agent_id: &str, timestamp_ms: u64) -> AgentReport {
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
        egress_ipv4: None,
        egress_ipv6: None,
        timestamp_ms,
        metrics: Metrics {
            cpu: CpuMetrics {
                usage_percent: 12.5,
                per_core_percent: vec![10.0, 15.0],
            },
            memory: MemoryMetrics {
                total_bytes: 8 * 1024 * 1024 * 1024,
                used_bytes: 2 * 1024 * 1024 * 1024,
                available_bytes: 6 * 1024 * 1024 * 1024,
                swap_total_bytes: 1024 * 1024 * 1024,
                swap_used_bytes: 0,
            },
            disks: vec![DiskMetrics {
                name: "example-disk".to_owned(),
                mount_point: "/".to_owned(),
                total_bytes: 100_000_000_000,
                used_bytes: 40_000_000_000,
                available_bytes: 60_000_000_000,
                read_bytes: 1_000_000,
                write_bytes: 2_000_000,
                read_bytes_per_sec: 1024.0,
                write_bytes_per_sec: 2048.0,
            }],
            networks: vec![NetworkMetrics {
                interface: "example0".to_owned(),
                mac_address: None,
                ipv4_addrs: Vec::new(),
                ipv6_addrs: Vec::new(),
                rx_bytes: 10_000,
                tx_bytes: 20_000,
                rx_bytes_per_sec: 100.0,
                tx_bytes_per_sec: 200.0,
            }],
            processes: None,
            connections: None,
            load: Some(LoadAvg {
                one: 0.5,
                five: 0.4,
                fifteen: 0.3,
            }),
            uptime_seconds: 86_400,
        },
        service_results: Vec::new(),
    }
}

/// 打开一个独立的内存库
/// Open an isolated in-memory database
fn memory_store() -> SqliteStore {
    SqliteStore::open(":memory:").expect("open in-memory database")
}

#[test]
fn migrate_is_idempotent() {
    let store = memory_store();
    store.migrate().expect("second migration");
    store.migrate().expect("third migration");
    store
        .save_report(&sample_report("example-agent", 1_000), 1_000)
        .expect("save after repeated migrations");
    assert_eq!(store.list_agents().expect("list agents").len(), 1);
}

#[test]
fn driver_opens_memory_database() {
    let driver = SqliteDriver;
    let store = driver
        .open("sqlite://:memory:")
        .expect("open through the driver");
    store.migrate().expect("migrate");
    store
        .save_report(&sample_report("example-agent", 1_000), 1_000)
        .expect("save report");
    assert_eq!(store.list_agents().expect("list agents").len(), 1);
}

#[test]
fn first_and_duplicate_reports_share_one_agent() {
    let store = memory_store();
    let report = sample_report("example-agent", 1_700_000_000_000);
    store.save_report(&report, 1_000).expect("first save");
    store.save_report(&report, 2_000).expect("duplicate save");
    let agents = store.list_agents().expect("list agents");
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0].first_seen_ms, 1_000);
    assert_eq!(agents[0].last_seen_ms, 2_000);
    assert_eq!(agents[0].latest, Some(report.clone()));
    assert_eq!(
        store.report_history("example-agent", 10).expect("history"),
        vec![report.clone(), report]
    );
}

#[test]
fn out_of_order_reports_keep_the_newest_snapshot() {
    let store = memory_store();
    let newer = sample_report("example-agent", 2_000);
    let mut older = sample_report("example-agent", 1_000);
    older.hostname = "example-older-host".to_owned();
    older.os = "example-os".to_owned();
    older.arch = "example-arch".to_owned();
    older.agent_version = "0.0.9".to_owned();
    store.save_report(&newer, 100).expect("save newer report");
    store
        .save_report(&older, 200)
        .expect("save older report later");
    assert_eq!(
        store.latest_report("example-agent").expect("latest report"),
        Some(newer.clone())
    );
    let agents = store.list_agents().expect("list agents");
    assert_eq!(agents[0].latest, Some(newer.clone()));
    assert_eq!(agents[0].hostname, "example-host");
    assert_eq!(agents[0].os, "linux");
    assert_eq!(agents[0].arch, "x86_64");
    assert_eq!(agents[0].agent_version, "0.1.0");
    assert_eq!(agents[0].first_seen_ms, 100);
    assert_eq!(agents[0].last_seen_ms, 200);
    assert_eq!(
        store.report_history("example-agent", 10).expect("history"),
        vec![older, newer]
    );
}

#[test]
fn out_of_order_reports_keep_the_newest_metadata() {
    let store = memory_store();
    let newest = sample_report("example-agent", 3_000);
    let mut middle = sample_report("example-agent", 2_000);
    middle.hostname = "example-middle-host".to_owned();
    middle.agent_version = "0.0.2".to_owned();
    let mut oldest = sample_report("example-agent", 1_000);
    oldest.hostname = "example-oldest-host".to_owned();
    oldest.agent_version = "0.0.1".to_owned();
    store.save_report(&newest, 100).expect("save newest report");
    store
        .save_report(&middle, 200)
        .expect("save middle report later");
    store
        .save_report(&oldest, 300)
        .expect("save oldest report last");
    let summary = store
        .list_agents()
        .expect("list agents")
        .into_iter()
        .next()
        .expect("one agent");
    assert_eq!(summary.hostname, "example-host");
    assert_eq!(summary.agent_version, "0.1.0");
    assert_eq!(summary.latest, Some(newest));
    assert_eq!(summary.first_seen_ms, 100);
    assert_eq!(summary.last_seen_ms, 300);
}

#[test]
fn agent_summary_exposes_metadata() {
    let store = memory_store();
    let report = sample_report("example-agent", 1_700_000_000_000);
    store
        .save_report(&report, 1_700_000_000_100)
        .expect("save report");
    let summary = store
        .list_agents()
        .expect("list agents")
        .into_iter()
        .next()
        .expect("one agent");
    assert_eq!(summary.agent_id, "example-agent");
    assert_eq!(summary.hostname, "example-host");
    assert_eq!(summary.os, "linux");
    assert_eq!(summary.arch, "x86_64");
    assert_eq!(summary.agent_version, "0.1.0");
    assert_eq!(summary.first_seen_ms, 1_700_000_000_100);
    assert_eq!(summary.last_seen_ms, 1_700_000_000_100);
    assert_eq!(summary.latest, Some(report));
}

#[test]
fn list_agents_orders_by_last_seen_descending() {
    let store = memory_store();
    store
        .save_report(&sample_report("example-agent-a", 1_000), 5_000)
        .expect("save agent a");
    store
        .save_report(&sample_report("example-agent-b", 1_000), 9_000)
        .expect("save agent b");
    store
        .save_report(&sample_report("example-agent-c", 1_000), 7_000)
        .expect("save agent c");
    let agent_ids: Vec<String> = store
        .list_agents()
        .expect("list agents")
        .into_iter()
        .map(|agent| agent.agent_id)
        .collect();
    assert_eq!(
        agent_ids,
        ["example-agent-b", "example-agent-c", "example-agent-a"]
    );
}

#[test]
fn missing_agent_returns_empty_results() {
    let store = memory_store();
    assert_eq!(
        store
            .latest_report("example-missing")
            .expect("latest report"),
        None
    );
    assert!(
        store
            .report_history("example-missing", 10)
            .expect("history")
            .is_empty()
    );
    assert!(store.list_agents().expect("list agents").is_empty());
}

#[test]
fn report_history_respects_limits() {
    let store = memory_store();
    let total = MAX_HISTORY_LIMIT + 5;
    for index in 0..total {
        let timestamp = 1_700_000_000_000 + index as u64;
        store
            .save_report(&sample_report("example-agent", timestamp), timestamp)
            .expect("save report");
    }
    assert!(
        store
            .report_history("example-agent", 0)
            .expect("limit 0")
            .is_empty()
    );
    let two = store.report_history("example-agent", 2).expect("limit 2");
    assert_eq!(two.len(), 2);
    assert_eq!(two[0].timestamp_ms, 1_700_000_000_000 + (total - 1) as u64);
    assert_eq!(two[1].timestamp_ms, 1_700_000_000_000 + (total - 2) as u64);
    assert_eq!(
        store
            .report_history("example-agent", usize::MAX)
            .expect("capped limit")
            .len(),
        MAX_HISTORY_LIMIT
    );
}

#[test]
fn prune_agent_reports_keeps_the_newest_entries() {
    let store = memory_store();
    for index in 0..5u64 {
        let timestamp = 1_000 + index;
        store
            .save_report(&sample_report("example-agent", timestamp), timestamp)
            .expect("save report");
    }
    assert_eq!(
        store
            .prune_agent_reports("example-agent", 5)
            .expect("prune with the exact count"),
        0
    );
    assert_eq!(
        store
            .prune_agent_reports("example-agent", 2)
            .expect("prune to two"),
        3
    );
    let history = store.report_history("example-agent", 10).expect("history");
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].timestamp_ms, 1_004);
    assert_eq!(history[1].timestamp_ms, 1_003);
    assert_eq!(
        store
            .prune_agent_reports("example-agent", 10)
            .expect("prune with a larger keep"),
        0
    );
    assert_eq!(
        store
            .prune_agent_reports("example-agent", 0)
            .expect("prune all"),
        2
    );
    assert!(
        store
            .report_history("example-agent", 10)
            .expect("history after prune")
            .is_empty()
    );
    assert_eq!(store.list_agents().expect("list agents").len(), 1);
    assert_eq!(
        store
            .prune_agent_reports("example-missing", 5)
            .expect("prune unknown agent"),
        0
    );
}

#[test]
fn prune_agent_reports_to_bytes_keeps_the_newest_within_budget() {
    let store = memory_store();
    let mut reports = Vec::new();
    let mut sizes = Vec::new();
    for index in 0..3u64 {
        let report = sample_report("example-agent", 1_000 + index);
        sizes.push(
            serde_json::to_string(&report)
                .expect("serialize report")
                .len(),
        );
        store
            .save_report(&report, 1_000 + index)
            .expect("save report");
        reports.push(report);
    }
    let newest = sizes[2];
    let newest_two = sizes[1] + sizes[2];
    let total = sizes[0] + sizes[1] + sizes[2];

    // 预算正好等于全部字节数时不删除
    // Nothing is deleted when the budget equals all stored bytes
    assert_eq!(
        store
            .prune_agent_reports_to_bytes("example-agent", total)
            .expect("prune with the exact total"),
        0
    );
    assert_eq!(
        store
            .report_history("example-agent", 10)
            .expect("history")
            .len(),
        3
    );

    // 预算只够最新两条时删除最旧一条
    // The oldest row is deleted when the budget only covers the newest two
    assert_eq!(
        store
            .prune_agent_reports_to_bytes("example-agent", newest_two)
            .expect("prune to two"),
        1
    );
    let history = store.report_history("example-agent", 10).expect("history");
    assert_eq!(history, vec![reports[2].clone(), reports[1].clone()]);

    // 预算只够最新一条时再删除一条
    // Another row is deleted when the budget only covers the newest one
    assert_eq!(
        store
            .prune_agent_reports_to_bytes("example-agent", newest)
            .expect("prune to one"),
        1
    );
    assert_eq!(
        store.report_history("example-agent", 10).expect("history"),
        vec![reports[2].clone()]
    );

    // 预算小于最新一条时删空
    // Everything is deleted when the budget is below the newest row
    assert_eq!(
        store
            .prune_agent_reports_to_bytes("example-agent", newest - 1)
            .expect("prune below the newest size"),
        1
    );
    assert!(
        store
            .report_history("example-agent", 10)
            .expect("history")
            .is_empty()
    );

    // 未知 agent 与空历史都返回 0
    // An unknown agent and an empty history both return 0
    assert_eq!(
        store
            .prune_agent_reports_to_bytes("example-missing", 1024)
            .expect("prune unknown agent"),
        0
    );
    assert_eq!(
        store
            .prune_agent_reports_to_bytes("example-agent", 1024)
            .expect("prune empty history"),
        0
    );
}

#[test]
fn prune_agent_reports_to_bytes_with_zero_budget_deletes_everything() {
    let store = memory_store();
    for index in 0..3u64 {
        store
            .save_report(
                &sample_report("example-agent", 1_000 + index),
                1_000 + index,
            )
            .expect("save report");
    }
    assert_eq!(
        store
            .prune_agent_reports_to_bytes("example-agent", 0)
            .expect("prune with a zero budget"),
        3
    );
    assert!(
        store
            .report_history("example-agent", 10)
            .expect("history")
            .is_empty()
    );
    assert_eq!(store.list_agents().expect("list agents").len(), 1);
}

#[test]
fn prune_agent_reports_to_bytes_counts_utf8_bytes() {
    let store = memory_store();
    let mut report = sample_report("example-agent", 1_000);
    report.hostname = "example-höst".to_owned();
    let json = serde_json::to_string(&report).expect("serialize report");
    let byte_len = json.len();
    let char_len = json.chars().count();
    assert!(char_len < byte_len);
    store.save_report(&report, 1_000).expect("save report");
    // 预算取字符数：按字节计算时最新一条已超出，应被删除
    // Budget set to the character count: with byte accounting the newest row is already over budget and is deleted
    assert_eq!(
        store
            .prune_agent_reports_to_bytes("example-agent", char_len)
            .expect("prune with a character-sized budget"),
        1
    );
    assert!(
        store
            .report_history("example-agent", 10)
            .expect("history")
            .is_empty()
    );
}

#[test]
fn invalid_reports_are_rejected() {
    let store = memory_store();
    let report = sample_report("example agent", 1_000);
    assert!(matches!(
        store.save_report(&report, 1_000),
        Err(DbError::InvalidReport(_))
    ));

    let report = sample_report("example-agent", 0);
    assert!(matches!(
        store.save_report(&report, 1_000),
        Err(DbError::InvalidReport(_))
    ));

    let mut report = sample_report("example-agent", 1_000);
    report.metrics.cpu.usage_percent = f64::NAN;
    assert!(matches!(
        store.save_report(&report, 1_000),
        Err(DbError::InvalidReport(_))
    ));

    assert!(store.list_agents().expect("list agents").is_empty());
}

#[test]
fn timestamps_beyond_i64_are_rejected() {
    let store = memory_store();
    let oversized = i64::MAX as u64 + 1;
    let report = sample_report("example-agent", oversized);
    assert!(matches!(
        store.save_report(&report, 1_000),
        Err(DbError::TimestampOutOfRange {
            field: "timestamp_ms"
        })
    ));
    let report = sample_report("example-agent", 1_000);
    assert!(matches!(
        store.save_report(&report, oversized),
        Err(DbError::TimestampOutOfRange {
            field: "received_ms"
        })
    ));
    assert!(store.list_agents().expect("list agents").is_empty());
}

#[test]
fn injection_style_agent_id_is_rejected_without_side_effects() {
    let store = memory_store();
    let hostile = "example' OR '1'='1";
    let report = sample_report(hostile, 1_000);
    assert!(matches!(
        store.save_report(&report, 1_000),
        Err(DbError::InvalidReport(_))
    ));
    assert!(store.list_agents().expect("list agents").is_empty());
    assert_eq!(store.latest_report(hostile).expect("latest report"), None);
    assert!(
        store
            .report_history(hostile, 10)
            .expect("history")
            .is_empty()
    );

    let mut report = sample_report("example-agent", 1_000);
    report.hostname = hostile.to_owned();
    store
        .save_report(&report, 1_000)
        .expect("save report with SQL metacharacters in hostname");
    assert_eq!(
        store.list_agents().expect("list agents")[0].hostname,
        hostile
    );
}

#[test]
fn store_is_send_and_sync_and_shared_between_threads() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<SqliteStore>();
    assert_send_sync::<Arc<dyn Store>>();

    let store: Arc<dyn Store> = Arc::new(memory_store());
    let mut handles = Vec::new();
    for worker in 0..4u64 {
        let store = Arc::clone(&store);
        handles.push(std::thread::spawn(move || {
            for step in 0..10u64 {
                let timestamp = 1_000 + worker * 100 + step;
                store
                    .save_report(&sample_report("example-agent", timestamp), timestamp)
                    .expect("save from worker thread");
            }
        }));
    }
    for handle in handles {
        handle.join().expect("join worker thread");
    }
    assert_eq!(
        store
            .report_history("example-agent", MAX_HISTORY_LIMIT)
            .expect("history")
            .len(),
        40
    );
    assert_eq!(store.list_agents().expect("list agents").len(), 1);
}

/// 临时目录守卫，测试结束后删除目录
/// Temporary directory guard that removes the directory after the test
struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "lanx-db-example-{}-{nanos}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).expect("create temporary directory");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// 把文件路径转换为测试用 DSN，路径分隔符统一为 `/`
/// Turn a file path into a test DSN with `/` as the separator
fn sqlite_dsn(path: &Path) -> String {
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

#[test]
fn file_database_persists_and_uses_wal() {
    let directory = TempDir::new();
    let path = directory.path().join("lanx.db");
    let dsn = sqlite_dsn(&path);
    let report = sample_report("example-agent", 1_700_000_000_000);

    {
        let store = open(&dsn).expect("open file database");
        store.migrate().expect("migrate existing database");
        store
            .save_report(&report, 1_700_000_000_100)
            .expect("save report");
        assert_eq!(store.list_agents().expect("list agents").len(), 1);
    }

    {
        let connection = Connection::open(&path).expect("open raw connection");
        let mode: String = connection
            .pragma_query_value(None, "journal_mode", |row| row.get(0))
            .expect("read journal mode");
        assert_eq!(mode.to_ascii_lowercase(), "wal");
    }

    {
        let store = open(&dsn).expect("reopen file database");
        let agents = store.list_agents().expect("list agents after reopen");
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].latest, Some(report.clone()));
        assert_eq!(
            store
                .report_history("example-agent", 10)
                .expect("history after reopen")
                .len(),
            1
        );
    }

    {
        let connection = Connection::open(&path).expect("open raw connection");
        connection
            .execute(
                "UPDATE agents SET latest_report_json = 'example-corrupt-json'",
                [],
            )
            .expect("corrupt latest report");
    }

    let store = open(&dsn).expect("reopen corrupted database");
    assert!(matches!(
        store.list_agents(),
        Err(DbError::CorruptData { .. })
    ));
}

#[test]
fn file_database_limits_the_wal_size() {
    let directory = TempDir::new();
    let path = directory.path().join("lanx.db");
    let location = path.to_string_lossy();
    let store = SqliteStore::open(&location).expect("open file database");
    let connection = store.connection.lock().expect("lock connection");
    let limit: i64 = connection
        .pragma_query_value(None, "journal_size_limit", |row| row.get(0))
        .expect("read journal size limit");
    assert_eq!(limit, 67_108_864);
}

#[test]
fn newer_schema_version_is_rejected() {
    let directory = TempDir::new();
    let path = directory.path().join("lanx.db");
    {
        let connection = Connection::open(&path).expect("open raw connection");
        connection
            .pragma_update(None, "user_version", 99)
            .expect("set schema version");
    }
    let dsn = sqlite_dsn(&path);
    assert!(matches!(
        open(&dsn),
        Err(DbError::SchemaTooNew { found: 99, .. })
    ));
}

// 协调世界时午夜前 1 毫秒的接收时刻
// One millisecond before UTC midnight
const RECEIVED_BEFORE_UTC_MIDNIGHT: u64 = 1_700_006_399_999;
// 协调世界时午夜整的接收时刻
// Exactly UTC midnight
const RECEIVED_AT_UTC_MIDNIGHT: u64 = 1_700_006_400_000;
const DAY_2023_11_14: &str = "2023-11-14";
const DAY_2023_11_15: &str = "2023-11-15";
const ANY_DAY_FROM: &str = "1970-01-01";
const ANY_DAY_TO: &str = "9999-12-31";

/// 构造指定网络接口、运行时长与时间戳的示例上报
/// Build an example report with the given network interfaces, uptime and timestamp
fn traffic_report(
    agent_id: &str,
    timestamp_ms: u64,
    uptime_seconds: u64,
    networks: &[(&str, u64, u64)],
) -> AgentReport {
    let mut report = sample_report(agent_id, timestamp_ms);
    report.metrics.uptime_seconds = uptime_seconds;
    report.metrics.networks = networks
        .iter()
        .map(|(interface, rx_bytes, tx_bytes)| NetworkMetrics {
            interface: (*interface).to_owned(),
            mac_address: None,
            ipv4_addrs: Vec::new(),
            ipv6_addrs: Vec::new(),
            rx_bytes: *rx_bytes,
            tx_bytes: *tx_bytes,
            rx_bytes_per_sec: 0.0,
            tx_bytes_per_sec: 0.0,
        })
        .collect();
    report
}

/// 读取一个 agent 的全部按日流量
/// Read all daily traffic of one agent
fn all_traffic(store: &SqliteStore, agent_id: &str) -> Vec<TrafficDay> {
    store
        .traffic_daily(agent_id, ANY_DAY_FROM, ANY_DAY_TO, None)
        .expect("query traffic")
}

#[test]
fn traffic_aggregation_records_deltas_after_the_first_report() {
    let store = memory_store();
    store
        .save_report(
            &traffic_report("example-agent", 1_000, 100, &[("example0", 1_000, 2_000)]),
            RECEIVED_BEFORE_UTC_MIDNIGHT,
        )
        .expect("save first report");
    assert!(all_traffic(&store, "example-agent").is_empty());
    store
        .save_report(
            &traffic_report("example-agent", 2_000, 200, &[("example0", 1_500, 2_500)]),
            RECEIVED_BEFORE_UTC_MIDNIGHT,
        )
        .expect("save second report");
    assert_eq!(
        all_traffic(&store, "example-agent"),
        vec![TrafficDay {
            day: DAY_2023_11_14.to_owned(),
            rx_bytes: 500,
            tx_bytes: 500,
        }]
    );
}

#[test]
fn traffic_aggregation_resets_on_counter_or_uptime_regression() {
    let store = memory_store();
    for (timestamp, uptime, rx, tx) in [
        (1_000, 100, 1_000, 1_000),
        (2_000, 200, 1_500, 1_500),
        (3_000, 300, 100, 100),
        (4_000, 50, 300, 300),
        (5_000, 400, 500, 500),
    ] {
        store
            .save_report(
                &traffic_report("example-agent", timestamp, uptime, &[("example0", rx, tx)]),
                RECEIVED_BEFORE_UTC_MIDNIGHT,
            )
            .expect("save report");
    }
    assert_eq!(
        all_traffic(&store, "example-agent"),
        vec![TrafficDay {
            day: DAY_2023_11_14.to_owned(),
            rx_bytes: 700,
            tx_bytes: 700,
        }]
    );
}

#[test]
fn traffic_aggregation_skips_out_of_order_reports() {
    let store = memory_store();
    store
        .save_report(
            &traffic_report("example-agent", 2_000, 200, &[("example0", 1_000, 1_000)]),
            RECEIVED_BEFORE_UTC_MIDNIGHT,
        )
        .expect("save baseline");
    store
        .save_report(
            &traffic_report("example-agent", 1_000, 100, &[("example0", 5_000, 5_000)]),
            RECEIVED_BEFORE_UTC_MIDNIGHT,
        )
        .expect("save out-of-order report");
    store
        .save_report(
            &traffic_report("example-agent", 3_000, 300, &[("example0", 1_200, 1_200)]),
            RECEIVED_BEFORE_UTC_MIDNIGHT,
        )
        .expect("save next report");
    assert_eq!(
        all_traffic(&store, "example-agent"),
        vec![TrafficDay {
            day: DAY_2023_11_14.to_owned(),
            rx_bytes: 200,
            tx_bytes: 200,
        }]
    );
}

#[test]
fn traffic_aggregation_drops_state_for_missing_interfaces() {
    let store = memory_store();
    store
        .save_report(
            &traffic_report(
                "example-agent",
                1_000,
                100,
                &[("example0", 1_000, 1_000), ("example1", 1_000, 1_000)],
            ),
            RECEIVED_BEFORE_UTC_MIDNIGHT,
        )
        .expect("save baseline");
    store
        .save_report(
            &traffic_report("example-agent", 2_000, 200, &[("example0", 1_100, 1_100)]),
            RECEIVED_BEFORE_UTC_MIDNIGHT,
        )
        .expect("save report without example1");
    store
        .save_report(
            &traffic_report(
                "example-agent",
                3_000,
                300,
                &[("example0", 1_200, 1_200), ("example1", 9_000, 9_000)],
            ),
            RECEIVED_BEFORE_UTC_MIDNIGHT,
        )
        .expect("save report with example1 again");
    assert_eq!(
        all_traffic(&store, "example-agent"),
        vec![TrafficDay {
            day: DAY_2023_11_14.to_owned(),
            rx_bytes: 200,
            tx_bytes: 200,
        }]
    );
}

#[test]
fn traffic_aggregation_uses_the_utc_day_of_received_ms() {
    let store = memory_store();
    store
        .save_report(
            &traffic_report("example-agent", 1_000, 100, &[("example0", 1_000, 1_000)]),
            RECEIVED_BEFORE_UTC_MIDNIGHT,
        )
        .expect("save baseline");
    store
        .save_report(
            &traffic_report("example-agent", 2_000, 200, &[("example0", 1_500, 1_500)]),
            RECEIVED_AT_UTC_MIDNIGHT,
        )
        .expect("save report at midnight");
    assert_eq!(
        all_traffic(&store, "example-agent"),
        vec![TrafficDay {
            day: DAY_2023_11_15.to_owned(),
            rx_bytes: 500,
            tx_bytes: 500,
        }]
    );
    assert!(
        store
            .traffic_daily("example-agent", DAY_2023_11_14, DAY_2023_11_14, None)
            .expect("query previous day")
            .is_empty()
    );
}

#[test]
fn traffic_daily_filters_by_interface_and_range() {
    let store = memory_store();
    store
        .save_report(
            &traffic_report(
                "example-agent",
                1_000,
                100,
                &[("example0", 1_000, 1_000), ("example1", 1_000, 1_000)],
            ),
            RECEIVED_BEFORE_UTC_MIDNIGHT,
        )
        .expect("save baseline");
    store
        .save_report(
            &traffic_report(
                "example-agent",
                2_000,
                200,
                &[("example0", 1_500, 1_500), ("example1", 1_200, 1_200)],
            ),
            RECEIVED_BEFORE_UTC_MIDNIGHT,
        )
        .expect("save deltas");
    assert_eq!(
        all_traffic(&store, "example-agent"),
        vec![TrafficDay {
            day: DAY_2023_11_14.to_owned(),
            rx_bytes: 700,
            tx_bytes: 700,
        }]
    );
    assert_eq!(
        store
            .traffic_daily(
                "example-agent",
                DAY_2023_11_14,
                DAY_2023_11_14,
                Some("example0")
            )
            .expect("filter by interface"),
        vec![TrafficDay {
            day: DAY_2023_11_14.to_owned(),
            rx_bytes: 500,
            tx_bytes: 500,
        }]
    );
    assert!(
        store
            .traffic_daily("example-agent", DAY_2023_11_15, DAY_2023_11_15, None)
            .expect("query outside the range")
            .is_empty()
    );
    assert!(
        store
            .traffic_daily("example-agent", DAY_2023_11_15, DAY_2023_11_14, None)
            .expect("query a reversed range")
            .is_empty()
    );
    assert!(
        store
            .traffic_daily("example-missing", DAY_2023_11_14, DAY_2023_11_14, None)
            .expect("query an unknown agent")
            .is_empty()
    );
}

#[test]
fn traffic_daily_skips_loopback_interfaces() {
    let store = memory_store();
    store
        .save_report(
            &traffic_report(
                "example-agent",
                1_000,
                100,
                &[
                    ("example0", 1_000, 1_000),
                    ("lo", 1_000, 1_000),
                    ("lo0", 1_000, 1_000),
                    ("Loopback Pseudo-Interface 1", 1_000, 1_000),
                ],
            ),
            RECEIVED_BEFORE_UTC_MIDNIGHT,
        )
        .expect("save baseline");
    store
        .save_report(
            &traffic_report(
                "example-agent",
                7_000,
                106,
                &[
                    ("example0", 1_500, 1_200),
                    ("lo", 9_000, 9_000),
                    ("lo0", 9_000, 9_000),
                    ("Loopback Pseudo-Interface 1", 9_000, 9_000),
                ],
            ),
            RECEIVED_BEFORE_UTC_MIDNIGHT,
        )
        .expect("save deltas");
    assert_eq!(
        all_traffic(&store, "example-agent"),
        vec![TrafficDay {
            day: DAY_2023_11_14.to_owned(),
            rx_bytes: 500,
            tx_bytes: 200,
        }]
    );
}

#[test]
fn traffic_daily_resets_baseline_when_uptime_jumps_from_mixed_hosts() {
    let store = memory_store();
    // 模拟两台主机共用同一 agent_id 交替上报：一台 uptime 较长且流量较大，另一台较短且流量较小
    // Simulate two hosts alternating under the same agent_id: one with longer uptime and larger counters, one with shorter uptime and smaller counters
    store
        .save_report(
            &traffic_report(
                "example-agent",
                1_000,
                10_000,
                &[("example0", 1_000_000, 1_000_000)],
            ),
            RECEIVED_BEFORE_UTC_MIDNIGHT,
        )
        .expect("save host a baseline");
    store
        .save_report(
            &traffic_report("example-agent", 7_000, 200, &[("example0", 10_000, 10_000)]),
            RECEIVED_BEFORE_UTC_MIDNIGHT,
        )
        .expect("save host b report");
    store
        .save_report(
            &traffic_report(
                "example-agent",
                13_000,
                10_012,
                &[("example0", 1_000_500, 1_000_500)],
            ),
            RECEIVED_BEFORE_UTC_MIDNIGHT,
        )
        .expect("save host a second report");
    assert!(all_traffic(&store, "example-agent").is_empty());
}

#[test]
fn prune_traffic_before_removes_older_days() {
    let store = memory_store();
    store
        .save_report(
            &traffic_report("example-agent", 1_000, 100, &[("example0", 1_000, 1_000)]),
            RECEIVED_BEFORE_UTC_MIDNIGHT,
        )
        .expect("save baseline");
    store
        .save_report(
            &traffic_report("example-agent", 2_000, 200, &[("example0", 1_500, 1_500)]),
            RECEIVED_BEFORE_UTC_MIDNIGHT,
        )
        .expect("save day 14 delta");
    store
        .save_report(
            &traffic_report("example-agent", 3_000, 300, &[("example0", 1_800, 1_800)]),
            RECEIVED_AT_UTC_MIDNIGHT,
        )
        .expect("save day 15 delta");
    let days = all_traffic(&store, "example-agent");
    assert_eq!(
        days.iter()
            .map(|entry| entry.day.as_str())
            .collect::<Vec<_>>(),
        [DAY_2023_11_14, DAY_2023_11_15]
    );
    assert_eq!(
        store
            .prune_traffic_before(DAY_2023_11_15)
            .expect("prune day 14"),
        1
    );
    assert_eq!(
        all_traffic(&store, "example-agent"),
        vec![TrafficDay {
            day: DAY_2023_11_15.to_owned(),
            rx_bytes: 300,
            tx_bytes: 300,
        }]
    );
    assert_eq!(
        store
            .prune_traffic_before(DAY_2023_11_15)
            .expect("prune again"),
        0
    );
    assert_eq!(
        store
            .prune_traffic_before("9999-12-31")
            .expect("prune everything"),
        1
    );
    assert!(all_traffic(&store, "example-agent").is_empty());
}

#[test]
fn traffic_aggregation_saturates_instead_of_panicking() {
    let store = memory_store();
    store
        .save_report(
            &traffic_report(
                "example-agent",
                1_000,
                100,
                &[("example0", u64::MAX, u64::MAX)],
            ),
            RECEIVED_BEFORE_UTC_MIDNIGHT,
        )
        .expect("save saturated counters");
    assert!(all_traffic(&store, "example-agent").is_empty());
    {
        let connection = store.connection.lock().expect("lock connection");
        connection
            .execute(
                "UPDATE traffic_state SET rx_bytes = ?1, tx_bytes = ?1 WHERE agent_id = ?2 AND interface = ?3",
                params![i64::MAX - 10, "example-agent", "example0"],
            )
            .expect("lower the baseline");
        connection
            .execute(
                "INSERT INTO traffic_daily (agent_id, day, interface, rx_bytes, tx_bytes) VALUES (?1, ?2, ?3, ?4, ?4)",
                params!["example-agent", DAY_2023_11_14, "example0", i64::MAX],
            )
            .expect("insert a saturated daily row");
    }
    store
        .save_report(
            &traffic_report(
                "example-agent",
                2_000,
                200,
                &[("example0", u64::MAX, u64::MAX)],
            ),
            RECEIVED_BEFORE_UTC_MIDNIGHT,
        )
        .expect("save saturated delta");
    assert_eq!(
        all_traffic(&store, "example-agent"),
        vec![TrafficDay {
            day: DAY_2023_11_14.to_owned(),
            rx_bytes: i64::MAX as u64,
            tx_bytes: i64::MAX as u64,
        }]
    );
}

#[test]
fn traffic_aggregation_failure_rolls_back_the_report() {
    let store = memory_store();
    let first = traffic_report("example-agent", 1_000, 100, &[("example0", 1_000, 1_000)]);
    store
        .save_report(&first, RECEIVED_BEFORE_UTC_MIDNIGHT)
        .expect("save first report");
    {
        let connection = store.connection.lock().expect("lock connection");
        connection
            .execute(
                "UPDATE traffic_state SET rx_bytes = -1 WHERE agent_id = ?1 AND interface = ?2",
                params!["example-agent", "example0"],
            )
            .expect("corrupt the baseline");
    }
    let second = traffic_report("example-agent", 2_000, 200, &[("example0", 1_500, 1_500)]);
    assert!(matches!(
        store.save_report(&second, RECEIVED_BEFORE_UTC_MIDNIGHT + 1_000),
        Err(DbError::CorruptData { .. })
    ));
    assert_eq!(
        store
            .report_history("example-agent", 10)
            .expect("history")
            .len(),
        1
    );
    assert!(all_traffic(&store, "example-agent").is_empty());
    let agents = store.list_agents().expect("list agents");
    assert_eq!(agents[0].last_seen_ms, RECEIVED_BEFORE_UTC_MIDNIGHT);
    assert_eq!(agents[0].latest, Some(first));
}

#[test]
fn agent_credentials_round_trip_and_keep_the_first_creation_time() {
    let store = memory_store();
    let first = [0x11u8; 32];
    let second = [0x22u8; 32];

    assert_eq!(
        store
            .agent_credential_digest("example-agent")
            .expect("read a missing credential"),
        None
    );
    store
        .upsert_agent_credential("example-agent", &first, 1_000)
        .expect("insert the credential");
    assert_eq!(
        store
            .agent_credential_digest("example-agent")
            .expect("read the credential"),
        Some(first)
    );
    let listed = store.list_agent_credentials().expect("list credentials");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].agent_id, "example-agent");
    assert_eq!(listed[0].created_at_ms, 1_000);

    store
        .upsert_agent_credential("example-agent", &second, 2_000)
        .expect("rotate the credential");
    assert_eq!(
        store
            .agent_credential_digest("example-agent")
            .expect("read the rotated credential"),
        Some(second)
    );
    assert_eq!(
        store.list_agent_credentials().expect("list credentials")[0].created_at_ms,
        1_000
    );

    assert!(
        store
            .remove_agent_credential("example-agent")
            .expect("remove the credential")
    );
    assert!(
        !store
            .remove_agent_credential("example-agent")
            .expect("remove a missing credential")
    );
    assert_eq!(
        store
            .agent_credential_digest("example-agent")
            .expect("read the removed credential"),
        None
    );
}

#[test]
fn deleting_agent_data_removes_the_credential_reports_and_traffic() {
    let store = memory_store();
    let first_received = 1_700_000_000_000u64;
    let next_day_received = first_received + 86_400_000;

    let mut first = sample_report("example-agent", 1_000);
    first.metrics.networks[0].rx_bytes = 1_000;
    first.metrics.networks[0].tx_bytes = 2_000;
    store
        .save_report(&first, first_received)
        .expect("save the first report");

    let mut second = sample_report("example-agent", 2_000);
    second.metrics.uptime_seconds += 100;
    second.metrics.networks[0].rx_bytes = 1_500;
    second.metrics.networks[0].tx_bytes = 2_600;
    store
        .save_report(&second, next_day_received)
        .expect("save the second report");

    store
        .upsert_agent_credential("example-agent", &[0x33u8; 32], 3_000)
        .expect("insert the credential");
    store
        .record_online("example-agent", 10_000, 60_000)
        .expect("record an online session");
    store
        .save_service_results(
            "example-agent",
            &[example_result("svc-example", 10_000, true)],
        )
        .expect("save a service result");
    store
        .upsert_agent_metadata(
            "example-agent",
            &AgentMetadataInput {
                tags: vec!["example".to_owned()],
                ..AgentMetadataInput::default()
            },
        )
        .expect("save agent metadata");
    assert_eq!(
        store
            .traffic_daily("example-agent", "1970-01-01", "2100-01-01", None)
            .expect("traffic rows")
            .len(),
        1
    );

    assert!(
        store
            .delete_agent_data("example-agent")
            .expect("delete the agent data")
    );
    assert_eq!(
        store
            .agent_credential_digest("example-agent")
            .expect("read the deleted credential"),
        None
    );
    assert!(store.list_agents().expect("list agents").is_empty());
    assert!(
        store
            .report_history("example-agent", 10)
            .expect("history")
            .is_empty()
    );
    assert!(
        store
            .traffic_daily("example-agent", "1970-01-01", "2100-01-01", None)
            .expect("traffic rows after deletion")
            .is_empty()
    );
    assert!(
        store
            .online_history("example-agent", 0, 20_000, 20_000, 60_000)
            .expect("online history after deletion")
            .periods
            .is_empty()
    );
    assert!(
        store
            .service_results_since(0, 100)
            .expect("service results after deletion")
            .is_empty()
    );
    assert!(
        store
            .list_agent_metadata()
            .expect("metadata after deletion")
            .is_empty()
    );
    assert!(
        !store
            .delete_agent_data("example-agent")
            .expect("delete missing agent data")
    );
}

#[test]
fn a_malformed_credential_digest_is_reported_as_corrupt() {
    let store = memory_store();
    {
        let connection = store.connection.lock().expect("lock connection");
        connection
            .execute(
                "INSERT INTO agent_credentials (agent_id, token_digest, created_at_ms) VALUES (?1, ?2, ?3)",
                params!["example-agent", vec![0u8; 16], 1_i64],
            )
            .expect("insert the malformed digest");
    }
    assert!(matches!(
        store.agent_credential_digest("example-agent"),
        Err(DbError::CorruptData { .. })
    ));
}

/// 读取一个 agent 的在线会话行，按 id 升序，字段为起点、终点、最后活跃与 ongoing
/// Read the online session rows of one agent in ascending id order as start, end, last active and ongoing
fn online_session_rows(store: &SqliteStore, agent_id: &str) -> Vec<(i64, Option<i64>, i64, i64)> {
    let connection = store.connection.lock().expect("lock connection");
    let mut statement = connection
        .prepare("SELECT started_ms, ended_ms, last_active_ms, ongoing FROM online_sessions WHERE agent_id = ?1 ORDER BY id ASC")
        .expect("prepare session query");
    let rows = statement
        .query_map([agent_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .expect("query sessions");
    rows.map(|row| row.expect("read session row")).collect()
}

/// 构造一个示例服务目标
/// Build one example service target
fn example_target(id: &str) -> ServiceTarget {
    ServiceTarget {
        id: id.to_owned(),
        name: "example-service".to_owned(),
        kind: "https".to_owned(),
        target: "https://example.com/health".to_owned(),
        interval_seconds: 60,
        timeout_ms: 3_000,
        enabled: true,
        groups: Vec::new(),
        agents: Vec::new(),
        created_ms: 1_000,
        updated_ms: 2_000,
    }
}

/// 构造一条示例服务结果
/// Build one example service result
fn example_result(service_id: &str, checked_ms: u64, ok: bool) -> ServiceResultRow {
    ServiceResultRow {
        service_id: service_id.to_owned(),
        agent_id: "example-agent".to_owned(),
        ok,
        latency_ms: Some(42),
        checked_ms,
    }
}

#[test]
fn record_online_continues_or_restarts_sessions_by_window() {
    let store = memory_store();
    store
        .record_online("example-agent", 1_000, 5_000)
        .expect("first report");
    store
        .record_online("example-agent", 4_000, 5_000)
        .expect("report within the window");
    assert_eq!(
        online_session_rows(&store, "example-agent"),
        vec![(1_000, None, 4_000, 1)]
    );
    store
        .record_online("example-agent", 9_000, 5_000)
        .expect("report at the window boundary");
    assert_eq!(
        online_session_rows(&store, "example-agent"),
        vec![(1_000, None, 9_000, 1)]
    );
    store
        .record_online("example-agent", 20_000, 5_000)
        .expect("report after the window");
    assert_eq!(
        online_session_rows(&store, "example-agent"),
        vec![(1_000, Some(9_000), 9_000, 0), (20_000, None, 20_000, 1)]
    );
}

#[test]
fn online_history_clips_sessions_to_the_query_window() {
    let store = memory_store();
    let window = 200_000;
    store
        .record_online("example-agent", 1_000_000, window)
        .expect("session start");
    store
        .record_online("example-agent", 1_100_000, window)
        .expect("session continue");
    store
        .record_online("example-agent", 2_000_000, window)
        .expect("new session after a gap");
    let data = store
        .online_history("example-agent", 1_050_000, 1_060_000, 2_000_000, window)
        .expect("history");
    assert_eq!(
        data.periods,
        vec![OnlinePeriod {
            start_ms: 1_050_000,
            end_ms: 1_060_000,
            ongoing: false,
        }]
    );
    assert_eq!(
        data.daily,
        vec![OnlineDay {
            day: "1970-01-01".to_owned(),
            online_ms: 10_000,
        }]
    );
}

#[test]
fn online_history_splits_sessions_across_utc_days() {
    let store = memory_store();
    let day = 86_400_000u64;
    let window = 5_000;
    store
        .record_online("example-agent", day - 1_000, window)
        .expect("start before midnight");
    store
        .record_online("example-agent", day + 1_000, window)
        .expect("continue after midnight");
    store
        .record_online("example-agent", day + 100_000, window)
        .expect("close the session");
    let data = store
        .online_history(
            "example-agent",
            day - 10_000,
            day + 10_000,
            day + 100_000,
            window,
        )
        .expect("history");
    assert_eq!(
        data.periods,
        vec![OnlinePeriod {
            start_ms: day - 1_000,
            end_ms: day + 1_000,
            ongoing: false,
        }]
    );
    assert_eq!(
        data.daily,
        vec![
            OnlineDay {
                day: "1970-01-01".to_owned(),
                online_ms: 1_000,
            },
            OnlineDay {
                day: "1970-01-02".to_owned(),
                online_ms: 1_000,
            },
        ]
    );
}

#[test]
fn online_history_continues_active_sessions_or_closes_them_logically() {
    let store = memory_store();
    let window = 5_000;
    store
        .record_online("example-agent", 1_000, window)
        .expect("session start");
    store
        .record_online("example-agent", 2_000, window)
        .expect("session continue");
    let active = store
        .online_history("example-agent", 0, 10_000, 4_000, window)
        .expect("active history");
    assert_eq!(
        active.periods,
        vec![OnlinePeriod {
            start_ms: 1_000,
            end_ms: 4_000,
            ongoing: true,
        }]
    );
    assert_eq!(
        active.daily,
        vec![OnlineDay {
            day: "1970-01-01".to_owned(),
            online_ms: 3_000,
        }]
    );
    let stale = store
        .online_history("example-agent", 0, 100_000, 100_000, window)
        .expect("stale history");
    assert_eq!(
        stale.periods,
        vec![OnlinePeriod {
            start_ms: 1_000,
            end_ms: 2_000,
            ongoing: false,
        }]
    );
    assert!(
        store
            .online_history("example-missing", 0, 10_000, 10_000, window)
            .expect("unknown agent")
            .periods
            .is_empty()
    );
}

#[test]
fn server_downtime_records_closes_clips_and_merges() {
    let store = SqliteStore::open(":memory:").expect("store");
    store.migrate().expect("migrate");
    store.record_server_shutdown(1_000).expect("shutdown 1");
    store.record_server_startup(3_000).expect("startup 1");
    // 重叠/相邻停机段会被合并；未闭合段裁剪到窗口右边界
    // Overlapping/adjacent downtime periods merge; an open period clips to window end
    store.record_server_shutdown(2_500).expect("shutdown 2");
    store.record_server_startup(5_000).expect("startup 2");
    store.record_server_shutdown(8_000).expect("shutdown 3");

    let merged = store
        .list_server_downtime_periods(2_000, 10_000)
        .expect("list downtime");
    assert_eq!(merged, vec![(2_000, 5_000), (8_000, 10_000)]);

    store.record_server_startup(9_000).expect("startup 3");
    let closed = store
        .list_server_downtime_periods(0, 12_000)
        .expect("list closed downtime");
    assert_eq!(closed, vec![(1_000, 5_000), (8_000, 9_000)]);
}

#[test]
fn prune_online_before_removes_old_sessions() {
    let store = memory_store();
    let window = 5_000;
    store
        .record_online("example-agent", 1_000, window)
        .expect("old session start");
    store
        .record_online("example-agent", 2_000, window)
        .expect("old session continue");
    store
        .record_online("example-agent", 100_000, window)
        .expect("new session");
    store
        .record_online("example-other", 10_000, window)
        .expect("other agent session");
    assert_eq!(online_session_rows(&store, "example-agent").len(), 2);
    assert_eq!(
        store
            .prune_online_before(50_000)
            .expect("prune old sessions"),
        2
    );
    assert_eq!(
        online_session_rows(&store, "example-agent"),
        vec![(100_000, None, 100_000, 1)]
    );
    assert!(online_session_rows(&store, "example-other").is_empty());
    assert_eq!(
        store
            .prune_online_before(200_000)
            .expect("prune remaining session"),
        1
    );
    assert_eq!(store.prune_online_before(200_000).expect("prune again"), 0);
}

#[test]
fn service_targets_round_trip_and_keep_creation_time() {
    let store = memory_store();
    assert!(
        store
            .list_service_targets()
            .expect("list targets")
            .is_empty()
    );
    store
        .upsert_service_target(&example_target("svc-example"))
        .expect("insert target");
    assert_eq!(
        store.list_service_targets().expect("list targets"),
        vec![example_target("svc-example")]
    );

    let mut updated = example_target("svc-example");
    updated.name = "example-renamed".to_owned();
    updated.enabled = false;
    updated.interval_seconds = 120;
    updated.timeout_ms = 5_000;
    updated.groups = vec!["example-group".to_owned()];
    updated.agents = vec!["example-agent".to_owned(), "example-agent-2".to_owned()];
    updated.created_ms = 9_999;
    updated.updated_ms = 5_000;
    store
        .upsert_service_target(&updated)
        .expect("update target");
    let targets = store.list_service_targets().expect("list targets");
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].name, "example-renamed");
    assert!(!targets[0].enabled);
    assert_eq!(targets[0].interval_seconds, 120);
    assert_eq!(targets[0].timeout_ms, 5_000);
    assert_eq!(targets[0].groups, ["example-group"]);
    assert_eq!(targets[0].agents, ["example-agent", "example-agent-2"]);
    assert_eq!(targets[0].created_ms, 1_000);
    assert_eq!(targets[0].updated_ms, 5_000);

    assert!(
        store
            .delete_service_target("svc-example")
            .expect("delete target")
    );
    assert!(
        !store
            .delete_service_target("svc-example")
            .expect("delete missing target")
    );
}

#[test]
fn service_results_round_trip_and_prune() {
    let store = memory_store();
    assert!(
        store
            .service_results_since(0, 100)
            .expect("query empty results")
            .is_empty()
    );
    store
        .save_service_results(
            "example-agent",
            &[
                example_result("svc-example", 1_000, true),
                example_result("svc-example", 2_000, false),
                example_result("svc-example", 3_000, true),
            ],
        )
        .expect("save results");
    let all = store
        .service_results_since(0, 100)
        .expect("query all results");
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].checked_ms, 3_000);
    assert_eq!(all[2].checked_ms, 1_000);
    assert!(!all[1].ok);
    assert_eq!(all[0].latency_ms, Some(42));
    assert_eq!(
        store
            .service_results_since(2_000, 100)
            .expect("query since")
            .iter()
            .map(|row| row.checked_ms)
            .collect::<Vec<_>>(),
        [3_000, 2_000]
    );
    assert_eq!(
        store
            .service_results_since(0, 1)
            .expect("query with limit")
            .len(),
        1
    );
    assert!(
        store
            .service_results_since(0, 0)
            .expect("query with zero limit")
            .is_empty()
    );

    // 接收时间由存储层写入，测试中按探测时间对齐，便于验证按接收时间清理
    // Receipt time is written by the storage layer; the test aligns it with probe time to verify pruning by receipt time
    {
        let connection = store.connection.lock().expect("lock connection");
        connection
            .execute("UPDATE service_results SET received_ms = checked_ms", [])
            .expect("align receipt time with probe time");
    }
    assert_eq!(
        store
            .prune_service_results_before(2_000)
            .expect("prune old results"),
        1
    );
    assert_eq!(
        store
            .service_results_since(0, 100)
            .expect("query after prune")
            .len(),
        2
    );
    assert_eq!(
        store
            .prune_service_results_before(0)
            .expect("prune nothing"),
        0
    );

    // 保存时以认证后的 agent_id 为准，行内 agent_id 不决定归属
    // The authenticated agent_id wins on save, the agent_id inside the row does not decide ownership
    store
        .save_service_results(
            "example-server",
            &[example_result("svc-example", 4_000, true)],
        )
        .expect("save with an authoritative agent");
    let row = store
        .service_results_since(4_000, 1)
        .expect("query the authoritative result")
        .pop()
        .expect("one result");
    assert_eq!(row.agent_id, "example-server");
}

#[test]
fn service_result_buckets_aggregate_per_agent_and_minute() {
    let store = memory_store();
    store
        .save_service_results(
            "example-agent",
            &[
                ServiceResultRow {
                    service_id: "svc-example".to_owned(),
                    agent_id: "ignored".to_owned(),
                    ok: true,
                    latency_ms: Some(20),
                    checked_ms: 60_010,
                },
                ServiceResultRow {
                    service_id: "svc-example".to_owned(),
                    agent_id: "ignored".to_owned(),
                    ok: false,
                    latency_ms: None,
                    checked_ms: 60_020,
                },
                ServiceResultRow {
                    service_id: "svc-example".to_owned(),
                    agent_id: "ignored".to_owned(),
                    ok: true,
                    latency_ms: Some(40),
                    checked_ms: 60_030,
                },
                ServiceResultRow {
                    service_id: "svc-other".to_owned(),
                    agent_id: "ignored".to_owned(),
                    ok: false,
                    latency_ms: None,
                    checked_ms: 120_005,
                },
                ServiceResultRow {
                    service_id: "svc-other".to_owned(),
                    agent_id: "ignored".to_owned(),
                    ok: true,
                    latency_ms: Some(60),
                    checked_ms: 120_006,
                },
            ],
        )
        .expect("save example results");
    store
        .save_service_results(
            "example-other",
            &[example_result("svc-example", 60_000, true)],
        )
        .expect("save another agent's result");

    let buckets = store
        .service_result_buckets_for_agent("example-agent", 0, 60_000)
        .expect("aggregate example results");
    assert_eq!(buckets.len(), 2);
    assert_eq!(buckets[0].agent_id, "example-agent");
    assert_eq!(buckets[0].service_id, "svc-example");
    assert_eq!(buckets[0].bucket_ms, 60_000);
    assert_eq!(buckets[0].up, 2);
    assert_eq!(buckets[0].down, 1);
    assert_eq!(buckets[0].latency_sum, 60);
    assert_eq!(buckets[0].latency_count, 2);
    assert_eq!(buckets[1].service_id, "svc-other");
    assert_eq!(buckets[1].bucket_ms, 120_000);
    assert_eq!(buckets[1].up, 1);
    assert_eq!(buckets[1].down, 1);
    assert_eq!(buckets[1].latency_sum, 60);
    assert_eq!(buckets[1].latency_count, 1);
    assert!(
        store
            .service_result_buckets_for_agent("example-agent", 0, 0)
            .expect("query with zero bucket")
            .is_empty()
    );
}

#[test]
fn agent_metadata_round_trip() {
    let store = memory_store();
    assert!(
        store
            .list_agent_metadata()
            .expect("list metadata")
            .is_empty()
    );
    let input = AgentMetadataInput {
        display_name: Some("Example Server".to_owned()),
        tags: vec!["example".to_owned(), "group-a".to_owned()],
        group_name: Some("example-group".to_owned()),
        display_index: 3,
        hide_for_guest: true,
        note: Some("example note".to_owned()),
        public_note: Some("example public note".to_owned()),
        region: Some("EX".to_owned()),
        enable_ddns: true,
        ddns_profiles: vec!["ddns-example-000001".to_owned()],
        report_interval_seconds: None,
    };
    let saved = store
        .upsert_agent_metadata("example-agent", &input)
        .expect("upsert metadata");
    assert!(saved.updated_ms > 0);
    assert_eq!(saved.display_name, input.display_name);
    assert_eq!(saved.tags, input.tags);
    assert_eq!(saved.group_name, input.group_name);
    assert_eq!(saved.display_index, 3);
    assert!(saved.hide_for_guest);
    assert_eq!(saved.note, input.note);
    assert_eq!(saved.public_note, input.public_note);
    assert_eq!(saved.region, input.region);
    assert!(saved.enable_ddns);
    assert_eq!(saved.ddns_profiles, input.ddns_profiles);
    let listed = store.list_agent_metadata().expect("list metadata");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].0, "example-agent");
    assert_eq!(listed[0].1, saved);

    let cleared = store
        .upsert_agent_metadata("example-agent", &AgentMetadataInput::default())
        .expect("clear metadata");
    assert_eq!(cleared.display_name, None);
    assert!(cleared.tags.is_empty());
    assert!(!cleared.hide_for_guest);
    assert_eq!(cleared.public_note, None);
    assert_eq!(cleared.region, None);
    assert!(!cleared.enable_ddns);
    assert!(cleared.ddns_profiles.is_empty());
    assert!(
        store
            .delete_agent_metadata("example-agent")
            .expect("delete metadata")
    );
    assert!(
        !store
            .delete_agent_metadata("example-agent")
            .expect("delete missing metadata")
    );
}

#[test]
fn malformed_metadata_tags_are_reported_as_corrupt() {
    let store = memory_store();
    {
        let connection = store.connection.lock().expect("lock connection");
        connection
            .execute(
                "INSERT INTO agent_metadata (agent_id, tags_json, updated_ms) VALUES (?1, ?2, ?3)",
                params!["example-agent", "example-not-json", 1_i64],
            )
            .expect("insert malformed tags");
    }
    assert!(matches!(
        store.list_agent_metadata(),
        Err(DbError::CorruptData { .. })
    ));
}

#[test]
fn settings_round_trip() {
    let store = memory_store();
    assert!(store.all_settings().expect("all settings").is_empty());
    assert_eq!(
        store.setting("site_title").expect("get missing setting"),
        None
    );
    let mut settings = BTreeMap::new();
    settings.insert("site_title".to_owned(), "Example Lanx".to_owned());
    settings.insert("fetch_interval_ms".to_owned(), "5000".to_owned());
    store.set_settings(&settings, 1_000).expect("set settings");
    assert_eq!(store.all_settings().expect("all settings"), settings);
    assert_eq!(
        store.setting("site_title").expect("get setting"),
        Some("Example Lanx".to_owned())
    );

    let mut update = BTreeMap::new();
    update.insert("site_title".to_owned(), "Example Renamed".to_owned());
    store.set_settings(&update, 2_000).expect("merge settings");
    let all = store.all_settings().expect("all settings");
    assert_eq!(all.len(), 2);
    assert_eq!(
        all.get("site_title").map(String::as_str),
        Some("Example Renamed")
    );
    assert_eq!(
        all.get("fetch_interval_ms").map(String::as_str),
        Some("5000")
    );

    assert!(store.delete_setting("site_title").expect("delete setting"));
    assert!(
        !store
            .delete_setting("site_title")
            .expect("delete missing setting")
    );
    assert_eq!(
        store.setting("site_title").expect("get deleted setting"),
        None
    );
}

#[test]
fn initial_schema_creates_all_tables_and_indexes() {
    let directory = TempDir::new();
    let path = directory.path().join("lanx.db");
    let store =
        SqliteStore::open(path.to_str().expect("utf8 path")).expect("create the initial schema");
    {
        let connection = store.connection.lock().expect("lock the new connection");
        let version: i64 = connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .expect("read user_version");
        assert_eq!(version, i64::from(super::schema::SCHEMA_VERSION));
        for table in [
            "agents",
            "reports",
            "traffic_daily",
            "traffic_state",
            "agent_credentials",
            "online_sessions",
            "service_targets",
            "service_results",
            "agent_metadata",
            "settings",
            "agent_groups",
            "notification_channels",
            "notification_groups",
            "alert_rules",
            "alert_states",
            "ddns_profiles",
            "server_downtime_periods",
            "admin_sessions",
            "worker_leases",
        ] {
            let count: i64 = connection
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                    [table],
                    |row| row.get(0),
                )
                .expect("check migrated table");
            assert_eq!(count, 1, "missing table {table}");
        }
        for index in [
            "idx_reports_agent_id_id",
            "idx_traffic_daily_day",
            "idx_online_sessions_agent_id_started_ms",
            "idx_online_sessions_ongoing_last_active_ms",
            "idx_service_results_service_id_agent_id_checked_ms",
            "idx_service_results_agent_id_checked_ms",
        ] {
            let count: i64 = connection
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
                    [index],
                    |row| row.get(0),
                )
                .expect("check migrated index");
            assert_eq!(count, 1, "missing index {index}");
        }
        let metadata_columns: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('agent_metadata') WHERE name IN ('region', 'enable_ddns', 'ddns_profiles_json')",
                [],
                |row| row.get(0),
            )
            .expect("check metadata columns");
        assert_eq!(metadata_columns, 3);
        let service_columns: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('service_targets') WHERE name IN ('groups_json', 'agents_json')",
                [],
                |row| row.get(0),
            )
            .expect("check service target columns");
        assert_eq!(service_columns, 2);
        let credential_columns: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('agent_credentials') WHERE name = 'token'",
                [],
                |row| row.get(0),
            )
            .expect("check credential columns");
        assert_eq!(credential_columns, 1);
    }
    store.migrate().expect("migrate again");
}

#[test]
fn find_agent_matches_the_list_entry() {
    let store = memory_store();
    store
        .save_report(&sample_report("example-agent-a", 1_000), 5_000)
        .expect("save agent a");
    store
        .save_report(&sample_report("example-agent-b", 1_000), 9_000)
        .expect("save agent b");
    let listed = store.list_agents().expect("list agents");
    assert_eq!(listed.len(), 2);
    for summary in &listed {
        assert_eq!(
            store
                .find_agent(&summary.agent_id)
                .expect("find agent")
                .as_ref(),
            Some(summary)
        );
    }
    assert_eq!(
        store
            .find_agent("example-missing")
            .expect("find missing agent"),
        None
    );
}

#[test]
fn report_history_bounded_truncates_by_bytes_and_limit() {
    let store = memory_store();
    let mut reports = Vec::new();
    for index in 0..4u64 {
        let report = sample_report("example-agent", 1_000 + index);
        store
            .save_report(&report, 1_000 + index)
            .expect("save report");
        reports.push(report);
    }
    let newest_json = serde_json::to_string(&reports[3]).expect("serialize newest");
    let second_json = serde_json::to_string(&reports[2]).expect("serialize second");
    // 两条记录的紧凑数组长度：方括号 + 两条 JSON + 一个逗号
    // Compact array length of two entries: brackets plus both JSON texts plus one comma
    let two_entries = 2 + newest_json.len() + 1 + second_json.len();

    let bounded = store
        .report_history_bounded("example-agent", 10, two_entries)
        .expect("bounded history");
    assert_eq!(bounded, vec![reports[3].clone(), reports[2].clone()]);
    assert!(
        serde_json::to_string(&bounded)
            .expect("serialize bounded history")
            .len()
            <= two_entries
    );

    assert_eq!(
        store
            .report_history_bounded("example-agent", 10, two_entries - 1)
            .expect("bounded history with one byte less"),
        vec![reports[3].clone()]
    );
    assert_eq!(
        store
            .report_history_bounded("example-agent", 2, usize::MAX)
            .expect("bounded by limit"),
        vec![reports[3].clone(), reports[2].clone()]
    );
    assert!(
        store
            .report_history_bounded("example-agent", 10, newest_json.len())
            .expect("oversized first entry")
            .is_empty()
    );
    assert!(
        store
            .report_history_bounded("example-agent", 10, 0)
            .expect("zero byte budget")
            .is_empty()
    );
    assert!(
        store
            .report_history_bounded("example-agent", 0, usize::MAX)
            .expect("zero limit")
            .is_empty()
    );
    assert!(
        store
            .report_history_bounded("example-missing", 10, 1024)
            .expect("unknown agent")
            .is_empty()
    );
}

#[test]
fn agent_credential_token_round_trip_and_legacy_clear() {
    let store = memory_store();
    let token = "example-token-0123456789abcdef0123456789abcdef";
    let digest = [0x55u8; 32];
    store
        .upsert_agent_credential_with_token("example-agent", &digest, token, 1_000)
        .expect("store the credential with a token");
    assert_eq!(
        store
            .agent_credential_token("example-agent")
            .expect("read the token"),
        Some(token.to_owned())
    );
    assert_eq!(
        store
            .agent_credential_digest("example-agent")
            .expect("read the digest"),
        Some(digest)
    );
    assert_eq!(
        store.list_agent_credentials().expect("list credentials")[0].created_at_ms,
        1_000
    );

    // 旧方法写入新摘要时清空 token，避免摘要与 token 不一致
    // The legacy method clears the token when it writes a new digest so digest and token cannot disagree
    store
        .upsert_agent_credential("example-agent", &[0x66u8; 32], 2_000)
        .expect("legacy upsert");
    assert_eq!(
        store
            .agent_credential_token("example-agent")
            .expect("read the cleared token"),
        None
    );
    assert_eq!(
        store
            .agent_credential_digest("example-agent")
            .expect("read the rotated digest"),
        Some([0x66u8; 32])
    );
    assert_eq!(
        store
            .agent_credential_token("example-missing")
            .expect("read a missing token"),
        None
    );
}

#[test]
fn agent_groups_round_trip() {
    let store = memory_store();
    assert!(store.list_agent_groups().expect("list groups").is_empty());
    store
        .upsert_agent_group("example-group-b", 1_000)
        .expect("insert group b");
    store
        .upsert_agent_group("example-group-a", 2_000)
        .expect("insert group a");
    assert_eq!(
        store.list_agent_groups().expect("list groups"),
        ["example-group-a", "example-group-b"]
    );
    store
        .upsert_agent_group("example-group-a", 3_000)
        .expect("update group a");
    {
        let connection = store.connection.lock().expect("lock connection");
        let (created_ms, updated_ms): (i64, i64) = connection
            .query_row(
                "SELECT created_ms, updated_ms FROM agent_groups WHERE name = ?1",
                ["example-group-a"],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("read group timestamps");
        assert_eq!((created_ms, updated_ms), (2_000, 3_000));
    }
    assert!(
        store
            .delete_agent_group("example-group-a")
            .expect("delete group a")
    );
    assert!(
        !store
            .delete_agent_group("example-group-a")
            .expect("delete missing group")
    );
    assert_eq!(
        store.list_agent_groups().expect("list groups"),
        ["example-group-b"]
    );
}

#[test]
fn malformed_service_target_coverage_is_reported_as_corrupt() {
    let store = memory_store();
    {
        let connection = store.connection.lock().expect("lock connection");
        connection
            .execute(
                "INSERT INTO service_targets (id, name, kind, target, interval_seconds, timeout_ms, enabled, groups_json, agents_json, created_ms, updated_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params!["svc-example", "example-service", "https", "https://example.com/health", 60_i64, 3_000_i64, 1_i64, "example-not-json", "[]", 1_000_i64, 2_000_i64],
            )
            .expect("insert malformed groups");
    }
    assert!(matches!(
        store.list_service_targets(),
        Err(DbError::CorruptData { .. })
    ));
    {
        let connection = store.connection.lock().expect("lock connection");
        connection
            .execute(
                "UPDATE service_targets SET groups_json = '[]', agents_json = 'example-not-json' WHERE id = ?1",
                ["svc-example"],
            )
            .expect("replace with malformed agents");
    }
    assert!(matches!(
        store.list_service_targets(),
        Err(DbError::CorruptData { .. })
    ));
}

#[test]
fn notification_channels_groups_rules_and_states_round_trip() {
    let store = SqliteStore::open(":memory:").expect("open an in-memory database");

    let channel = crate::store::NotificationChannel {
        id: "ch-1".to_owned(),
        name: "Example Webhook".to_owned(),
        kind: "webhook".to_owned(),
        enabled: true,
        config_json: r#"{"url":"https://example.com/hook","method":"POST"}"#.to_owned(),
        created_at_ms: 1_700_000_000_000,
        updated_at_ms: 1_700_000_000_000,
    };
    store
        .upsert_notification_channel(&channel)
        .expect("insert channel");
    let updated_channel = crate::store::NotificationChannel {
        name: "Example Webhook Updated".to_owned(),
        enabled: false,
        created_at_ms: 9_999_999_999_999,
        updated_at_ms: 1_700_000_001_000,
        ..channel.clone()
    };
    store
        .upsert_notification_channel(&updated_channel)
        .expect("update channel");
    let channels = store.list_notification_channels().expect("list channels");
    assert_eq!(channels.len(), 1);
    assert_eq!(channels[0].name, "Example Webhook Updated");
    assert!(!channels[0].enabled);
    assert_eq!(channels[0].created_at_ms, 1_700_000_000_000);
    assert_eq!(channels[0].updated_at_ms, 1_700_000_001_000);

    let group = crate::store::NotificationGroup {
        id: "grp-1".to_owned(),
        name: "Example Ops".to_owned(),
        channel_ids: vec!["ch-1".to_owned()],
        created_at_ms: 1_700_000_000_000,
        updated_at_ms: 1_700_000_000_000,
    };
    store
        .upsert_notification_group(&group)
        .expect("insert group");
    let groups = store.list_notification_groups().expect("list groups");
    assert_eq!(groups, vec![group.clone()]);

    let rule = crate::store::AlertRule {
        id: "rule-1".to_owned(),
        name: "Example CPU High".to_owned(),
        enabled: true,
        rule_type: "cpu_usage".to_owned(),
        params_json: r#"{"threshold":90}"#.to_owned(),
        scope_groups: vec!["example-group".to_owned()],
        scope_agents: vec!["example-agent".to_owned()],
        scope_services: Vec::new(),
        notification_group_id: "grp-1".to_owned(),
        cooldown_seconds: 300,
        notify_recovery: true,
        created_at_ms: 1_700_000_000_000,
        updated_at_ms: 1_700_000_000_000,
    };
    store.upsert_alert_rule(&rule).expect("insert rule");
    let rules = store.list_alert_rules().expect("list rules");
    assert_eq!(rules, vec![rule.clone()]);

    let state = crate::store::AlertState {
        rule_id: "rule-1".to_owned(),
        target_key: "agent:example-agent".to_owned(),
        firing: true,
        last_triggered_at_ms: Some(1_700_000_010_000),
        last_recovered_at_ms: None,
        last_value_json: Some("95.5".to_owned()),
    };
    store.upsert_alert_state(&state).expect("insert state");
    let loaded_state = store
        .alert_state("rule-1", "agent:example-agent")
        .expect("get state");
    assert_eq!(loaded_state, Some(state.clone()));
    let states = store.list_alert_states("rule-1").expect("list states");
    assert_eq!(states, vec![state]);

    // 删除规则时必须同时级联删除其告警状态
    // Deleting the rule must cascade-delete its alert states
    assert!(store.delete_alert_rule("rule-1").expect("delete rule"));
    assert!(
        !store
            .delete_alert_rule("rule-1")
            .expect("delete missing rule")
    );
    assert!(store.list_alert_rules().expect("list rules").is_empty());
    assert!(
        store
            .alert_state("rule-1", "agent:example-agent")
            .expect("get cascaded state")
            .is_none()
    );

    assert!(
        store
            .delete_notification_group("grp-1")
            .expect("delete group")
    );
    assert!(
        store
            .delete_notification_channel("ch-1")
            .expect("delete channel")
    );
}

#[test]
fn v2_ddns_profiles_migrate_to_separate_notification_groups() {
    let directory = TempDir::new();
    let path = directory.path().join("lanx.db");
    let dsn = sqlite_dsn(&path);
    {
        let connection = Connection::open(&path).expect("open raw connection");
        connection
            .execute_batch(
                r#"
CREATE TABLE ddns_profiles (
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
    ipv6_source TEXT NOT NULL DEFAULT 'egress',
    ipv6_interface TEXT NOT NULL DEFAULT '',
    notification_group_id TEXT NOT NULL DEFAULT '',
    notify_on_success INTEGER NOT NULL DEFAULT 0,
    notify_on_failure INTEGER NOT NULL DEFAULT 1,
    created_ms INTEGER NOT NULL,
    updated_ms INTEGER NOT NULL
);
CREATE TABLE agent_metadata (
    agent_id TEXT PRIMARY KEY NOT NULL
);
INSERT INTO ddns_profiles (id, name, provider, notification_group_id, notify_on_success, notify_on_failure, created_ms, updated_ms)
VALUES ('ddns-example-000001', 'Example Both', 'webhook', 'grp-1', 1, 1, 1000, 1000);
INSERT INTO ddns_profiles (id, name, provider, notification_group_id, notify_on_success, notify_on_failure, created_ms, updated_ms)
VALUES ('ddns-example-000002', 'Example Failure Only', 'webhook', 'grp-2', 0, 1, 1000, 1000);
PRAGMA user_version = 2;
"#,
            )
            .expect("create the v2 ddns table");
    }
    let store = open(&dsn).expect("open the v2 database");
    store.migrate().expect("migrate the v2 database");
    let profiles = store.list_ddns_profiles().expect("list migrated profiles");
    assert_eq!(profiles.len(), 2);
    assert_eq!(profiles[0].notify_success_group_id, "grp-1");
    assert_eq!(profiles[0].notify_failure_group_id, "grp-1");
    assert_eq!(profiles[1].notify_success_group_id, "");
    assert_eq!(profiles[1].notify_failure_group_id, "grp-2");
    assert_eq!(profiles[0].ipv4_match, "");
    assert_eq!(profiles[0].ipv6_match, "");
}

#[test]
fn ddns_profiles_round_trip_and_batch_delete() {
    let store = memory_store();
    assert!(
        store
            .list_ddns_profiles()
            .expect("list profiles")
            .is_empty()
    );
    let profile = DdnsProfile {
        id: "ddns-example-000001".to_owned(),
        name: "Example DDNS".to_owned(),
        provider: "webhook".to_owned(),
        enable_ipv4: true,
        enable_ipv6: true,
        max_retries: 3,
        domains: vec!["home.example.com".to_owned(), "example.com".to_owned()],
        access_id: "example-id".to_owned(),
        access_secret: "example-secret".to_owned(),
        webhook_url: "https://ddns.example.com/update?ip=#ip#".to_owned(),
        webhook_method: 2,
        webhook_request_type: 1,
        webhook_request_body: r##"{"ip":"#ip#"}"##.to_owned(),
        webhook_headers: r#"{"X-Example":"value"}"#.to_owned(),
        ipv4_source: "egress".to_owned(),
        ipv4_interface: String::new(),
        ipv4_match: String::new(),
        ipv6_source: "interface".to_owned(),
        ipv6_interface: "eth0".to_owned(),
        ipv6_match: "@2".to_owned(),
        notify_success_group_id: "grp-1".to_owned(),
        notify_failure_group_id: "grp-2".to_owned(),
        created_ms: 1_000,
        updated_ms: 1_000,
    };
    store
        .upsert_ddns_profile(&profile)
        .expect("store the DDNS profile");
    let listed = store.list_ddns_profiles().expect("list profiles");
    assert_eq!(listed, vec![profile.clone()]);

    let updated = DdnsProfile {
        name: "Example DDNS Renamed".to_owned(),
        access_secret: "example-rotated-secret".to_owned(),
        ipv4_source: "interface".to_owned(),
        ipv4_interface: "ens3".to_owned(),
        ipv4_match: "192\\.0\\.2\\..*".to_owned(),
        notify_success_group_id: "grp-2".to_owned(),
        notify_failure_group_id: "grp-3".to_owned(),
        created_ms: 9_999,
        updated_ms: 2_000,
        ..profile.clone()
    };
    store
        .upsert_ddns_profile(&updated)
        .expect("update the DDNS profile");
    let listed = store.list_ddns_profiles().expect("list profiles");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, "Example DDNS Renamed");
    assert_eq!(listed[0].access_secret, "example-rotated-secret");
    assert_eq!(listed[0].ipv4_source, "interface");
    assert_eq!(listed[0].ipv4_interface, "ens3");
    assert_eq!(listed[0].ipv4_match, "192\\.0\\.2\\..*");
    assert_eq!(listed[0].ipv6_source, "interface");
    assert_eq!(listed[0].ipv6_interface, "eth0");
    assert_eq!(listed[0].ipv6_match, "@2");
    assert_eq!(listed[0].notify_success_group_id, "grp-2");
    assert_eq!(listed[0].notify_failure_group_id, "grp-3");
    assert_eq!(listed[0].created_ms, 1_000);
    assert_eq!(listed[0].updated_ms, 2_000);
    assert_eq!(listed[0].domains, profile.domains);

    assert_eq!(
        store
            .delete_ddns_profiles(&[
                "ddns-example-000001".to_owned(),
                "ddns-example-missing".to_owned()
            ])
            .expect("delete profiles"),
        1
    );
    assert!(
        store
            .list_ddns_profiles()
            .expect("list profiles")
            .is_empty()
    );
    assert_eq!(
        store
            .delete_ddns_profiles(&["ddns-example-000001".to_owned()])
            .expect("delete missing profile"),
        0
    );
}

#[test]
fn admin_sessions_and_worker_leases_round_trip() {
    let store = SqliteStore::open(":memory:").expect("open memory store");
    let d1 = [1_u8; 32];
    let d2 = [2_u8; 32];
    let d3 = [3_u8; 32];
    assert!(store.create_session(&d1, 2000, 1000, 2).unwrap());
    assert!(store.create_session(&d2, 2000, 1000, 2).unwrap());
    assert!(!store.create_session(&d3, 2000, 1000, 2).unwrap());
    assert_eq!(store.lookup_session(&d1, 1500).unwrap(), Some(2000));
    assert!(store.lookup_session(&d1, 2000).unwrap().is_none());
    assert!(store.create_session(&d3, 3000, 2000, 2).unwrap());
    assert!(store.delete_session(&d3).unwrap());
    assert!(store.create_session(&d1, 4000, 2000, 2).unwrap());
    assert_eq!(store.clear_sessions().unwrap(), 1);
    assert!(store.lookup_session(&d1, 2000).unwrap().is_none());

    assert!(
        store
            .try_acquire_lease("alert", "pod-a", 1000, 5000)
            .unwrap()
    );
    assert!(
        !store
            .try_acquire_lease("alert", "pod-b", 2000, 5000)
            .unwrap()
    );
    assert!(
        store
            .try_acquire_lease("alert", "pod-a", 3000, 5000)
            .unwrap()
    );
    assert!(
        store
            .try_acquire_lease("alert", "pod-b", 8000, 5000)
            .unwrap()
    );
    store.release_lease("alert", "pod-a").unwrap();
    assert!(
        !store
            .try_acquire_lease("alert", "pod-a", 9000, 5000)
            .unwrap()
    );
    store.release_lease("alert", "pod-b").unwrap();
    assert!(
        store
            .try_acquire_lease("alert", "pod-a", 9000, 5000)
            .unwrap()
    );
}
