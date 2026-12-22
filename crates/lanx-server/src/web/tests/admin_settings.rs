// 后台设置、服务 CRUD、资料、分组与版本显示测试
// Tests for admin settings, service CRUD, profile, groups, and version display
use super::*;

#[test]
fn public_config_decodes_stored_settings() {
    let harness = harness(None);
    let mut settings = std::collections::BTreeMap::new();
    settings.insert("site_title".to_owned(), "Example".to_owned());
    settings.insert("show_flag".to_owned(), "true".to_owned());
    settings.insert("fetch_interval_ms".to_owned(), "5000".to_owned());
    settings.insert(
        "links".to_owned(),
        "[{\"name\":\"Example\",\"url\":\"https://example.com\"}]".to_owned(),
    );
    harness
        .store
        .set_settings(&settings, START_MS)
        .expect("store the example settings");

    let response = harness.app.handle(&request(
        "GET",
        "/api/v1/public/config",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(response.status, 200);
    let config = body_json(&response)
        .get("config")
        .cloned()
        .expect("config object");
    assert_eq!(
        config.get("site_title").and_then(Value::as_str),
        Some("Example")
    );
    assert_eq!(config.get("show_flag"), Some(&Value::Bool(true)));
    assert_eq!(config.get("fetch_interval_ms"), Some(&Value::from(5_000)));
    assert_eq!(
        config.get("links").and_then(Value::as_array).map(Vec::len),
        Some(1)
    );
}

#[test]
fn admin_settings_validate_and_merge_values() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let initial = harness
        .app
        .handle(&get_with_cookie("/api/v1/admin/settings", None, &cookie));
    assert_eq!(initial.status, 200);
    assert_eq!(
        body_json(&initial).get("settings"),
        Some(&serde_json::json!({
            "disable_cartoon": true,
            "show_online_periods": false,
            "show_version": true,
            "show_version_guest": true,
            "show_version_auth": true,
            "offline_missed_reports": crate::scheduler::DEFAULT_OFFLINE_MISSED_REPORTS,
            "offline_after_seconds": OFFLINE_AFTER_SECONDS,
            "web_listen": "",
            "http_listen": "",
            "ws_listen": "",
            "tcp_listen": "",
            "web_tls_cert": "",
            "web_tls_key": "",
            "http_tls_cert": "",
            "http_tls_key": "",
            "ws_tls_cert": "",
            "ws_tls_key": "",
            "tls_reload_interval_seconds": crate::web::DEFAULT_TLS_RELOAD_INTERVAL_SECONDS
        }))
    );

    let invalid_offline = harness.app.handle(&admin_json_request(
        "/api/v1/admin/settings",
        &cookie,
        "{\"settings\":{\"offline_after_seconds\":4}}",
    ));
    assert_error(&invalid_offline, 400, "bad_request");
    let updated_offline = harness.app.handle(&admin_json_request(
        "/api/v1/admin/settings",
        &cookie,
        "{\"settings\":{\"offline_after_seconds\":240}}",
    ));
    assert_eq!(updated_offline.status, 200);
    assert_eq!(
        body_json(&updated_offline)
            .get("settings")
            .and_then(|s| s.get("offline_after_seconds"))
            .and_then(Value::as_u64),
        Some(240)
    );
    assert_eq!(harness.app.effective_offline_after_seconds(), 240);
    let invalid_missed = harness.app.handle(&admin_json_request(
        "/api/v1/admin/settings",
        &cookie,
        "{\"settings\":{\"offline_missed_reports\":1}}",
    ));
    assert_error(&invalid_missed, 400, "bad_request");
    let updated_missed = harness.app.handle(&admin_json_request(
        "/api/v1/admin/settings",
        &cookie,
        "{\"settings\":{\"offline_missed_reports\":4}}",
    ));
    assert_eq!(updated_missed.status, 200);
    assert_eq!(
        body_json(&updated_missed)
            .get("settings")
            .and_then(|s| s.get("offline_missed_reports"))
            .and_then(Value::as_u64),
        Some(4)
    );
    assert_eq!(
        harness.app.effective_offline_after_seconds(),
        4 * crate::scheduler::DEFAULT_REPORT_INTERVAL_SECONDS
    );
    let public_cfg = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/config",
        None,
        &[],
        b"",
        false,
    )));
    assert!(
        public_cfg
            .get("config")
            .and_then(|c| c.get("offline_after_seconds"))
            .is_none()
    );

    let response = harness.app.handle(&admin_json_request(
            "/api/v1/admin/settings",
            &cookie,
            "{\"settings\":{\"site_title\":\"Example\",\"theme_color\":\"#AABBCC\",\"fetch_interval_ms\":5000}}",
        ));
    assert_eq!(response.status, 200);
    let settings = body_json(&response)
        .get("settings")
        .cloned()
        .expect("settings object");
    assert_eq!(
        settings.get("site_title").and_then(Value::as_str),
        Some("Example")
    );
    assert_eq!(
        settings.get("theme_color").and_then(Value::as_str),
        Some("#aabbcc")
    );
    assert_eq!(settings.get("fetch_interval_ms"), Some(&Value::from(5_000)));

    let cleared = harness.app.handle(&admin_json_request(
        "/api/v1/admin/settings",
        &cookie,
        "{\"settings\":{\"font_family\":\"\",\"theme_color\":\"\"}}",
    ));
    assert_eq!(cleared.status, 200);
    let settings = body_json(&cleared)
        .get("settings")
        .cloned()
        .expect("settings object");
    assert_eq!(
        settings.get("font_family"),
        Some(&Value::String(String::new()))
    );
    assert_eq!(
        settings.get("theme_color"),
        Some(&Value::String(String::new()))
    );
    let public = harness.app.handle(&request(
        "GET",
        "/api/v1/public/config",
        None,
        &[],
        b"",
        false,
    ));
    let public_config = body_json(&public)
        .get("config")
        .cloned()
        .expect("public config object");
    assert_eq!(
        public_config.get("font_family"),
        Some(&Value::String(String::new()))
    );
    assert_eq!(
        public_config.get("theme_color"),
        Some(&Value::String(String::new()))
    );

    for body in [
        "{\"settings\":{\"unknown\":\"x\"}}",
        "{\"settings\":{\"theme_color\":\"blue\"}}",
        "{\"settings\":{\"fetch_interval_ms\":999}}",
        "{\"settings\":{\"show_flag\":\"true\"}}",
    ] {
        let invalid =
            harness
                .app
                .handle(&admin_json_request("/api/v1/admin/settings", &cookie, body));
        assert_error(&invalid, 400, "bad_request");
    }
    let no_type = harness.app.handle(&request(
        "POST",
        "/api/v1/admin/settings",
        None,
        &[("cookie", cookie.as_str())],
        b"{\"settings\":{}}",
        false,
    ));
    assert_error(&no_type, 415, "bad_request");
}

