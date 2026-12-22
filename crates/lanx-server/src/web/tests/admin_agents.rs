// 后台节点、元数据、在线历史与服务状态测试
// Tests for admin agents, metadata, online history, and service status
use super::*;

fn admin_post(path: &str, cookie: &str) -> HttpRequest {
    request(
        "POST",
        path,
        None,
        &[("content-type", "application/json"), ("cookie", cookie)],
        b"{}",
        false,
    )
}

#[test]
fn admin_agents_lists_config_and_webui_sources() {
    let harness = harness_with_config_agents(&["example-config"]);
    harness
        .store
        .save_report(&sample_report("example-webui", START_MS), START_MS)
        .expect("save the example report");
    harness
        .store
        .upsert_agent_credential("example-webui", &[0x11; 32], 1_000)
        .expect("store the example credential");

    let unauthorized = harness.app.handle(&request(
        "GET",
        "/api/v1/admin/agents",
        None,
        &[],
        b"",
        false,
    ));
    assert_error(&unauthorized, 401, "unauthorized");

    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let response = harness
        .app
        .handle(&get_with_cookie("/api/v1/admin/agents", None, &cookie));
    assert_eq!(response.status, 200);
    assert_eq!(
        response_header(&response, "Cache-Control"),
        Some("no-store")
    );
    let json = body_json(&response);
    assert_eq!(json.get("ok"), Some(&Value::Bool(true)));
    let agents = json
        .get("agents")
        .and_then(Value::as_array)
        .expect("agents array");
    assert_eq!(agents.len(), 2);

    let config = &agents[0];
    assert_eq!(
        config.get("agent_id").and_then(Value::as_str),
        Some("example-config")
    );
    assert_eq!(config.get("source").and_then(Value::as_str), Some("webui"));
    assert_eq!(config.get("created_at_ms"), Some(&Value::from(1_000u64)));
    assert_eq!(config.get("online"), Some(&Value::Bool(false)));
    assert_eq!(config.get("hostname"), Some(&Value::Null));
    assert_eq!(config.get("last_seen_ms"), Some(&Value::Null));

    let webui = &agents[1];
    assert_eq!(
        webui.get("agent_id").and_then(Value::as_str),
        Some("example-webui")
    );
    assert_eq!(webui.get("source").and_then(Value::as_str), Some("webui"));
    assert_eq!(webui.get("created_at_ms"), Some(&Value::from(1_000u64)));
    assert_eq!(webui.get("online"), Some(&Value::Bool(true)));
    assert_eq!(
        webui.get("hostname").and_then(Value::as_str),
        Some("example-host")
    );
    assert_eq!(webui.get("last_seen_ms"), Some(&Value::from(START_MS)));
}

#[test]
fn admin_create_returns_the_token_once_and_stores_its_digest() {
    let harness = harness_with_config_agents(&[]);
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let response = harness
        .app
        .handle(&admin_post("/api/v1/admin/agents", &cookie));
    assert_eq!(response.status, 200);

    let json = body_json(&response);
    assert_eq!(json.get("ok"), Some(&Value::Bool(true)));
    let agent_id = json
        .get("agent_id")
        .and_then(Value::as_str)
        .expect("agent id")
        .to_owned();
    let token = json
        .get("token")
        .and_then(Value::as_str)
        .expect("token")
        .to_owned();
    assert!(agent_id.starts_with("agent-"));
    assert_eq!(agent_id.len(), "agent-".len() + 16);
    assert_eq!(token.len(), 64);
    assert!(
        token
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    );
    assert_eq!(
        harness
            .store
            .agent_credential_digest(&agent_id)
            .expect("credential digest"),
        Some(token_digest(&token))
    );

    let listed = harness
        .app
        .handle(&get_with_cookie("/api/v1/admin/agents", None, &cookie));
    let json = body_json(&listed);
    let agents = json
        .get("agents")
        .and_then(Value::as_array)
        .expect("agents array");
    assert_eq!(agents.len(), 1);
    assert!(agents[0].get("token").is_none());
    assert_eq!(agents[0].get("created_at_ms"), Some(&Value::from(START_MS)));
}

