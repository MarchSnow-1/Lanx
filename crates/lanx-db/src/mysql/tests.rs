use std::collections::BTreeMap;

use lanx_proto::{
    AgentReport, ConnectionMetrics, CpuMetrics, DiskMetrics, LoadAvg, MemoryMetrics, Metrics,
    NetworkMetrics, ProcessMetrics,
};

use super::MysqlDriver;
use crate::store::{
    AgentMetadataInput, AlertRule, AlertState, DdnsProfile, Driver, NotificationChannel,
    NotificationGroup, ServiceResultRow, ServiceTarget,
};

fn sample_report(agent_id: &str, ts_ms: u64, rx: u64, tx: u64, uptime_s: u64) -> AgentReport {
    AgentReport {
        schema_version: 1,
        agent_id: agent_id.to_owned(),
        hostname: format!("host-{agent_id}"),
        os: "linux".to_owned(),
        arch: "x86_64".to_owned(),
        agent_version: "1.2.11".to_owned(),
        os_name: Some("Ubuntu".to_owned()),
        os_version: Some("24.04".to_owned()),
        cpu_model: Some("Example CPU".to_owned()),
        region: Some("US".to_owned()),
        public_ip: Some("192.0.2.1".to_owned()),
        egress_ipv4: Some("192.0.2.1".to_owned()),
        egress_ipv6: None,
        timestamp_ms: ts_ms,
        metrics: Metrics {
            cpu: CpuMetrics {
                usage_percent: 25.5,
                per_core_percent: vec![20.0, 31.0],
            },
            memory: MemoryMetrics {
                total_bytes: 8_589_934_592,
                used_bytes: 2_147_483_648,
                available_bytes: 6_442_450_944,
                swap_total_bytes: 0,
                swap_used_bytes: 0,
            },
            disks: vec![DiskMetrics {
                name: "sda".to_owned(),
                mount_point: "/".to_owned(),
                total_bytes: 100_000_000_000,
                used_bytes: 20_000_000_000,
                available_bytes: 80_000_000_000,
                read_bytes: 1024,
                write_bytes: 2048,
                read_bytes_per_sec: 128.0,
                write_bytes_per_sec: 256.0,
            }],
            networks: vec![
                NetworkMetrics {
                    interface: "lo".to_owned(),
                    rx_bytes: 999_999,
                    tx_bytes: 999_999,
                    rx_bytes_per_sec: 0.0,
                    tx_bytes_per_sec: 0.0,
                    mac_address: None,
                    ipv4_addrs: vec!["127.0.0.1".to_owned()],
                    ipv6_addrs: vec![],
                },
                NetworkMetrics {
                    interface: "eth0".to_owned(),
                    rx_bytes: rx,
                    tx_bytes: tx,
                    rx_bytes_per_sec: 1024.0,
                    tx_bytes_per_sec: 512.0,
                    mac_address: None,
                    ipv4_addrs: vec!["192.0.2.10".to_owned()],
                    ipv6_addrs: vec![],
                },
            ],
            processes: Some(ProcessMetrics { total: 42 }),
            connections: Some(ConnectionMetrics { tcp: 12, udp: 3 }),
            load: Some(LoadAvg {
                one: 0.25,
                five: 0.30,
                fifteen: 0.28,
            }),
            uptime_seconds: uptime_s,
        },
        service_results: vec![],
    }
}