#[test]
fn admin_settings_accept_report_urls_without_exposing_to_public_config() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);

    let update = harness.app.handle(&admin_json_request(
            "/api/v1/admin/settings",
            &cookie,
            "{\"settings\":{\"report_http_url\":\"https://example.com:9529\",\"report_ws_url\":\"wss://example.com:9530\",\"report_tcp_url\":\"tcp://example.com:9531\"}}",
        ));
    assert_eq!(update.status, 200);

    let fetched = harness
        .app
        .handle(&get_with_cookie("/api/v1/admin/settings", None, &cookie));
    assert_eq!(fetched.status, 200);
    let settings = body_json(&fetched)
        .get("settings")
        .cloned()
        .expect("settings object");
    assert_eq!(
        settings.get("report_http_url").and_then(Value::as_str),
        Some("https://example.com:9529")
    );
    assert_eq!(
        settings.get("report_ws_url").and_then(Value::as_str),
        Some("wss://example.com:9530")
    );
    assert_eq!(
        settings.get("report_tcp_url").and_then(Value::as_str),
        Some("tcp://example.com:9531")
    );

    let public = harness.app.handle(&request(
        "GET",
        "/api/v1/public/config",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(public.status, 200);
    let public_config = body_json(&public)
        .get("config")
        .cloned()
        .expect("public config object");
    assert!(public_config.get("report_http_url").is_none());
    assert!(public_config.get("report_ws_url").is_none());
    assert!(public_config.get("report_tcp_url").is_none());

    for body in [
        "{\"settings\":{\"report_http_url\":\"ftp://example.com\"}}",
        "{\"settings\":{\"report_ws_url\":\"ws://user:pass@example.com:9530\"}}",
        "{\"settings\":{\"report_tcp_url\":\"tcp://\"}}",
        &format!(
            "{{\"settings\":{{\"report_http_url\":\"https://example.com/{}\"}}}}",
            "a".repeat(250)
        ),
    ] {
        let invalid =
            harness
                .app
                .handle(&admin_json_request("/api/v1/admin/settings", &cookie, body));
        assert_error(&invalid, 400, "bad_request");
    }

    let cleared = harness.app.handle(&admin_json_request(
        "/api/v1/admin/settings",
        &cookie,
        "{\"settings\":{\"report_http_url\":\"\"}}",
    ));
    assert_eq!(cleared.status, 200);

    let channels_update = harness.app.handle(&admin_json_request(
            "/api/v1/admin/settings",
            &cookie,
            "{\"settings\":{\"report_channels\":[\"https://primary.example.com:9528\",\"https://backup.example.com:9528\",\"tcp://example.com:9531\"]}}",
        ));
    assert_eq!(channels_update.status, 200);
    let fetched_channels =
        harness
            .app
            .handle(&get_with_cookie("/api/v1/admin/settings", None, &cookie));
    let stored_channels = body_json(&fetched_channels)
        .pointer("/settings/report_channels")
        .cloned()
        .expect("report_channels array");
    assert_eq!(
        stored_channels,
        serde_json::json!([
            "https://primary.example.com:9528",
            "https://backup.example.com:9528",
            "tcp://example.com:9531"
        ])
    );
    let public_after = harness.app.handle(&request(
        "GET",
        "/api/v1/public/config",
        None,
        &[],
        b"",
        false,
    ));
    assert!(
        body_json(&public_after)
            .pointer("/config/report_channels")
            .is_none()
    );
    let too_many_channels = serde_json::json!({
        "settings": {
            "report_channels": (0..=crate::web::MAX_REPORT_CHANNELS)
                .map(|idx| format!("https://node-{idx}.example.com:9528"))
                .collect::<Vec<_>>()
        }
    })
    .to_string();
    for body in [
        "{\"settings\":{\"report_channels\":[\"ftp://example.com\"]}}",
        "{\"settings\":{\"report_channels\":[\"https://user:pass@example.com:9528\"]}}",
        "{\"settings\":{\"report_channels\":[\"\"]}}",
        too_many_channels.as_str(),
    ] {
        let invalid =
            harness
                .app
                .handle(&admin_json_request("/api/v1/admin/settings", &cookie, body));
        assert_error(&invalid, 400, "bad_request");
    }
    let cleared_channels = harness.app.handle(&admin_json_request(
        "/api/v1/admin/settings",
        &cookie,
        "{\"settings\":{\"report_channels\":[]}}",
    ));
    assert_eq!(cleared_channels.status, 200);
}

#[test]
fn admin_services_crud_updates_the_revision() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let created = harness.app.handle(&admin_json_request(
        "/api/v1/admin/services",
        &cookie,
        "{\"name\":\"Example\",\"kind\":\"https\",\"target\":\"https://example.com\"}",
    ));
    assert_eq!(created.status, 200);
    let json = body_json(&created);
    assert_eq!(json.get("revision"), Some(&Value::from(1u64)));
    let service = json.get("service").cloned().expect("service object");
    let id = service
        .get("id")
        .and_then(Value::as_str)
        .expect("service id")
        .to_owned();
    assert!(id.starts_with("svc-"));
    assert_eq!(service.get("interval_seconds"), Some(&Value::from(60)));
    assert_eq!(service.get("timeout_ms"), Some(&Value::from(3000)));
    assert_eq!(service.get("enabled"), Some(&Value::Bool(true)));

    let updated = harness.app.handle(&admin_json_request(
            "/api/v1/admin/services",
            &cookie,
            &format!(
                "{{\"id\":\"{id}\",\"name\":\"Example Updated\",\"kind\":\"tcp\",\"target\":\"example.com:443\",\"interval_seconds\":30}}"
            ),
        ));
    assert_eq!(
        body_json(&updated).get("revision"),
        Some(&Value::from(2u64))
    );

    let listed = harness
        .app
        .handle(&get_with_cookie("/api/v1/admin/services", None, &cookie));
    let json = body_json(&listed);
    assert_eq!(json.get("revision"), Some(&Value::from(2u64)));
    assert_eq!(
        json.get("services").and_then(Value::as_array).map(Vec::len),
        Some(1)
    );

    let deleted = harness.app.handle(&admin_json_request(
        &format!("/api/v1/admin/services/{id}/delete"),
        &cookie,
        "{}",
    ));
    let json = body_json(&deleted);
    assert_eq!(json.get("ok"), Some(&Value::Bool(true)));
    assert_eq!(json.get("revision"), Some(&Value::from(3u64)));

    let missing = harness.app.handle(&admin_json_request(
        &format!("/api/v1/admin/services/{id}/delete"),
        &cookie,
        "{}",
    ));
    assert_error(&missing, 404, "not_found");

    let invalid = harness.app.handle(&admin_json_request(
        "/api/v1/admin/services",
        &cookie,
        "{\"name\":\"Example\",\"kind\":\"udp\",\"target\":\"example.com\"}",
    ));
    assert_error(&invalid, 400, "bad_request");
}