#[test]
fn admin_rotate_and_delete_manage_only_webui_agents() {
    let harness = harness_with_config_agents(&["example-config"]);
    harness
        .store
        .upsert_agent_credential("example-webui", &[0x22; 32], 1_000)
        .expect("store the example credential");
    harness
        .store
        .save_report(&sample_report("example-webui", START_MS), START_MS)
        .expect("save the example report");
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);

    let rotate = harness.app.handle(&admin_post(
        "/api/v1/admin/agents/example-webui/rotate",
        &cookie,
    ));
    assert_eq!(rotate.status, 200);
    let json = body_json(&rotate);
    assert_eq!(json.get("ok"), Some(&Value::Bool(true)));
    assert_eq!(
        json.get("agent_id").and_then(Value::as_str),
        Some("example-webui")
    );
    let token = json
        .get("token")
        .and_then(Value::as_str)
        .expect("rotated token")
        .to_owned();
    assert_eq!(
        harness
            .store
            .agent_credential_digest("example-webui")
            .expect("credential digest"),
        Some(token_digest(&token))
    );

    let rotate_config = harness.app.handle(&admin_post(
        "/api/v1/admin/agents/example-config/rotate",
        &cookie,
    ));
    assert_eq!(rotate_config.status, 200);
    assert_error(
        &harness.app.handle(&admin_post(
            "/api/v1/admin/agents/example-unknown/rotate",
            &cookie,
        )),
        404,
        "not_found",
    );

    let delete = harness.app.handle(&admin_post(
        "/api/v1/admin/agents/example-webui/delete",
        &cookie,
    ));
    assert_eq!(delete.status, 200);
    assert_eq!(body_json(&delete).get("ok"), Some(&Value::Bool(true)));
    assert!(harness.store.list_agents().expect("agents").is_empty());
    assert_eq!(
        harness
            .store
            .agent_credential_digest("example-webui")
            .expect("credential digest"),
        None
    );

    let delete_config = harness.app.handle(&admin_post(
        "/api/v1/admin/agents/example-config/delete",
        &cookie,
    ));
    assert_eq!(delete_config.status, 200);
    assert_error(
        &harness.app.handle(&admin_post(
            "/api/v1/admin/agents/example-unknown/delete",
            &cookie,
        )),
        404,
        "not_found",
    );
}

#[test]
fn admin_post_requires_a_session_and_json_content_type() {
    let harness = harness_with_config_agents(&[]);
    let no_session = harness.app.handle(&request(
        "POST",
        "/api/v1/admin/agents",
        None,
        &[("content-type", "application/json")],
        b"{}",
        false,
    ));
    assert_error(&no_session, 401, "unauthorized");

    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let no_type = harness.app.handle(&request(
        "POST",
        "/api/v1/admin/agents",
        None,
        &[("cookie", cookie.as_str())],
        b"{}",
        false,
    ));
    assert_error(&no_type, 415, "bad_request");

    let wrong_type = harness.app.handle(&request(
        "POST",
        "/api/v1/admin/agents",
        None,
        &[("content-type", "text/plain"), ("cookie", cookie.as_str())],
        b"{}",
        false,
    ));
    assert_error(&wrong_type, 415, "bad_request");

    let malformed = harness.app.handle(&request(
        "POST",
        "/api/v1/admin/agents",
        None,
        &[
            ("content-type", "application/json"),
            ("cookie", cookie.as_str()),
        ],
        b"{",
        false,
    ));
    assert_error(&malformed, 400, "bad_request");

    let array = harness.app.handle(&request(
        "POST",
        "/api/v1/admin/agents",
        None,
        &[
            ("content-type", "application/json"),
            ("cookie", cookie.as_str()),
        ],
        b"[]",
        false,
    ));
    assert_error(&array, 400, "bad_request");

    let oversized = harness.app.handle(&request(
        "POST",
        "/api/v1/admin/agents",
        None,
        &[
            ("content-type", "application/json"),
            ("cookie", cookie.as_str()),
        ],
        &vec![b' '; MAX_ADMIN_BODY_BYTES + 1],
        false,
    ));
    assert_error(&oversized, 413, "payload_too_large");

    let labeled = harness.app.handle(&request(
        "POST",
        "/api/v1/admin/agents",
        None,
        &[
            ("content-type", "application/json"),
            ("cookie", cookie.as_str()),
        ],
        b"{\"label\":\"example\"}",
        false,
    ));
    assert_eq!(labeled.status, 200);

    let method = harness.app.handle(&get_with_cookie(
        "/api/v1/admin/agents/example/rotate",
        None,
        &cookie,
    ));
    assert_error(&method, 405, "method_not_allowed");
}