#[test]
#[ignore = "requires live MySQL via LANX_MYSQL_TEST_DSN"]
fn mysql_full_store_roundtrip() {
    let dsn = std::env::var("LANX_MYSQL_TEST_DSN")
        .unwrap_or_else(|_| "mysql://root:lanxpass@127.0.0.1:3306/lanx".to_owned());
    let store = MysqlDriver.open(&dsn).expect("open mysql store");
    // 幂等重复迁移
    store.migrate().expect("idempotent migrate");

    let agent_id = "01950000-0000-7000-8000-000000000001";
    let _ = store.delete_agent_data(agent_id);
    let _ = store.delete_service_target("svc-mysql-1");
    let _ = store.delete_agent_group("grp-mysql");
    let _ = store.delete_setting("mysql_test_key");
    let _ = store.delete_notification_channel("ch-mysql-1");
    let _ = store.delete_notification_group("ng-mysql-1");
    let _ = store.delete_alert_rule("rule-mysql-1");
    let _ = store.delete_ddns_profiles(&["ddns-mysql-1".to_owned()]);

    // 1. 凭证 CRUD
    let digest = [7_u8; 32];
    store
        .upsert_agent_credential_with_token(
            agent_id,
            &digest,
            "tok-secret-value",
            1_700_000_000_000,
        )
        .expect("upsert cred");
    assert_eq!(
        store.agent_credential_digest(agent_id).unwrap(),
        Some(digest)
    );
    assert_eq!(
        store.agent_credential_token(agent_id).unwrap().as_deref(),
        Some("tok-secret-value")
    );
    assert!(
        store
            .list_agent_credentials()
            .unwrap()
            .iter()
            .any(|c| c.agent_id == agent_id)
    );

    // 2. 上报 + 流量聚合 + 在线会话 + 服务结果 + 裁剪（单事务）
    let t0 = 1_700_000_000_000_u64;
    let r1 = sample_report(agent_id, t0, 1000, 500, 100);
    let r2 = sample_report(agent_id, t0 + 10_000, 2500, 1200, 110);
    let svc_rows = vec![ServiceResultRow {
        service_id: "svc-mysql-1".to_owned(),
        agent_id: agent_id.to_owned(),
        ok: true,
        latency_ms: Some(15),
        checked_ms: t0 + 10_000,
    }];
    store
        .ingest_report(&r1, t0, 30_000, &[], Some((10, 1_000_000)))
        .expect("ingest r1");
    store
        .ingest_report(&r2, t0 + 10_000, 30_000, &svc_rows, Some((10, 1_000_000)))
        .expect("ingest r2");

    let summary = store.find_agent(agent_id).unwrap().expect("agent exists");
    assert_eq!(summary.agent_id, agent_id);
    assert_eq!(summary.last_seen_ms, t0 + 10_000);
    assert_eq!(store.report_history(agent_id, 10).unwrap().len(), 2);
    let bounded = store.report_history_bounded(agent_id, 10, 200).unwrap();
    assert!(bounded.is_empty());

    let traffic = store
        .traffic_daily(agent_id, "2023-11-14", "2023-11-15", Some("eth0"))
        .unwrap();
    assert_eq!(traffic.len(), 1);
    assert_eq!(traffic[0].rx_bytes, 1500);
    assert_eq!(traffic[0].tx_bytes, 700);
    // 回环接口应被跳过
    assert!(
        store
            .traffic_daily(agent_id, "2023-11-14", "2023-11-15", Some("lo"))
            .unwrap()
            .is_empty()
    );

    let online = store
        .online_history(agent_id, t0, t0 + 20_000, t0 + 15_000, 30_000)
        .unwrap();
    assert_eq!(online.periods.len(), 1);
    assert!(online.periods[0].ongoing);

    // 3. 停机时段
    store.record_server_shutdown(t0 + 20_000).unwrap();
    store.record_server_startup(t0 + 25_000).unwrap();
    let down = store.list_server_downtime_periods(t0, t0 + 30_000).unwrap();
    assert!(down.contains(&(t0 + 20_000, t0 + 25_000)));

    // 4. 服务目标与探测聚合
    store
        .upsert_service_target(&ServiceTarget {
            id: "svc-mysql-1".to_owned(),
            name: "Probe".to_owned(),
            kind: "http".to_owned(),
            target: "https://example.com".to_owned(),
            interval_seconds: 60,
            timeout_ms: 5000,
            enabled: true,
            groups: vec!["grp-mysql".to_owned()],
            agents: vec![agent_id.to_owned()],
            created_ms: t0,
            updated_ms: t0,
        })
        .unwrap();
    assert!(
        store
            .list_service_targets()
            .unwrap()
            .iter()
            .any(|s| s.id == "svc-mysql-1")
    );
    let buckets = store
        .service_result_buckets_for_agent(agent_id, t0, 60_000)
        .unwrap();
    assert_eq!(buckets.len(), 1);
    assert_eq!(buckets[0].up, 1);
    assert_eq!(buckets[0].latency_sum, 15);

    // 5. 元数据、分组与设置
    store
        .upsert_agent_metadata(
            agent_id,
            &AgentMetadataInput {
                display_name: Some("MySQL Node".to_owned()),
                tags: vec!["prod".to_owned()],
                group_name: Some("grp-mysql".to_owned()),
                display_index: 3,
                hide_for_guest: true,
                note: Some("private".to_owned()),
                public_note: Some("public".to_owned()),
                region: Some("JP".to_owned()),
                enable_ddns: true,
                ddns_profiles: vec!["ddns-mysql-1".to_owned()],
                report_interval_seconds: Some(15),
            },
        )
        .unwrap();
    let meta = store
        .agent_metadata(agent_id)
        .unwrap()
        .expect("meta exists");
    assert_eq!(meta.display_name.as_deref(), Some("MySQL Node"));
    assert_eq!(meta.public_note.as_deref(), Some("public"));
    assert_eq!(meta.report_interval_seconds, Some(15));

    store.upsert_agent_group("grp-mysql", t0).unwrap();
    assert!(
        store
            .list_agent_groups()
            .unwrap()
            .contains(&"grp-mysql".to_owned())
    );

    let mut kv = BTreeMap::new();
    kv.insert("mysql_test_key".to_owned(), "hello-mysql".to_owned());
    store.set_settings(&kv, t0).unwrap();
    assert_eq!(
        store.setting("mysql_test_key").unwrap().as_deref(),
        Some("hello-mysql")
    );

    // 6. 通知渠道、分组、告警规则与级联删除
    store
        .upsert_notification_channel(&NotificationChannel {
            id: "ch-mysql-1".to_owned(),
            name: "Webhook".to_owned(),
            kind: "webhook".to_owned(),
            enabled: true,
            config_json: "{\"url\":\"https://example.com/hook\"}".to_owned(),
            created_at_ms: t0,
            updated_at_ms: t0,
        })
        .unwrap();
    store
        .upsert_notification_group(&NotificationGroup {
            id: "ng-mysql-1".to_owned(),
            name: "Ops".to_owned(),
            channel_ids: vec!["ch-mysql-1".to_owned()],
            created_at_ms: t0,
            updated_at_ms: t0,
        })
        .unwrap();
    store
        .upsert_alert_rule(&AlertRule {
            id: "rule-mysql-1".to_owned(),
            name: "CPU High".to_owned(),
            enabled: true,
            rule_type: "cpu".to_owned(),
            params_json: "{\"threshold\":90}".to_owned(),
            scope_groups: vec![],
            scope_agents: vec![agent_id.to_owned()],
            scope_services: vec![],
            notification_group_id: "ng-mysql-1".to_owned(),
            cooldown_seconds: 300,
            notify_recovery: true,
            created_at_ms: t0,
            updated_at_ms: t0,
        })
        .unwrap();
    store
        .upsert_alert_state(&AlertState {
            rule_id: "rule-mysql-1".to_owned(),
            target_key: agent_id.to_owned(),
            firing: true,
            last_triggered_at_ms: Some(t0),
            last_recovered_at_ms: None,
            last_value_json: Some("95".to_owned()),
        })
        .unwrap();
    assert!(
        store
            .alert_state("rule-mysql-1", agent_id)
            .unwrap()
            .unwrap()
            .firing
    );
    assert!(store.delete_alert_rule("rule-mysql-1").unwrap());
    assert!(
        store
            .alert_state("rule-mysql-1", agent_id)
            .unwrap()
            .is_none()
    );

    // 7. DDNS 配置
    store
        .upsert_ddns_profile(&DdnsProfile {
            id: "ddns-mysql-1".to_owned(),
            name: "Home".to_owned(),
            provider: "cloudflare".to_owned(),
            enable_ipv4: true,
            enable_ipv6: false,
            max_retries: 3,
            domains: vec!["example.com".to_owned()],
            access_id: String::new(),
            access_secret: "secret".to_owned(),
            webhook_url: String::new(),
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
            created_ms: t0,
            updated_ms: t0,
        })
        .unwrap();
    assert!(
        store
            .list_ddns_profiles()
            .unwrap()
            .iter()
            .any(|p| p.id == "ddns-mysql-1")
    );
    assert_eq!(
        store
            .delete_ddns_profiles(&["ddns-mysql-1".to_owned()])
            .unwrap(),
        1
    );

    // 8. 管理员会话与后台租约
    let s1 = [11_u8; 32];
    let s2 = [22_u8; 32];
    let _ = store.clear_sessions();
    assert!(store.create_session(&s1, t0 + 10_000, t0, 1).unwrap());
    assert!(!store.create_session(&s2, t0 + 10_000, t0, 1).unwrap());
    assert_eq!(
        store.lookup_session(&s1, t0 + 5_000).unwrap(),
        Some(t0 + 10_000)
    );
    assert!(store.lookup_session(&s1, t0 + 10_000).unwrap().is_none());
    assert!(
        store
            .create_session(&s2, t0 + 20_000, t0 + 10_000, 1)
            .unwrap()
    );
    assert!(store.delete_session(&s2).unwrap());
    assert!(
        store
            .create_session(&s1, t0 + 20_000, t0 + 10_000, 1)
            .unwrap()
    );
    assert!(store.clear_sessions().unwrap() >= 1);

    store.release_lease("test-lease", "pod-a").unwrap();
    store.release_lease("test-lease", "pod-b").unwrap();
    assert!(
        store
            .try_acquire_lease("test-lease", "pod-a", t0, 5_000)
            .unwrap()
    );
    assert!(
        !store
            .try_acquire_lease("test-lease", "pod-b", t0 + 1_000, 5_000)
            .unwrap()
    );
    assert!(
        store
            .try_acquire_lease("test-lease", "pod-a", t0 + 2_000, 5_000)
            .unwrap()
    );
    assert!(
        store
            .try_acquire_lease("test-lease", "pod-b", t0 + 7_000, 5_000)
            .unwrap()
    );
    store.release_lease("test-lease", "pod-b").unwrap();

    // 9. 清理测试数据
    assert!(store.delete_service_target("svc-mysql-1").unwrap());
    assert!(store.delete_agent_group("grp-mysql").unwrap());
    assert!(store.delete_setting("mysql_test_key").unwrap());
    assert!(store.delete_notification_channel("ch-mysql-1").unwrap());
    assert!(store.delete_notification_group("ng-mysql-1").unwrap());
    assert!(store.delete_agent_data(agent_id).unwrap());
    assert!(store.find_agent(agent_id).unwrap().is_none());
}