#[test]
fn admin_metadata_updates_the_agent_list_and_hides_public_entries() {
    let harness = harness(Some(ADMIN_PASSWORD));
    save_example_report(&harness.store, "example-agent-01");
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let response = harness.app.handle(&admin_json_request(
            "/api/v1/admin/agents/example-agent-01/metadata",
            &cookie,
            "{\"display_name\":\"Example Host\",\"tags\":[\"example\"],\"group_name\":\"example-group\",\"display_index\":4,\"hide_for_guest\":true,\"note\":\"example note\",\"public_note\":\"example public note\"}",
        ));
    assert_eq!(response.status, 200);
    let metadata = body_json(&response)
        .get("metadata")
        .cloned()
        .expect("metadata object");
    assert_eq!(
        metadata.get("display_name").and_then(Value::as_str),
        Some("Example Host")
    );
    assert_eq!(metadata.get("tags"), Some(&serde_json::json!(["example"])));
    assert_eq!(metadata.get("hide_for_guest"), Some(&Value::Bool(true)));

    let listed = body_json(&harness.app.handle(&get_with_cookie(
        "/api/v1/admin/agents",
        None,
        &cookie,
    )));
    let agent = listed
        .get("agents")
        .and_then(Value::as_array)
        .and_then(|agents| agents.first())
        .expect("admin agent entry");
    assert_eq!(
        agent.get("display_name").and_then(Value::as_str),
        Some("Example Host")
    );
    assert_eq!(agent.get("created_at_ms"), Some(&Value::Null));

    let public = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents",
        None,
        &[],
        b"",
        false,
    )));
    assert_eq!(public.get("agents"), Some(&Value::Array(Vec::new())));

    let unknown = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-unknown/metadata",
        &cookie,
        "{}",
    ));
    assert_error(&unknown, 404, "not_found");

    let too_many_tags = serde_json::json!({
        "tags": vec!["example"; crate::web::MAX_AGENT_TAGS + 1],
    })
    .to_string();
    let invalid = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent-01/metadata",
        &cookie,
        &too_many_tags,
    ));
    assert_error(&invalid, 400, "bad_request");
}

#[test]
fn admin_metadata_rejects_duplicate_display_names() {
    let harness = harness(Some(ADMIN_PASSWORD));
    save_example_report(&harness.store, "example-agent-01");
    save_example_report(&harness.store, "example-agent-02");
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);

    let first = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent-01/metadata",
        &cookie,
        "{\"display_name\":\"Example Host\"}",
    ));
    assert_eq!(first.status, 200);

    let same_agent = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent-01/metadata",
        &cookie,
        "{\"display_name\":\" Example Host \"}",
    ));
    assert_eq!(same_agent.status, 200);

    let duplicate = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent-02/metadata",
        &cookie,
        "{\"display_name\":\"Example Host\"}",
    ));
    assert_error(&duplicate, 409, "duplicate_display_name");

    let other = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent-02/metadata",
        &cookie,
        "{\"display_name\":\"Example Host 2\"}",
    ));
    assert_eq!(other.status, 200);
}

#[test]
fn public_api_is_rate_limited_per_ip() {
    let harness = harness(None);
    for index in 0..PUBLIC_RATE_MAX_REQUESTS {
        let response = harness.app.handle(&request(
            "GET",
            "/api/v1/public/agents",
            None,
            &[],
            b"",
            false,
        ));
        assert_eq!(response.status, 200, "{index}");
    }
    let limited = harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents",
        None,
        &[],
        b"",
        false,
    ));
    assert_error(&limited, 429, "too_many_requests");

    let root = harness
        .app
        .handle(&request("GET", "/", None, &[], b"", false));
    assert_eq!(root.status, 200);

    let mut other = request("GET", "/api/v1/public/agents", None, &[], b"", false);
    other.peer = "192.0.2.20:40000".parse().expect("example peer");
    assert_eq!(harness.app.handle(&other).status, 200);

    harness
        .now
        .store(START_MS + PUBLIC_RATE_WINDOW_MS, Ordering::SeqCst);
    assert_eq!(
        harness
            .app
            .handle(&request(
                "GET",
                "/api/v1/public/agents",
                None,
                &[],
                b"",
                false
            ))
            .status,
        200
    );
}

#[test]
fn settings_reject_unsafe_urls() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    for body in [
        "{\"settings\":{\"links\":[{\"name\":\"Example\",\"url\":\"javascript:alert(1)\"}]}}",
        "{\"settings\":{\"links\":[{\"name\":\"Example\",\"url\":\"data:text/html,example\"}]}}",
        "{\"settings\":{\"links\":[{\"name\":\"Example\",\"url\":\"/relative\"}]}}",
        "{\"settings\":{\"logo_url\":\"javascript:alert(1)\"}}",
        "{\"settings\":{\"logo_url\":\"data:image/png;base64,example\"}}",
        "{\"settings\":{\"logo_url\":\"//example.com/logo.png\"}}",
    ] {
        let response =
            harness
                .app
                .handle(&admin_json_request("/api/v1/admin/settings", &cookie, body));
        assert_error(&response, 400, "bad_request");
    }

    let accepted = harness.app.handle(&admin_json_request(
            "/api/v1/admin/settings",
            &cookie,
            "{\"settings\":{\"links\":[{\"name\":\"Example\",\"url\":\"https://example.com\"}],\"logo_url\":\"/assets/example.svg\"}}",
        ));
    assert_eq!(accepted.status, 200);
    let settings = body_json(&accepted)
        .get("settings")
        .cloned()
        .expect("settings object");
    assert_eq!(
        settings.get("logo_url").and_then(Value::as_str),
        Some("/assets/example.svg")
    );
    assert_eq!(
        settings
            .get("links")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(1)
    );
}