pub(super) fn save_example_report(store: &Arc<dyn Store>, agent_id: &str) {
    store
        .save_report(&sample_report(agent_id, START_MS), START_MS)
        .expect("save the example report");
}

pub(super) fn admin_json_request(path: &str, cookie: &str, body: &str) -> HttpRequest {
    request(
        "POST",
        path,
        None,
        &[("content-type", "application/json"), ("cookie", cookie)],
        body.as_bytes(),
        false,
    )
}

#[test]
fn private_agents_expose_metadata_and_omit_first_seen() {
    let harness = harness(Some(ADMIN_PASSWORD));
    save_example_report(&harness.store, "example-agent-01");
    harness
        .store
        .upsert_agent_metadata(
            "example-agent-01",
            &lanx_db::AgentMetadataInput {
                display_name: Some("Example Host".to_owned()),
                tags: vec!["example".to_owned()],
                group_name: Some("example-group".to_owned()),
                display_index: 3,
                hide_for_guest: false,
                note: Some("example note".to_owned()),
                public_note: Some("example public note".to_owned()),
                region: None,
                enable_ddns: false,
                ddns_profiles: Vec::new(),
                report_interval_seconds: None,
            },
        )
        .expect("store the example metadata");
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let response = harness
        .app
        .handle(&get_with_cookie("/api/v1/agents", None, &cookie));
    assert_eq!(response.status, 200);
    let json = body_json(&response);
    let agent = json
        .get("agents")
        .and_then(Value::as_array)
        .and_then(|agents| agents.first())
        .expect("agent entry");
    assert_eq!(
        agent.get("display_name").and_then(Value::as_str),
        Some("Example Host")
    );
    assert_eq!(agent.get("tags"), Some(&serde_json::json!(["example"])));
    assert_eq!(
        agent.get("group_name").and_then(Value::as_str),
        Some("example-group")
    );
    assert_eq!(agent.get("display_index").and_then(Value::as_i64), Some(3));
    assert_eq!(agent.get("hide_for_guest"), Some(&Value::Bool(false)));
    assert_eq!(
        agent.get("note").and_then(Value::as_str),
        Some("example note")
    );
    assert_eq!(
        agent.get("public_note").and_then(Value::as_str),
        Some("example public note")
    );
    assert!(agent.get("first_seen_ms").is_none());
}

#[test]
fn public_agent_endpoints_hide_guest_agents() {
    let harness = harness(Some(ADMIN_PASSWORD));
    save_example_report(&harness.store, "example-visible");
    save_example_report(&harness.store, "example-hidden");
    harness
        .store
        .upsert_agent_metadata(
            "example-visible",
            &lanx_db::AgentMetadataInput {
                note: Some("example private note".to_owned()),
                public_note: Some("example public note".to_owned()),
                ..lanx_db::AgentMetadataInput::default()
            },
        )
        .expect("store the example public note");
    harness
        .store
        .upsert_agent_metadata(
            "example-hidden",
            &lanx_db::AgentMetadataInput {
                hide_for_guest: true,
                ..lanx_db::AgentMetadataInput::default()
            },
        )
        .expect("hide the example agent");

    let list = harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(list.status, 200);
    let json = body_json(&list);
    let ids: Vec<&str> = json
        .get("agents")
        .and_then(Value::as_array)
        .expect("agents array")
        .iter()
        .filter_map(|agent| agent.get("agent_id").and_then(Value::as_str))
        .collect();
    assert_eq!(ids, vec!["example-visible"]);
    let visible = json
        .get("agents")
        .and_then(Value::as_array)
        .and_then(|agents| agents.first())
        .expect("visible agent");
    assert_eq!(
        visible.get("public_note").and_then(Value::as_str),
        Some("example public note")
    );
    assert!(!String::from_utf8_lossy(&list.body).contains("example private note"));

    for path in [
        "/api/v1/public/agents/example-hidden",
        "/api/v1/public/agents/example-hidden/history",
        "/api/v1/public/agents/example-hidden/traffic",
    ] {
        let response = harness
            .app
            .handle(&request("GET", path, None, &[], b"", false));
        assert_error(&response, 404, "not_found");
    }
    let unknown = harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents/example-unknown",
        None,
        &[],
        b"",
        false,
    ));
    assert_error(&unknown, 404, "not_found");

    let detail = harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents/example-visible",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(detail.status, 200);
    let json = body_json(&detail);
    let agent = json.get("agent").expect("agent object");
    assert!(agent.get("latest").is_some_and(Value::is_object));
    assert!(agent.get("first_seen_ms").is_none());
}