#[test]
#[ignore = "requires live MySQL via LANX_MYSQL_TEST_DSN"]
fn mysql_concurrent_same_agent_reports_keep_traffic_consistent() {
    use std::sync::{Arc, Barrier};

    let dsn = std::env::var("LANX_MYSQL_TEST_DSN")
        .unwrap_or_else(|_| "mysql://root:lanxpass@127.0.0.1:3306/lanx".to_owned());
    let store_a = MysqlDriver.open(&dsn).expect("open store a");
    let store_b = MysqlDriver.open(&dsn).expect("open store b");
    let t0 = 1_700_000_000_000_u64;

    for iteration in 0..20_u32 {
        let agent_id = format!("example-race-{}-{iteration}", std::process::id());
        let _ = store_a.delete_agent_data(&agent_id);
        store_a
            .save_report(&sample_report(&agent_id, t0, 1000, 500, 100), t0)
            .expect("seed traffic baseline");

        let barrier = Arc::new(Barrier::new(2));
        let mid = sample_report(&agent_id, t0 + 5_000, 1600, 800, 105);
        let late = sample_report(&agent_id, t0 + 10_000, 2500, 1200, 110);

        let barrier_a = Arc::clone(&barrier);
        let store_a_thread = Arc::clone(&store_a);
        let handle_a = std::thread::spawn(move || {
            barrier_a.wait();
            store_a_thread
                .save_report(&mid, t0 + 5_000)
                .expect("save mid report");
        });
        let barrier_b = Arc::clone(&barrier);
        let store_b_thread = Arc::clone(&store_b);
        let handle_b = std::thread::spawn(move || {
            barrier_b.wait();
            store_b_thread
                .save_report(&late, t0 + 10_000)
                .expect("save late report");
        });
        handle_a.join().expect("join store a thread");
        handle_b.join().expect("join store b thread");

        let daily = store_a
            .traffic_daily(&agent_id, "2023-11-14", "2023-11-15", Some("eth0"))
            .expect("read traffic daily");
        assert_eq!(daily.len(), 1, "iteration {iteration}");
        assert_eq!(
            (daily[0].rx_bytes, daily[0].tx_bytes),
            (1500, 700),
            "concurrent reports must be attributed exactly once (iteration {iteration})"
        );
        store_a.delete_agent_data(&agent_id).unwrap();
    }
}