#[test]
fn admin_metadata_clears_nullable_fields() {
    let harness = harness(Some(ADMIN_PASSWORD));
    save_example_report(&harness.store, "example-agent-01");
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let first = harness.app.handle(&admin_json_request(
            "/api/v1/admin/agents/example-agent-01/metadata",
            &cookie,
            "{\"display_name\":\"Example Host\",\"tags\":[\"example\"],\"group_name\":\"example-group\",\"display_index\":4,\"hide_for_guest\":true,\"note\":\"example note\"}",
        ));
    assert_eq!(first.status, 200);

    let cleared = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent-01/metadata",
        &cookie,
        "{\"display_name\":null,\"group_name\":\"\",\"note\":null,\"public_note\":null}",
    ));
    assert_eq!(cleared.status, 200);
    let metadata = body_json(&cleared)
        .get("metadata")
        .cloned()
        .expect("metadata object");
    assert_eq!(metadata.get("display_name"), Some(&Value::Null));
    assert_eq!(metadata.get("group_name"), Some(&Value::Null));
    assert_eq!(metadata.get("note"), Some(&Value::Null));
    assert_eq!(metadata.get("public_note"), Some(&Value::Null));
    assert_eq!(metadata.get("tags"), Some(&serde_json::json!(["example"])));
    assert_eq!(
        metadata.get("display_index").and_then(Value::as_i64),
        Some(4)
    );
    assert_eq!(metadata.get("hide_for_guest"), Some(&Value::Bool(true)));

    let preserved = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent-01/metadata",
        &cookie,
        "{}",
    ));
    let metadata = body_json(&preserved)
        .get("metadata")
        .cloned()
        .expect("metadata object");
    assert_eq!(metadata.get("tags"), Some(&serde_json::json!(["example"])));
    assert_eq!(
        metadata.get("display_index").and_then(Value::as_i64),
        Some(4)
    );
}

#[test]
fn service_targets_reject_userinfo_but_allow_private_hosts() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    for body in [
        "{\"name\":\"Example\",\"kind\":\"https\",\"target\":\"https://user:pass@example.com\"}",
        "{\"name\":\"Example\",\"kind\":\"https\",\"target\":\"https://exa mple.com\"}",
        "{\"name\":\"Example\",\"kind\":\"tcp\",\"target\":\"example.com:0\"}",
    ] {
        let invalid =
            harness
                .app
                .handle(&admin_json_request("/api/v1/admin/services", &cookie, body));
        assert_error(&invalid, 400, "bad_request");
    }
    let private = harness.app.handle(&admin_json_request(
            "/api/v1/admin/services",
            &cookie,
            "{\"name\":\"Example Private\",\"kind\":\"https\",\"target\":\"https://127.0.0.1:8443/health\"}",
        ));
    assert_eq!(private.status, 200);
}

#[test]
fn public_services_cache_respects_ttl() {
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
            &[lanx_db::ServiceResultRow {
                service_id: "svc-example".to_owned(),
                agent_id: "example-agent-01".to_owned(),
                ok: true,
                latency_ms: Some(10),
                checked_ms: START_MS - 1_000,
            }],
        )
        .expect("store the first result");

    let first = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/services",
        None,
        &[],
        b"",
        false,
    )));
    let today = first["services"][0]["daily"]
        .as_array()
        .and_then(|days| days.last())
        .cloned()
        .expect("today entry");
    assert_eq!(today.get("up").and_then(Value::as_u64), Some(1));

    harness
        .store
        .save_service_results(
            "example-agent-01",
            &[lanx_db::ServiceResultRow {
                service_id: "svc-example".to_owned(),
                agent_id: "example-agent-01".to_owned(),
                ok: false,
                latency_ms: None,
                checked_ms: START_MS - 500,
            }],
        )
        .expect("store the second result");
    let cached = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/services",
        None,
        &[],
        b"",
        false,
    )));
    let today = cached["services"][0]["daily"]
        .as_array()
        .and_then(|days| days.last())
        .cloned()
        .expect("today entry");
    assert_eq!(today.get("up").and_then(Value::as_u64), Some(1));
    assert_eq!(today.get("down").and_then(Value::as_u64), Some(0));

    harness
        .now
        .store(START_MS + PUBLIC_SERVICES_CACHE_TTL_MS, Ordering::SeqCst);
    let refreshed = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/services",
        None,
        &[],
        b"",
        false,
    )));
    let today = refreshed["services"][0]["daily"]
        .as_array()
        .and_then(|days| days.last())
        .cloned()
        .expect("today entry");
    assert_eq!(today.get("up").and_then(Value::as_u64), Some(1));
    assert_eq!(today.get("down").and_then(Value::as_u64), Some(1));
}

#[test]
fn admin_service_changes_invalidate_the_public_cache() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let initial = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/services",
        None,
        &[],
        b"",
        false,
    )));
    assert_eq!(
        initial
            .get("services")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(0)
    );

    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let created = harness.app.handle(&admin_json_request(
        "/api/v1/admin/services",
        &cookie,
        "{\"name\":\"Example\",\"kind\":\"https\",\"target\":\"https://example.com\"}",
    ));
    assert_eq!(created.status, 200);

    let refreshed = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/services",
        None,
        &[],
        b"",
        false,
    )));
    assert_eq!(
        refreshed
            .get("services")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(1)
    );
}