#[test]
fn online_history_reports_periods_days_and_sla() {
    let harness = harness(Some(ADMIN_PASSWORD));
    save_example_report(&harness.store, "example-agent-01");
    harness
        .store
        .record_online("example-agent-01", START_MS - 10_000, 30_000)
        .expect("record the first activity");
    harness
        .store
        .record_online("example-agent-01", START_MS, 30_000)
        .expect("record the second activity");
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);

    let response = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/online-history",
        Some("days=1"),
        &cookie,
    ));
    assert_eq!(response.status, 200);
    let json = body_json(&response);
    assert_eq!(json.get("days"), Some(&Value::from(1u64)));
    assert_eq!(json.get("max_days"), Some(&Value::from(30u64)));
    assert_eq!(json.get("timezone").and_then(Value::as_str), Some("UTC"));
    assert_eq!(
        json.get("observed_start_ms").and_then(Value::as_u64),
        Some(START_MS - 10_000)
    );
    assert_eq!(
        json.get("total_online_ms").and_then(Value::as_u64),
        Some(10_000)
    );
    assert_eq!(
        json.get("total_offline_ms").and_then(Value::as_u64),
        Some(0)
    );
    assert_eq!(json.get("currently_online"), Some(&Value::Bool(true)));
    let sla = json
        .get("sla_percent")
        .and_then(Value::as_f64)
        .expect("SLA percentage");
    assert!((sla - 100.0).abs() < 1e-6, "unexpected sla: {sla}");
    // 默认不返回详细在线时间段，即使已登录也是空数组
    // Detailed online periods stay hidden by default even when authenticated
    assert_eq!(json.get("periods_visible"), Some(&Value::Bool(false)));
    assert_eq!(
        json.get("periods").and_then(Value::as_array).map(Vec::len),
        Some(0)
    );

    // 显式开启 show_online_periods 后，已登录请求可见明细，未登录公开请求仍隐藏
    // After enabling show_online_periods, authenticated requests receive periods while public requests stay hidden
    let enable = harness.app.handle(&admin_json_request(
        "/api/v1/admin/settings",
        &cookie,
        "{\"settings\":{\"show_online_periods\":true}}",
    ));
    assert_eq!(enable.status, 200);
    let authed_enabled = body_json(&harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/online-history",
        Some("days=1"),
        &cookie,
    )));
    assert_eq!(
        authed_enabled.get("periods_visible"),
        Some(&Value::Bool(true))
    );
    let periods = authed_enabled
        .get("periods")
        .and_then(Value::as_array)
        .expect("periods array");
    assert_eq!(periods.len(), 1);
    assert_eq!(
        periods[0].get("start_ms"),
        Some(&Value::from(START_MS - 10_000))
    );
    assert_eq!(periods[0].get("end_ms"), Some(&Value::from(START_MS)));
    assert_eq!(periods[0].get("ongoing"), Some(&Value::Bool(true)));
    let public_enabled = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents/example-agent-01/online-history",
        Some("days=1"),
        &[],
        b"",
        false,
    )));
    assert_eq!(
        public_enabled.get("periods_visible"),
        Some(&Value::Bool(false))
    );
    assert_eq!(
        public_enabled
            .get("periods")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(0)
    );
    let daily = json
        .get("daily")
        .and_then(Value::as_array)
        .expect("daily array");
    assert_eq!(daily.len(), 1);
    assert_eq!(
        daily[0].get("online_ms").and_then(Value::as_u64),
        Some(10_000)
    );

    // 无上报数据的实例返回 null SLA 与 null 观测起点，不计为低 SLA
    // An agent without reports returns null SLA and observed start instead of a low SLA
    let empty = body_json(&harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-empty/online-history",
        Some("days=7"),
        &cookie,
    )));
    assert_eq!(empty.get("observed_start_ms"), Some(&Value::Null));
    assert_eq!(empty.get("sla_percent"), Some(&Value::Null));
    assert_eq!(
        empty.get("total_online_ms").and_then(Value::as_u64),
        Some(0)
    );
    assert_eq!(
        empty.get("total_offline_ms").and_then(Value::as_u64),
        Some(0)
    );
    assert_eq!(
        empty.get("total_no_data_ms").and_then(Value::as_u64),
        Some(0)
    );

    // 服务端停机时段计入无数据，从 SLA 分母与离线时长中剔除
    // Server downtime counts as no-data and is excluded from the SLA denominator and offline duration
    harness
        .store
        .record_server_shutdown(START_MS - 8_000)
        .expect("record shutdown");
    harness
        .store
        .record_server_startup(START_MS - 3_000)
        .expect("record startup");
    let with_downtime = body_json(&harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/online-history",
        Some("days=1"),
        &cookie,
    )));
    assert_eq!(
        with_downtime
            .get("total_no_data_ms")
            .and_then(Value::as_u64),
        Some(5_000)
    );
    assert_eq!(
        with_downtime
            .get("total_offline_ms")
            .and_then(Value::as_u64),
        Some(0)
    );
    let downtime_sla = with_downtime
        .get("sla_percent")
        .and_then(Value::as_f64)
        .expect("sla percent");
    assert!((downtime_sla - 100.0).abs() < 0.01);
    let no_data_periods = with_downtime
        .get("no_data_periods")
        .and_then(Value::as_array)
        .expect("no_data_periods");
    assert_eq!(no_data_periods.len(), 1);
    assert_eq!(
        no_data_periods[0].get("start_ms").and_then(Value::as_u64),
        Some(START_MS - 8_000)
    );
    assert_eq!(
        no_data_periods[0].get("end_ms").and_then(Value::as_u64),
        Some(START_MS - 3_000)
    );
    let public_downtime = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents/example-agent-01/online-history",
        Some("days=1"),
        &[],
        b"",
        false,
    )));
    assert_eq!(
        public_downtime
            .get("no_data_periods")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(0)
    );

    let clamped = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/online-history",
        Some("days=999"),
        &cookie,
    ));
    assert_eq!(body_json(&clamped).get("days"), Some(&Value::from(30u64)));

    let invalid = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/online-history",
        Some("days=abc"),
        &cookie,
    ));
    assert_error(&invalid, 400, "bad_request");
}

