// 公开 API 与流量统计接口测试
// Tests for public API and traffic endpoints
use super::*;

#[test]
fn public_agents_api_is_readable_without_a_session_and_hides_details() {
    let harness = harness_with_public_report();
    let response = harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(response.status, 200);
    assert_eq!(response.content_type, "application/json");
    assert_eq!(
        response_header(&response, "Cache-Control"),
        Some("no-store")
    );

    let json = body_json(&response);
    assert_eq!(json.get("ok"), Some(&Value::Bool(true)));
    assert_eq!(json.get("server_time_ms"), Some(&Value::from(START_MS)));
    assert_eq!(
        json.get("offline_after_seconds"),
        Some(&Value::from(OFFLINE_AFTER_SECONDS))
    );
    assert!(json.get("history").is_none());

    let agent = json
        .get("agents")
        .and_then(Value::as_array)
        .and_then(|agents| agents.first())
        .expect("public agent entry");
    assert_eq!(
        agent.get("agent_id").and_then(Value::as_str),
        Some("example-agent-01")
    );
    assert_eq!(
        agent.get("hostname").and_then(Value::as_str),
        Some("example-host")
    );
    assert_eq!(agent.get("online"), Some(&Value::Bool(true)));
    assert_eq!(agent.get("last_seen_ms"), Some(&Value::from(START_MS)));
    assert_eq!(agent.get("uptime_seconds"), Some(&Value::from(3600u64)));
    assert_eq!(agent.get("cpu_percent").and_then(Value::as_f64), Some(12.5));
    assert_eq!(
        agent.get("memory_total_bytes").and_then(Value::as_u64),
        Some(1024)
    );
    assert_eq!(
        agent.get("memory_used_bytes").and_then(Value::as_u64),
        Some(512)
    );
    assert_eq!(
        agent.get("swap_total_bytes").and_then(Value::as_u64),
        Some(2048)
    );
    assert_eq!(
        agent.get("swap_used_bytes").and_then(Value::as_u64),
        Some(128)
    );
    assert_eq!(
        agent.get("disk_total_bytes").and_then(Value::as_u64),
        Some(150)
    );
    assert_eq!(
        agent.get("disk_used_bytes").and_then(Value::as_u64),
        Some(50)
    );
    assert_eq!(agent.get("net_rx_bytes").and_then(Value::as_u64), Some(150));
    assert_eq!(agent.get("net_tx_bytes").and_then(Value::as_u64), Some(225));
    assert_eq!(
        agent.get("net_rx_bytes_per_sec").and_then(Value::as_f64),
        Some(2.0)
    );
    assert_eq!(
        agent.get("net_tx_bytes_per_sec").and_then(Value::as_f64),
        Some(3.0)
    );
    let load = agent.get("load").expect("load object");
    assert_eq!(load.get("one").and_then(Value::as_f64), Some(1.0));
    assert_eq!(load.get("five").and_then(Value::as_f64), Some(2.0));
    assert_eq!(load.get("fifteen").and_then(Value::as_f64), Some(3.0));

    for hidden in [
        "first_seen_ms",
        "latest",
        "disks",
        "networks",
        "gpus",
        "processes",
        "connections",
        "traffic",
    ] {
        assert!(agent.get(hidden).is_none(), "{hidden}");
    }
}

#[test]
fn public_agents_api_is_disabled_by_configuration() {
    let harness = harness_with_homepage(Some(ADMIN_PASSWORD), false);
    let response = harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents",
        None,
        &[],
        b"",
        false,
    ));
    assert_error(&response, 401, "unauthorized");

    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let with_session = harness
        .app
        .handle(&get_with_cookie("/api/v1/public/agents", None, &cookie));
    assert_error(&with_session, 401, "unauthorized");
}

#[test]
fn public_agents_api_only_accepts_get() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let response = harness.app.handle(&request(
        "POST",
        "/api/v1/public/agents",
        None,
        &[],
        b"",
        false,
    ));
    assert_error(&response, 405, "method_not_allowed");
}

#[test]
fn public_agents_api_returns_nulls_without_a_latest_report() {
    let summary = AgentSummary {
        agent_id: "example-agent-01".to_owned(),
        hostname: "example-host".to_owned(),
        os: "linux".to_owned(),
        arch: "x86_64".to_owned(),
        agent_version: "0.1.0".to_owned(),
        first_seen_ms: START_MS - 10_000,
        last_seen_ms: START_MS - 5_000,
        latest: None,
    };
    let store: Arc<dyn Store> = Arc::new(MockStore {
        agents: vec![summary],
        history: Vec::new(),
        fail_list: false,
        fail_history: false,
    });
    let harness = harness_with_store(store, Some(ADMIN_PASSWORD));
    let response = harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(response.status, 200);
    let json = body_json(&response);
    let agent = json
        .get("agents")
        .and_then(Value::as_array)
        .and_then(|agents| agents.first())
        .expect("public agent entry");
    for field in [
        "uptime_seconds",
        "cpu_percent",
        "memory_total_bytes",
        "memory_used_bytes",
        "swap_total_bytes",
        "swap_used_bytes",
        "disk_total_bytes",
        "disk_used_bytes",
        "net_rx_bytes",
        "net_tx_bytes",
        "net_rx_bytes_per_sec",
        "net_tx_bytes_per_sec",
        "load",
    ] {
        assert_eq!(agent.get(field), Some(&Value::Null), "{field}");
    }
}