#[test]
fn admin_profile_updates_credentials_and_login() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let profile = harness
        .app
        .handle(&get_with_cookie("/api/v1/admin/profile", None, &cookie));
    assert_eq!(profile.status, 200);
    assert_eq!(
        body_json(&profile).get("profile"),
        Some(&serde_json::json!({ "username": ADMIN_USERNAME }))
    );

    let wrong = harness.app.handle(&admin_json_request(
            "/api/v1/admin/profile",
            &cookie,
            "{\"original_password\":\"example-wrong-password\",\"new_password\":\"example-new-password\"}",
        ));
    assert_error(&wrong, 401, "unauthorized");

    for body in [
        "{\"original_password\":\"example-password\"}",
        "{\"original_password\":\"example-password\",\"new_password\":\"short\"}",
        "{\"original_password\":\"example-password\",\"new_username\":\"bad user\"}",
        "{\"original_password\":\"example-password\",\"new_username\":\"\"}",
    ] {
        let invalid =
            harness
                .app
                .handle(&admin_json_request("/api/v1/admin/profile", &cookie, body));
        assert_error(&invalid, 400, "bad_request");
    }

    let updated = harness.app.handle(&admin_json_request(
            "/api/v1/admin/profile",
            &cookie,
            "{\"original_password\":\"example-password\",\"new_username\":\"example-admin\",\"new_password\":\"example-new-password\"}",
        ));
    assert_eq!(updated.status, 200);
    assert_eq!(
        body_json(&updated).get("profile"),
        Some(&serde_json::json!({ "username": "example-admin" }))
    );

    let old_login = login(&harness.app, ADMIN_PASSWORD, false);
    assert_error(&old_login, 401, "unauthorized");
    let new_login = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/login",
        None,
        &[("content-type", "application/json")],
        b"{\"username\":\"example-admin\",\"password\":\"example-new-password\"}",
        false,
    ));
    assert_eq!(new_login.status, 200);
    let session = harness
        .app
        .handle(&get_with_cookie("/api/v1/agents", None, &cookie));
    assert_eq!(session.status, 200);

    let settings = body_json(&harness.app.handle(&get_with_cookie(
        "/api/v1/admin/settings",
        None,
        &cookie,
    )));
    assert_eq!(
        settings.get("settings"),
        Some(&serde_json::json!({
            "disable_cartoon": true,
            "show_online_periods": false,
            "show_version": true,
            "show_version_guest": true,
            "show_version_auth": true,
            "offline_missed_reports": crate::scheduler::DEFAULT_OFFLINE_MISSED_REPORTS,
            "offline_after_seconds": OFFLINE_AFTER_SECONDS,
            "web_listen": "",
            "http_listen": "",
            "ws_listen": "",
            "tcp_listen": "",
            "web_tls_cert": "",
            "web_tls_key": "",
            "http_tls_cert": "",
            "http_tls_key": "",
            "ws_tls_cert": "",
            "ws_tls_key": "",
            "tls_reload_interval_seconds": crate::web::DEFAULT_TLS_RELOAD_INTERVAL_SECONDS
        }))
    );
    assert_eq!(
        harness
            .store
            .setting(crate::web::ADMIN_USERNAME_SETTING_KEY)
            .expect("stored username"),
        Some("example-admin".to_owned())
    );
    assert!(
        harness
            .store
            .setting(crate::web::ADMIN_PASSWORD_HASH_SETTING_KEY)
            .expect("stored password hash")
            .is_some()
    );
}

#[test]
fn database_profile_overrides_configured_credentials() {
    let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
    store.migrate().expect("migrate the in-memory store");
    let hash =
        crate::session::hash_admin_password("example-db-password").expect("example Argon2 hash");
    let mut settings = std::collections::BTreeMap::new();
    settings.insert(
        crate::web::ADMIN_USERNAME_SETTING_KEY.to_owned(),
        "example-db-admin".to_owned(),
    );
    settings.insert(crate::web::ADMIN_PASSWORD_HASH_SETTING_KEY.to_owned(), hash);
    store
        .set_settings(&settings, 1_000)
        .expect("store settings");
    let harness = harness_with_store(store, Some(ADMIN_PASSWORD));
    assert_error(
        &login(&harness.app, ADMIN_PASSWORD, false),
        401,
        "unauthorized",
    );
    let response = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/login",
        None,
        &[("content-type", "application/json")],
        b"{\"username\":\"example-db-admin\",\"password\":\"example-db-password\"}",
        false,
    ));
    assert_eq!(response.status, 200);
}

#[test]
fn migration_runs_only_when_no_admin_keys_exist() {
    let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
    store.migrate().expect("migrate the in-memory store");
    let hash =
        crate::session::hash_admin_password("example-config-password").expect("example hash");
    let migrated = crate::web::migrate_admin_credentials_if_empty(
        store.as_ref(),
        Some("example-admin"),
        Some(&hash),
        1_000,
    );
    assert!(migrated);
    assert_eq!(
        store
            .setting(crate::web::ADMIN_USERNAME_SETTING_KEY)
            .expect("username"),
        Some("example-admin".to_owned())
    );
    assert_eq!(
        store
            .setting(crate::web::ADMIN_PASSWORD_HASH_SETTING_KEY)
            .expect("hash"),
        Some(hash)
    );
}

#[test]
fn migration_skips_when_only_admin_username_exists() {
    let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
    store.migrate().expect("migrate the in-memory store");
    let mut settings = std::collections::BTreeMap::new();
    settings.insert(
        crate::web::ADMIN_USERNAME_SETTING_KEY.to_owned(),
        "example-existing-admin".to_owned(),
    );
    store
        .set_settings(&settings, 1_000)
        .expect("store partial settings");
    let harness = harness_with_store(Arc::clone(&store), Some(ADMIN_PASSWORD));
    assert!(!harness.app.migrated_admin_credentials());
    assert_eq!(
        store
            .setting(crate::web::ADMIN_USERNAME_SETTING_KEY)
            .expect("username"),
        Some("example-existing-admin".to_owned())
    );
    assert_eq!(
        store
            .setting(crate::web::ADMIN_PASSWORD_HASH_SETTING_KEY)
            .expect("hash"),
        None
    );
}

#[test]
fn migration_skips_when_only_admin_password_hash_exists() {
    let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
    store.migrate().expect("migrate the in-memory store");
    let existing_hash =
        crate::session::hash_admin_password("example-existing-password").expect("example hash");
    let mut settings = std::collections::BTreeMap::new();
    settings.insert(
        crate::web::ADMIN_PASSWORD_HASH_SETTING_KEY.to_owned(),
        existing_hash.clone(),
    );
    store
        .set_settings(&settings, 1_000)
        .expect("store partial settings");
    let harness = harness_with_store(Arc::clone(&store), Some(ADMIN_PASSWORD));
    assert!(!harness.app.migrated_admin_credentials());
    assert_eq!(
        store
            .setting(crate::web::ADMIN_USERNAME_SETTING_KEY)
            .expect("username"),
        None
    );
    assert_eq!(
        store
            .setting(crate::web::ADMIN_PASSWORD_HASH_SETTING_KEY)
            .expect("hash"),
        Some(existing_hash)
    );
}