#[test]
fn public_services_aggregate_latest_daily_and_uptime() {
    let harness = harness(None);
    harness
        .store
        .upsert_service_target(&ServiceTarget {
            id: "svc-example".to_owned(),
            name: "Example".to_owned(),
            kind: "https".to_owned(),
            target: "https://example.com".to_owned(),
            interval_seconds: 60,
            timeout_ms: 3000,
            enabled: true,
            groups: Vec::new(),
            agents: Vec::new(),
            created_ms: 1_000,
            updated_ms: 1_000,
        })
        .expect("store the example target");
    harness
        .store
        .save_service_results(
            "example-agent-01",
            &[
                lanx_db::ServiceResultRow {
                    service_id: "svc-example".to_owned(),
                    agent_id: "example-agent-01".to_owned(),
                    ok: true,
                    latency_ms: Some(20),
                    checked_ms: START_MS - 2_000,
                },
                lanx_db::ServiceResultRow {
                    service_id: "svc-example".to_owned(),
                    agent_id: "example-agent-01".to_owned(),
                    ok: false,
                    latency_ms: None,
                    checked_ms: START_MS - 1_000,
                },
            ],
        )
        .expect("store the example results");

    let response = harness.app.handle(&request(
        "GET",
        "/api/v1/public/services",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(response.status, 200);
    let json = body_json(&response);
    assert_eq!(json.get("revision"), Some(&Value::from(0u64)));
    let service = json
        .get("services")
        .and_then(Value::as_array)
        .and_then(|services| services.first())
        .expect("service entry");
    assert!(service.get("target").is_none());
    let latest = service
        .get("latest")
        .and_then(Value::as_array)
        .expect("latest array");
    assert_eq!(latest.len(), 1);
    assert_eq!(latest[0].get("ok"), Some(&Value::Bool(false)));
    let daily = service
        .get("daily")
        .and_then(Value::as_array)
        .expect("daily array");
    assert_eq!(daily.len(), 30);
    let today = daily.last().expect("today entry");
    assert_eq!(today.get("up").and_then(Value::as_u64), Some(1));
    assert_eq!(today.get("down").and_then(Value::as_u64), Some(1));
    assert_eq!(
        today.get("avg_latency_ms").and_then(Value::as_u64),
        Some(20)
    );
    assert_eq!(
        service.get("uptime_percent_30d").and_then(Value::as_f64),
        Some(50.0)
    );
}

#[test]
fn hidden_services_are_visible_to_sessions_and_include_minute_series() {
    let harness = harness(Some(ADMIN_PASSWORD));
    harness
        .store
        .upsert_agent_metadata(
            "example-agent-01",
            &lanx_db::AgentMetadataInput {
                hide_for_guest: true,
                ..Default::default()
            },
        )
        .expect("hide the example agent from guests");
    harness
        .store
        .upsert_service_target(&ServiceTarget {
            id: "svc-example".to_owned(),
            name: "Example HTTPS".to_owned(),
            kind: "https".to_owned(),
            target: "https://example.com".to_owned(),
            interval_seconds: 60,
            timeout_ms: 3000,
            enabled: true,
            groups: Vec::new(),
            agents: Vec::new(),
            created_ms: 1_000,
            updated_ms: 1_000,
        })
        .expect("store the example target");
    let older_bucket = (START_MS / 60_000 - 2) * 60_000;
    let recent_bucket = (START_MS / 60_000 - 1) * 60_000;
    harness
        .store
        .save_service_results(
            "example-agent-01",
            &[
                lanx_db::ServiceResultRow {
                    service_id: "svc-example".to_owned(),
                    agent_id: "example-agent-01".to_owned(),
                    ok: true,
                    latency_ms: Some(20),
                    checked_ms: older_bucket + 10_000,
                },
                lanx_db::ServiceResultRow {
                    service_id: "svc-example".to_owned(),
                    agent_id: "example-agent-01".to_owned(),
                    ok: false,
                    latency_ms: None,
                    checked_ms: older_bucket + 20_000,
                },
                lanx_db::ServiceResultRow {
                    service_id: "svc-example".to_owned(),
                    agent_id: "example-agent-01".to_owned(),
                    ok: true,
                    latency_ms: Some(40),
                    checked_ms: recent_bucket + 5_000,
                },
                lanx_db::ServiceResultRow {
                    service_id: "svc-example".to_owned(),
                    agent_id: "example-agent-01".to_owned(),
                    ok: true,
                    latency_ms: Some(60),
                    checked_ms: recent_bucket + 6_000,
                },
            ],
        )
        .expect("store the example results");

    let public_list = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/services",
        None,
        &[],
        b"",
        false,
    )));
    assert_eq!(
        public_list["services"][0]["latest"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );
    let public_series = harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents/example-agent-01/service-series",
        None,
        &[],
        b"",
        false,
    ));
    assert_error(&public_series, 404, "not_found");
    let unauth_private =
        harness
            .app
            .handle(&request("GET", "/api/v1/services", None, &[], b"", false));
    assert_error(&unauth_private, 401, "unauthorized");

    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let private_list = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/services",
        None,
        &[("cookie", cookie.as_str())],
        b"",
        false,
    )));
    assert_eq!(
        private_list["services"][0]["latest"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    let private_series = harness.app.handle(&request(
        "GET",
        "/api/v1/agents/example-agent-01/service-series",
        None,
        &[("cookie", cookie.as_str())],
        b"",
        false,
    ));
    assert_eq!(private_series.status, 200);
    let json = body_json(&private_series);
    assert_eq!(json["bucket_ms"].as_u64(), Some(60_000));
    assert_eq!(json["range_ms"].as_u64(), Some(86_400_000));
    let service = &json["services"][0];
    assert_eq!(service["name"].as_str(), Some("Example HTTPS"));
    let points = service["points"].as_array().expect("series points");
    assert_eq!(points.len(), 2);
    assert_eq!(points[0]["created_at"].as_u64(), Some(older_bucket));
    assert_eq!(points[0]["avg_delay"].as_f64(), Some(20.0));
    assert_eq!(points[0]["failure_rate"].as_f64(), Some(50.0));
    assert_eq!(points[1]["created_at"].as_u64(), Some(recent_bucket));
    assert_eq!(points[1]["avg_delay"].as_f64(), Some(50.0));
    assert_eq!(points[1]["failure_rate"].as_f64(), Some(0.0));
}