#[test]
fn public_agents_api_respects_json_and_response_limits() {
    let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
    store.migrate().expect("migrate the in-memory store");
    let limited_json = harness_with_limits(
        Arc::clone(&store),
        None,
        Arc::new(ResponseBudget::new(MAX_WEB_RESPONSE_BYTES)),
        64,
        true,
    );
    assert_error(
        &limited_json.app.handle(&request(
            "GET",
            "/api/v1/public/agents",
            None,
            &[],
            b"",
            false,
        )),
        503,
        "internal_error",
    );

    let limited_budget = harness_with_limits(
        store,
        None,
        Arc::new(ResponseBudget::new(16)),
        MAX_API_JSON_BYTES,
        true,
    );
    assert_error(
        &limited_budget.app.handle(&request(
            "GET",
            "/api/v1/public/agents",
            None,
            &[],
            b"",
            false,
        )),
        503,
        "internal_error",
    );
}

#[test]
fn parses_traffic_query_defaults_and_parameters() {
    let now = 1_700_000_000_000;
    let default = parse_traffic_query(None, now).expect("default query");
    assert_eq!(default.from, "2023-10-16");
    assert_eq!(default.to, "2023-11-14");
    assert_eq!(default.interface, None);

    let explicit = parse_traffic_query(
        Some("from=2024-01-01&to=2024-01-31&interface=example%30&ignored=1"),
        now,
    )
    .expect("explicit query");
    assert_eq!(explicit.from, "2024-01-01");
    assert_eq!(explicit.to, "2024-01-31");
    assert_eq!(explicit.interface.as_deref(), Some("example0"));
}

#[test]
fn rejects_invalid_traffic_queries() {
    let now = 1_700_000_000_000;
    let long_interface = format!("interface={}", "a".repeat(129));
    let cases = [
        "from=".to_owned(),
        "to=2024-13-01".to_owned(),
        "from=2024-02-30&to=2024-03-01".to_owned(),
        "from=2024-02-02&to=2024-02-01".to_owned(),
        "from=2020-01-01&to=2024-01-01".to_owned(),
        "interface=".to_owned(),
        "interface=%00".to_owned(),
        long_interface,
        "from=%zz".to_owned(),
        "from=2024-01-01&to=2024-01-01&from=bad".to_owned(),
    ];
    for case in cases {
        assert!(parse_traffic_query(Some(&case), now).is_none(), "{case}");
    }
}

#[test]
fn accepts_a_traffic_span_of_366_days() {
    let now = 1_700_000_000_000;
    assert!(parse_traffic_query(Some("from=2024-01-01&to=2024-12-31"), now).is_some());
    assert!(parse_traffic_query(Some("from=2024-01-01&to=2025-01-01"), now).is_none());
}

fn day_ms(day: &str) -> u64 {
    let days = parse_day(day).expect("example day");
    u64::try_from(days).expect("non-negative day") * MILLIS_PER_DAY
}

fn network(interface: &str, rx_bytes: u64, tx_bytes: u64) -> NetworkMetrics {
    NetworkMetrics {
        interface: interface.to_owned(),
        rx_bytes,
        tx_bytes,
        rx_bytes_per_sec: 1.0,
        tx_bytes_per_sec: 2.0,
        mac_address: None,
        ipv4_addrs: Vec::new(),
        ipv6_addrs: Vec::new(),
    }
}

fn traffic_report(
    timestamp_ms: u64,
    uptime_seconds: u64,
    networks: Vec<NetworkMetrics>,
) -> AgentReport {
    let mut report = sample_report("example-agent-01", timestamp_ms);
    report.metrics.uptime_seconds = uptime_seconds;
    report.metrics.networks = networks;
    report
}

fn seed_traffic(store: &Arc<dyn Store>) {
    let entries = [
        ("2024-01-01", 100, 1000, 2000, 50, 60),
        ("2024-01-02", 200, 1500, 2600, 80, 100),
        ("2024-01-03", 300, 1800, 3000, 90, 120),
    ];
    for (day, uptime, rx0, tx0, rx1, tx1) in entries {
        let received = day_ms(day);
        let report = traffic_report(
            received,
            uptime,
            vec![network("example0", rx0, tx0), network("example1", rx1, tx1)],
        );
        store
            .save_report(&report, received)
            .expect("save the example traffic report");
    }
}