#[test]
fn migration_skips_when_reading_admin_settings_fails() {
    use std::sync::atomic::{AtomicBool, Ordering};

    struct FailingSettingStore {
        set_called: AtomicBool,
    }

    impl lanx_db::Store for FailingSettingStore {
        fn migrate(&self) -> lanx_db::Result<()> {
            Ok(())
        }
        fn save_report(
            &self,
            _report: &lanx_proto::AgentReport,
            _received_ms: u64,
        ) -> lanx_db::Result<()> {
            Ok(())
        }
        fn list_agents(&self) -> lanx_db::Result<Vec<lanx_db::AgentSummary>> {
            Ok(Vec::new())
        }
        fn latest_report(
            &self,
            _agent_id: &str,
        ) -> lanx_db::Result<Option<lanx_proto::AgentReport>> {
            Ok(None)
        }
        fn report_history(
            &self,
            _agent_id: &str,
            _limit: usize,
        ) -> lanx_db::Result<Vec<lanx_proto::AgentReport>> {
            Ok(Vec::new())
        }
        fn prune_agent_reports(&self, _agent_id: &str, _keep: usize) -> lanx_db::Result<u64> {
            Ok(0)
        }
        fn prune_agent_reports_to_bytes(
            &self,
            _agent_id: &str,
            _max_bytes: usize,
        ) -> lanx_db::Result<u64> {
            Ok(0)
        }
        fn record_server_shutdown(&self, _ts_ms: u64) -> lanx_db::Result<()> {
            Ok(())
        }
        fn record_server_startup(&self, _ts_ms: u64) -> lanx_db::Result<()> {
            Ok(())
        }
        fn list_server_downtime_periods(
            &self,
            _from_ms: u64,
            _to_ms: u64,
        ) -> lanx_db::Result<Vec<(u64, u64)>> {
            Ok(Vec::new())
        }
        fn setting(&self, _key: &str) -> lanx_db::Result<Option<String>> {
            Err(lanx_db::DbError::LockPoisoned)
        }
        fn set_settings(
            &self,
            _values: &std::collections::BTreeMap<String, String>,
            _updated_ms: u64,
        ) -> lanx_db::Result<()> {
            self.set_called.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    let store = FailingSettingStore {
        set_called: AtomicBool::new(false),
    };
    let migrated = crate::web::migrate_admin_credentials_if_empty(
        &store,
        Some("example-admin"),
        Some("example-hash"),
        1_000,
    );
    assert!(!migrated);
    assert!(!store.set_called.load(Ordering::SeqCst));
}

#[test]
fn migrate_offline_after_seconds_maps_and_removes_legacy_key() {
    let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
    store.migrate().expect("migrate");
    let mut legacy = std::collections::BTreeMap::new();
    legacy.insert("offline_after_seconds".to_owned(), "180".to_owned());
    store.set_settings(&legacy, 1_000).expect("set legacy");

    let (missed, persisted) =
        crate::web::migrate_offline_after_seconds(store.as_ref(), Some(60), 2_000);
    assert_eq!(missed, 36);
    assert!(persisted);
    assert_eq!(
        store.setting("offline_missed_reports").expect("read new"),
        Some("36".to_owned())
    );
    assert_eq!(
        store.setting("offline_after_seconds").expect("read old"),
        None
    );

    // Config fallback when DB has neither key
    let empty_store = lanx_db::open("sqlite://:memory:").expect("empty store");
    empty_store.migrate().expect("migrate empty");
    let (missed, persisted) =
        crate::web::migrate_offline_after_seconds(empty_store.as_ref(), Some(120), 2_000);
    assert_eq!(missed, 24);
    assert!(persisted);
    assert_eq!(
        empty_store
            .setting("offline_missed_reports")
            .expect("read migrated"),
        Some("24".to_owned())
    );
}

#[test]
fn admin_install_returns_config_and_database_tokens() {
    let harness = harness_with_config_agents(&["example-config"]);
    let unauthorized = harness.app.handle(&request(
        "GET",
        "/api/v1/admin/agents/example-config/install",
        None,
        &[],
        b"",
        false,
    ));
    assert_error(&unauthorized, 401, "unauthorized");

    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let config = harness.app.handle(&get_with_cookie(
        "/api/v1/admin/agents/example-config/install",
        None,
        &cookie,
    ));
    assert_eq!(config.status, 409);

    let created = body_json(&harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents",
        &cookie,
        "{}",
    )));
    let agent_id = created
        .get("agent_id")
        .and_then(Value::as_str)
        .expect("agent id")
        .to_owned();
    let token = created
        .get("token")
        .and_then(Value::as_str)
        .expect("token")
        .to_owned();
    let install = harness.app.handle(&get_with_cookie(
        &format!("/api/v1/admin/agents/{agent_id}/install"),
        None,
        &cookie,
    ));
    assert_eq!(install.status, 200);
    assert_eq!(
        body_json(&install).get("token").and_then(Value::as_str),
        Some(token.as_str())
    );

    harness
        .store
        .upsert_agent_credential("example-legacy", &[0x11; 32], 1_000)
        .expect("store the legacy credential");
    let legacy = harness.app.handle(&get_with_cookie(
        "/api/v1/admin/agents/example-legacy/install",
        None,
        &cookie,
    ));
    assert_error(&legacy, 409, "token_unavailable");
    let unknown = harness.app.handle(&get_with_cookie(
        "/api/v1/admin/agents/example-unknown/install",
        None,
        &cookie,
    ));
    assert_error(&unknown, 404, "not_found");
}

#[test]
fn admin_groups_manage_members_and_preserve_metadata() {
    let harness = harness_with_config_agents(&["example-config", "example-other"]);
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let tagged = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-config/metadata",
        &cookie,
        "{\"tags\":[\"example\"],\"note\":\"example note\"}",
    ));
    assert_eq!(tagged.status, 200);

    let created = harness.app.handle(&admin_json_request(
        "/api/v1/admin/groups",
        &cookie,
        "{\"name\":\"example-group\",\"agents\":[\"example-config\"]}",
    ));
    assert_eq!(created.status, 200);
    let json = body_json(&created);
    assert_eq!(
        json.get("groups"),
        Some(&serde_json::json!([{
            "name": "example-group",
            "agents": ["example-config"],
            "count": 1
        }]))
    );
    let listed = body_json(&harness.app.handle(&get_with_cookie(
        "/api/v1/admin/agents",
        None,
        &cookie,
    )));
    let agent = listed
        .get("agents")
        .and_then(Value::as_array)
        .and_then(|agents| {
            agents.iter().find(|agent| {
                agent.get("agent_id").and_then(Value::as_str) == Some("example-config")
            })
        })
        .expect("example-config entry");
    assert_eq!(
        agent.get("group_name").and_then(Value::as_str),
        Some("example-group")
    );
    assert_eq!(agent.get("tags"), Some(&serde_json::json!(["example"])));
    assert_eq!(
        agent.get("note").and_then(Value::as_str),
        Some("example note")
    );

    let reassigned = body_json(&harness.app.handle(&admin_json_request(
        "/api/v1/admin/groups",
        &cookie,
        "{\"name\":\"example-group\",\"agents\":[\"example-other\"]}",
    )));
    assert_eq!(
        reassigned.get("groups"),
        Some(&serde_json::json!([{
            "name": "example-group",
            "agents": ["example-other"],
            "count": 1
        }]))
    );
    let cleared = body_json(&harness.app.handle(&get_with_cookie(
        "/api/v1/admin/agents",
        None,
        &cookie,
    )));
    let first = cleared
        .get("agents")
        .and_then(Value::as_array)
        .and_then(|agents| {
            agents.iter().find(|agent| {
                agent.get("agent_id").and_then(Value::as_str) == Some("example-config")
            })
        })
        .expect("example-config entry");
    assert_eq!(first.get("group_name"), Some(&Value::Null));
    assert_eq!(first.get("tags"), Some(&serde_json::json!(["example"])));

    let deleted = harness.app.handle(&admin_json_request(
        "/api/v1/admin/groups/delete",
        &cookie,
        "{\"name\":\"example-group\"}",
    ));
    assert_eq!(deleted.status, 200);
    assert_eq!(
        body_json(&deleted).get("groups"),
        Some(&Value::Array(Vec::new()))
    );

    for body in [
        "{\"name\":\"\",\"agents\":[]}",
        "{\"name\":\"example-group\",\"agents\":[\"example-unknown\"]}",
    ] {
        let invalid =
            harness
                .app
                .handle(&admin_json_request("/api/v1/admin/groups", &cookie, body));
        assert_error(&invalid, 400, "bad_request");
    }
}

#[test]
fn metadata_region_override_wins_in_all_views() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let mut report = sample_report("example-agent-01", START_MS);
    report.region = Some("US".to_owned());
    harness
        .store
        .save_report(&report, START_MS)
        .expect("save the example report");
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let updated = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent-01/metadata",
        &cookie,
        "{\"region\":\"CN\"}",
    ));
    assert_eq!(updated.status, 200);
    assert_eq!(
        body_json(&updated)
            .get("metadata")
            .and_then(|metadata| metadata.get("region"))
            .and_then(Value::as_str),
        Some("CN")
    );

    let public = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents",
        None,
        &[],
        b"",
        false,
    )));
    assert_eq!(
        public["agents"][0].get("region").and_then(Value::as_str),
        Some("CN")
    );
    let admin = body_json(&harness.app.handle(&get_with_cookie(
        "/api/v1/admin/agents",
        None,
        &cookie,
    )));
    assert_eq!(
        admin["agents"][0].get("region").and_then(Value::as_str),
        Some("CN")
    );
    let private = body_json(
        &harness
            .app
            .handle(&get_with_cookie("/api/v1/agents", None, &cookie)),
    );
    assert_eq!(
        private["agents"][0].get("region").and_then(Value::as_str),
        Some("CN")
    );
    let report_region = harness
        .store
        .latest_report("example-agent-01")
        .expect("latest report")
        .and_then(|report| report.region);
    assert_eq!(report_region.as_deref(), Some("US"));

    let cleared = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent-01/metadata",
        &cookie,
        "{\"region\":\"\"}",
    ));
    assert_eq!(cleared.status, 200);
    let public = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents",
        None,
        &[],
        b"",
        false,
    )));
    assert_eq!(
        public["agents"][0].get("region").and_then(Value::as_str),
        Some("US")
    );

    for body in [
        "{\"region\":\"cn\"}",
        "{\"region\":\"C\"}",
        "{\"region\":\"C1C1C1C1C\"}",
    ] {
        let invalid = harness.app.handle(&admin_json_request(
            "/api/v1/admin/agents/example-agent-01/metadata",
            &cookie,
            body,
        ));
        assert_error(&invalid, 400, "bad_request");
    }
}

#[test]
fn service_coverage_validates_and_filters_public_results() {
    let harness = harness_with_config_agents(&["example-agent-01", "example-other"]);
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let grouped = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent-01/metadata",
        &cookie,
        "{\"group_name\":\"example-group\"}",
    ));
    assert_eq!(grouped.status, 200);

    let created = harness.app.handle(&admin_json_request(
            "/api/v1/admin/services",
            &cookie,
            "{\"name\":\"Example Group Service\",\"kind\":\"https\",\"target\":\"https://example.com\",\"groups\":[\"example-group\"]}",
        ));
    assert_eq!(created.status, 200);
    let json = body_json(&created);
    let service = json.get("service").cloned().expect("service object");
    assert_eq!(
        service.get("groups"),
        Some(&serde_json::json!(["example-group"]))
    );
    assert_eq!(service.get("agents"), Some(&serde_json::json!([])));
    let service_id = service
        .get("id")
        .and_then(Value::as_str)
        .expect("service id")
        .to_owned();

    harness
        .store
        .save_service_results(
            "example-other",
            &[lanx_db::ServiceResultRow {
                service_id: service_id.clone(),
                agent_id: "example-other".to_owned(),
                ok: false,
                latency_ms: None,
                checked_ms: START_MS - 1_000,
            }],
        )
        .expect("store an uncovered result");
    let public = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/services",
        None,
        &[],
        b"",
        false,
    )));
    let entry = &public["services"][0];
    assert_eq!(entry.get("target"), None);
    assert_eq!(
        entry.get("latest").and_then(Value::as_array).map(Vec::len),
        Some(0)
    );

    for body in [
        "{\"name\":\"Example\",\"kind\":\"https\",\"target\":\"https://example.com\",\"groups\":[\"example-missing\"]}",
        "{\"name\":\"Example\",\"kind\":\"https\",\"target\":\"https://example.com\",\"agents\":[\"example-missing\"]}",
    ] {
        let invalid =
            harness
                .app
                .handle(&admin_json_request("/api/v1/admin/services", &cookie, body));
        assert_error(&invalid, 400, "bad_request");
    }
}