#[test]
fn traffic_api_returns_daily_totals_and_filters_by_interface() {
    let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
    store.migrate().expect("migrate the in-memory store");
    seed_traffic(&store);
    let harness = harness_with_store(store, Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);

    let response = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/traffic",
        Some("from=2024-01-01&to=2024-01-03"),
        &cookie,
    ));
    assert_eq!(response.status, 200);
    assert_eq!(
        response_header(&response, "Cache-Control"),
        Some("no-store")
    );
    let json = body_json(&response);
    assert_eq!(json.get("ok"), Some(&Value::Bool(true)));
    assert_eq!(
        json.get("agent_id").and_then(Value::as_str),
        Some("example-agent-01")
    );
    assert_eq!(json.get("from").and_then(Value::as_str), Some("2024-01-01"));
    assert_eq!(json.get("to").and_then(Value::as_str), Some("2024-01-03"));
    assert_eq!(json.get("timezone").and_then(Value::as_str), Some("UTC"));
    let days = json.get("days").and_then(Value::as_array).expect("days");
    assert_eq!(days.len(), 2);
    assert_eq!(
        days[0].get("day").and_then(Value::as_str),
        Some("2024-01-02")
    );
    assert_eq!(days[0].get("rx_bytes").and_then(Value::as_u64), Some(530));
    assert_eq!(days[0].get("tx_bytes").and_then(Value::as_u64), Some(640));
    assert_eq!(
        days[1].get("day").and_then(Value::as_str),
        Some("2024-01-03")
    );
    assert_eq!(days[1].get("rx_bytes").and_then(Value::as_u64), Some(310));
    assert_eq!(days[1].get("tx_bytes").and_then(Value::as_u64), Some(420));
    let totals = json.get("totals").expect("totals");
    assert_eq!(totals.get("rx_bytes").and_then(Value::as_u64), Some(840));
    assert_eq!(totals.get("tx_bytes").and_then(Value::as_u64), Some(1060));

    let filtered = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/traffic",
        Some("from=2024-01-01&to=2024-01-03&interface=example1"),
        &cookie,
    ));
    assert_eq!(filtered.status, 200);
    let json = body_json(&filtered);
    let days = json.get("days").and_then(Value::as_array).expect("days");
    assert_eq!(days.len(), 2);
    assert_eq!(days[0].get("rx_bytes").and_then(Value::as_u64), Some(30));
    assert_eq!(days[0].get("tx_bytes").and_then(Value::as_u64), Some(40));
    assert_eq!(days[1].get("rx_bytes").and_then(Value::as_u64), Some(10));
    assert_eq!(days[1].get("tx_bytes").and_then(Value::as_u64), Some(20));
    let totals = json.get("totals").expect("totals");
    assert_eq!(totals.get("rx_bytes").and_then(Value::as_u64), Some(40));
    assert_eq!(totals.get("tx_bytes").and_then(Value::as_u64), Some(60));
}

#[test]
fn traffic_api_defaults_to_thirty_days_and_returns_an_empty_shape() {
    let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
    store.migrate().expect("migrate the in-memory store");
    seed_traffic(&store);
    let harness = harness_with_store(store, Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);

    let response = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/traffic",
        None,
        &cookie,
    ));
    assert_eq!(response.status, 200);
    let json = body_json(&response);
    assert_eq!(json.get("from").and_then(Value::as_str), Some("2023-10-16"));
    assert_eq!(json.get("to").and_then(Value::as_str), Some("2023-11-14"));
    assert_eq!(
        json.get("days").and_then(Value::as_array).map(Vec::len),
        Some(0)
    );
    let totals = json.get("totals").expect("totals");
    assert_eq!(totals.get("rx_bytes").and_then(Value::as_u64), Some(0));
    assert_eq!(totals.get("tx_bytes").and_then(Value::as_u64), Some(0));
}

#[test]
fn traffic_api_requires_a_session_and_rejects_bad_input_and_unknown_agents() {
    let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
    store.migrate().expect("migrate the in-memory store");
    seed_traffic(&store);
    let harness = harness_with_store(store, Some(ADMIN_PASSWORD));

    let unauthorized = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/traffic",
        Some("from=2024-01-01&to=2024-01-03"),
        "",
    ));
    assert_error(&unauthorized, 401, "unauthorized");

    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let unknown = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-unknown/traffic",
        Some("from=2024-01-01&to=2024-01-03"),
        &cookie,
    ));
    assert_error(&unknown, 404, "not_found");

    let invalid_day = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/traffic",
        Some("from=2024-02-30&to=2024-03-01"),
        &cookie,
    ));
    assert_error(&invalid_day, 400, "bad_request");

    let invalid_agent = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/bad%20id/traffic",
        Some("from=2024-01-01&to=2024-01-03"),
        &cookie,
    ));
    assert_error(&invalid_agent, 400, "bad_request");

    let method = harness.app.handle(&request(
        "POST",
        "/api/v1/agents/example-agent-01/traffic",
        None,
        &[("cookie", &cookie)],
        b"",
        false,
    ));
    assert_error(&method, 405, "method_not_allowed");
}

#[test]
fn traffic_api_respects_the_json_limit() {
    let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
    store.migrate().expect("migrate the in-memory store");
    seed_traffic(&store);
    let harness = harness_with_limits(
        store,
        Some(ADMIN_PASSWORD),
        Arc::new(ResponseBudget::new(MAX_WEB_RESPONSE_BYTES)),
        64,
        true,
    );
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let response = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/traffic",
        Some("from=2024-01-01&to=2024-01-03"),
        &cookie,
    ));
    assert_error(&response, 503, "internal_error");
}