#[test]
fn public_config_defaults_disable_cartoon_to_true() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let response = harness.app.handle(&request(
        "GET",
        "/api/v1/public/config",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(response.status, 200);
    assert_eq!(
        body_json(&response)
            .get("config")
            .and_then(|c| c.get("disable_cartoon"))
            .and_then(Value::as_bool),
        Some(true)
    );
}

#[test]
fn version_display_setting_withholds_version_data_server_side() {
    let harness = harness_with_homepage(Some(ADMIN_PASSWORD), true);
    let report = sample_report("example-agent-01", START_MS);
    harness
        .store
        .save_report(&report, START_MS)
        .expect("save report");
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);

    let enabled_response = harness.app.handle(&request(
        "GET",
        "/api/v1/public/config",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(
        body_json(&enabled_response)
            .pointer("/config/server_version")
            .and_then(Value::as_str),
        Some(lanx_proto::version())
    );
    let enabled_session = harness.app.handle(&request(
        "GET",
        "/api/v1/auth/session",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(
        body_json(&enabled_session)
            .get("server_version")
            .and_then(Value::as_str),
        Some(lanx_proto::version())
    );

    let mut settings = std::collections::BTreeMap::new();
    settings.insert("show_version_guest".to_owned(), "false".to_owned());
    settings.insert("show_version_auth".to_owned(), "true".to_owned());
    harness
        .store
        .set_settings(&settings, START_MS)
        .expect("store the version display setting");

    let public_config = harness.app.handle(&request(
        "GET",
        "/api/v1/public/config",
        None,
        &[],
        b"",
        false,
    ));
    assert!(
        body_json(&public_config)
            .pointer("/config/server_version")
            .is_none()
    );
    let disabled_session = harness.app.handle(&request(
        "GET",
        "/api/v1/auth/session",
        None,
        &[],
        b"",
        false,
    ));
    assert!(body_json(&disabled_session).get("server_version").is_none());

    let auth_session = harness
        .app
        .handle(&get_with_cookie("/api/v1/auth/session", None, &cookie));
    assert_eq!(
        body_json(&auth_session)
            .get("server_version")
            .and_then(Value::as_str),
        Some(lanx_proto::version())
    );

    let public_agents = harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents",
        None,
        &[],
        b"",
        false,
    ));
    let public_agent = body_json(&public_agents)
        .get("agents")
        .and_then(Value::as_array)
        .and_then(|items| items.first())
        .cloned()
        .expect("one public agent");
    assert!(
        public_agent.get("agent_version").is_none(),
        "/api/v1/public/agents leaked a version"
    );

    let public_history = harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents/example-agent-01/history",
        None,
        &[],
        b"",
        false,
    ));
    let public_entries = body_json(&public_history)
        .get("history")
        .and_then(Value::as_array)
        .cloned()
        .expect("public history array");
    assert!(!public_entries.is_empty());
    for entry in public_entries {
        assert!(entry.get("agent_version").is_none());
    }

    for path in ["/api/v1/agents", "/api/v1/admin/agents"] {
        let response = harness.app.handle(&get_with_cookie(path, None, &cookie));
        let body = body_json(&response);
        let agent = body
            .get("agents")
            .and_then(Value::as_array)
            .and_then(|items| items.first())
            .expect("one agent");
        assert_eq!(
            agent.get("agent_version").and_then(Value::as_str),
            Some("0.1.0"),
            "{path} should expose agent_version to authenticated users"
        );
    }

    let detail = harness.app.handle(&get_with_cookie(
        "/api/v1/admin/agents/example-agent-01/detail",
        None,
        &cookie,
    ));
    assert_eq!(
        body_json(&detail)
            .pointer("/agent/agent_version")
            .and_then(Value::as_str),
        Some("0.1.0")
    );

    let history = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/history",
        None,
        &cookie,
    ));
    let entries = body_json(&history)
        .get("history")
        .and_then(Value::as_array)
        .cloned()
        .expect("history array");
    assert!(!entries.is_empty());
    for entry in entries {
        assert_eq!(
            entry.get("agent_version").and_then(Value::as_str),
            Some("0.1.0")
        );
    }
}

#[test]
fn admin_agent_detail_returns_sensitive_info_and_public_endpoints_exclude_it() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let mut report = sample_report("example-agent-01", START_MS);
    report.egress_ipv4 = Some("192.0.2.42".to_owned());
    report.egress_ipv6 = Some("2001:db8::42".to_owned());
    report.metrics.networks = vec![NetworkMetrics {
        interface: "eth0".to_owned(),
        rx_bytes: 100,
        tx_bytes: 200,
        rx_bytes_per_sec: 1.0,
        tx_bytes_per_sec: 2.0,
        mac_address: Some("00:11:22:33:44:55".to_owned()),
        ipv4_addrs: vec!["192.0.2.42".to_owned()],
        ipv6_addrs: vec!["2001:db8::42".to_owned()],
    }];
    harness
        .store
        .save_report(&report, START_MS)
        .expect("save report");
    harness
        .store
        .upsert_agent_credential("example-agent-01", &[0x11; 32], 1_000)
        .expect("store the example credential");

    let unauth = harness.app.handle(&request(
        "GET",
        "/api/v1/admin/agents/example-agent-01/detail",
        None,
        &[],
        b"",
        false,
    ));
    assert_error(&unauth, 401, "unauthorized");

    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let detail_resp = harness.app.handle(&request(
        "GET",
        "/api/v1/admin/agents/example-agent-01/detail",
        None,
        &[("cookie", cookie.as_str())],
        b"",
        false,
    ));
    assert_eq!(detail_resp.status, 200);
    let detail_json = body_json(&detail_resp);
    let agent = detail_json.get("agent").expect("agent");
    assert_eq!(
        agent.get("created_at_ms").and_then(Value::as_u64),
        Some(1_000)
    );
    assert_eq!(
        agent.get("egress_ipv4").and_then(Value::as_str),
        Some("192.0.2.42")
    );
    assert_eq!(
        agent.get("egress_ipv6").and_then(Value::as_str),
        Some("2001:db8::42")
    );
    let iface = agent
        .get("interfaces")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .expect("iface");
    assert_eq!(
        iface.get("mac_address").and_then(Value::as_str),
        Some("00:11:22:33:44:55")
    );

    let public_agents = harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(public_agents.status, 200);
    let public_agents_text = String::from_utf8_lossy(&public_agents.body);
    for sensitive in [
        "egress_ipv4",
        "egress_ipv6",
        "mac_address",
        "ipv4_addrs",
        "ipv6_addrs",
        "192.0.2.42",
        "2001:db8::42",
        "00:11:22:33:44:55",
    ] {
        assert!(
            !public_agents_text.contains(sensitive),
            "public agents leaked {sensitive}"
        );
    }
}
