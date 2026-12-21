// DDNS、通知与 MFA/TOTP/Passkey 测试
// Tests for DDNS, notifications, and MFA/TOTP/Passkey
use super::*;

#[test]
fn admin_ddns_profiles_redact_credentials_and_keep_secrets_on_update() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);

    let providers = harness.app.handle(&get_with_cookie(
        "/api/v1/admin/ddns/providers",
        None,
        &cookie,
    ));
    assert_eq!(providers.status, 200);
    assert_eq!(
        body_json(&providers).get("providers"),
        Some(&Value::from(vec![
            "webhook",
            "cloudflare",
            "tencentcloud",
            "he"
        ]))
    );

    let created = harness.app.handle(&admin_json_request(
            "/api/v1/admin/ddns",
            &cookie,
            r#"{"name":"Example DDNS","provider":"cloudflare","enable_ipv4":true,"enable_ipv6":true,"max_retries":3,"domains":["HOME.example.com.","home.example.com"],"access_secret":"example-cloudflare-token"}"#,
        ));
    assert_eq!(created.status, 200);
    let created_text = String::from_utf8_lossy(&created.body);
    assert!(!created_text.contains("example-cloudflare-token"));
    let created_json = body_json(&created);
    let id = created_json["profile"]["id"]
        .as_str()
        .expect("created profile id")
        .to_owned();
    assert!(id.starts_with("ddns-"));
    assert_eq!(
        created_json["profile"]["domains"],
        Value::from(vec!["home.example.com"])
    );
    assert_eq!(
        created_json["profile"]["access_secret"],
        Value::String(String::new())
    );
    assert_eq!(created_json["profile"]["provider"], "cloudflare");
    let stored = harness.store.list_ddns_profiles().expect("list profiles");
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].access_secret, "example-cloudflare-token");
    assert_eq!(stored[0].created_ms, START_MS);

    let list = harness
        .app
        .handle(&get_with_cookie("/api/v1/admin/ddns", None, &cookie));
    assert_eq!(list.status, 200);
    let list_text = String::from_utf8_lossy(&list.body);
    assert!(!list_text.contains("example-cloudflare-token"));
    let list_json = body_json(&list);
    assert_eq!(list_json["profiles"][0]["id"], Value::String(id.clone()));

    let update_body = format!(
        r#"{{"id":"{id}","name":"Example Renamed","provider":"cloudflare","access_secret":""}}"#
    );
    let updated = harness.app.handle(&admin_json_request(
        "/api/v1/admin/ddns",
        &cookie,
        &update_body,
    ));
    assert_eq!(updated.status, 200);
    let stored = harness.store.list_ddns_profiles().expect("list profiles");
    assert_eq!(stored[0].name, "Example Renamed");
    assert_eq!(stored[0].access_secret, "example-cloudflare-token");
    assert_eq!(stored[0].created_ms, START_MS);
    assert!(stored[0].updated_ms > START_MS);
    assert!(stored[0].updated_ms > stored[0].created_ms);

    let bad_switch =
        format!(r#"{{"id":"{id}","name":"Example Renamed","provider":"tencentcloud"}}"#);
    let switched = harness.app.handle(&admin_json_request(
        "/api/v1/admin/ddns",
        &cookie,
        &bad_switch,
    ));
    assert_error(&switched, 400, "bad_request");
    assert_eq!(
        harness.store.list_ddns_profiles().expect("list profiles")[0].provider,
        "cloudflare"
    );

    for body in [
        r#"{"name":"Example","provider":"bogus"}"#,
        r#"{"name":"Example","provider":"cloudflare","access_secret":"example-token","max_retries":0}"#,
        r#"{"name":"Example","provider":"cloudflare","access_secret":"example-token","max_retries":11}"#,
        r#"{"name":"Example","provider":"cloudflare","access_secret":"example-token","domains":["bad domain"]}"#,
        r#"{"name":"Example","provider":"webhook"}"#,
        r#"{"name":"Example","provider":"webhook","webhook_url":"ftp://example.com/update"}"#,
        r#"{"name":"","provider":"cloudflare","access_secret":"example-token"}"#,
    ] {
        let response = harness
            .app
            .handle(&admin_json_request("/api/v1/admin/ddns", &cookie, body));
        assert_error(&response, 400, "bad_request");
    }
    assert_eq!(
        harness
            .store
            .list_ddns_profiles()
            .expect("list profiles")
            .len(),
        1
    );

    let webhook_body = r##"{"name":"Example Webhook","provider":"webhook","enable_ipv4":true,"webhook_url":"https://ddns.example.com/update?token=#access_secret#","webhook_method":2,"webhook_request_type":1,"webhook_headers":"{\"Authorization\":\"Bearer #access_secret#\"}","webhook_request_body":"{\"ip\":\"#ip#\"}","access_secret":"example-webhook-secret"}"##;
    let webhook_created = harness.app.handle(&admin_json_request(
        "/api/v1/admin/ddns",
        &cookie,
        webhook_body,
    ));
    assert_eq!(webhook_created.status, 200);
    let webhook_text = String::from_utf8_lossy(&webhook_created.body);
    for secret in [
        "example-webhook-secret",
        "ddns.example.com",
        "Bearer #access_secret#",
        "\"ip\":\"#ip#\"",
    ] {
        assert!(!webhook_text.contains(secret), "leaked {secret}");
    }
    let webhook_json = body_json(&webhook_created);
    let webhook_id = webhook_json["profile"]["id"]
        .as_str()
        .expect("webhook profile id")
        .to_owned();
    let stored = harness.store.list_ddns_profiles().expect("list profiles");
    let stored_webhook = stored
        .iter()
        .find(|profile| profile.id == webhook_id)
        .expect("stored webhook profile");
    assert_eq!(
        stored_webhook.webhook_url,
        "https://ddns.example.com/update?token=#access_secret#"
    );
    assert_eq!(stored_webhook.webhook_request_body, r##"{"ip":"#ip#"}"##);
    assert_eq!(
        stored_webhook.webhook_headers,
        r##"{"Authorization":"Bearer #access_secret#"}"##
    );
    assert_eq!(stored_webhook.access_secret, "example-webhook-secret");

    let webhook_update = format!(
        r#"{{"id":"{webhook_id}","name":"Example Webhook Renamed","provider":"webhook","access_secret":"","webhook_url":"","webhook_request_body":"","webhook_headers":""}}"#
    );
    let webhook_updated = harness.app.handle(&admin_json_request(
        "/api/v1/admin/ddns",
        &cookie,
        &webhook_update,
    ));
    assert_eq!(webhook_updated.status, 200);
    let stored = harness.store.list_ddns_profiles().expect("list profiles");
    let stored_webhook = stored
        .iter()
        .find(|profile| profile.id == webhook_id)
        .expect("stored webhook profile");
    assert_eq!(stored_webhook.name, "Example Webhook Renamed");
    assert_eq!(
        stored_webhook.webhook_url,
        "https://ddns.example.com/update?token=#access_secret#"
    );
    assert_eq!(stored_webhook.access_secret, "example-webhook-secret");

    let batch = format!(r#"{{"ids":["{id}","{webhook_id}","ddns-missing"]}}"#);
    let deleted = harness.app.handle(&admin_json_request(
        "/api/v1/admin/ddns/batch-delete",
        &cookie,
        &batch,
    ));
    assert_eq!(deleted.status, 200);
    assert_eq!(body_json(&deleted)["deleted"], 2);
    assert!(
        harness
            .store
            .list_ddns_profiles()
            .expect("list profiles")
            .is_empty()
    );
}

#[test]
fn admin_agent_metadata_binds_ddns_profiles_and_deletion_cleans_bindings() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    save_example_report(&harness.store, "example-agent");

    let mut ids = Vec::new();
    for name in ["Example First", "Example Second"] {
        let body = format!(
            r#"{{"name":"{name}","provider":"cloudflare","access_secret":"example-token","domains":["home.example.com"]}}"#
        );
        let response =
            harness
                .app
                .handle(&admin_json_request("/api/v1/admin/ddns", &cookie, &body));
        assert_eq!(response.status, 200);
        ids.push(
            body_json(&response)["profile"]["id"]
                .as_str()
                .expect("profile id")
                .to_owned(),
        );
    }
    let first = ids[0].clone();
    let second = ids[1].clone();
    let metadata_body =
        format!(r#"{{"enable_ddns":true,"ddns_profiles":["{second}","{first}","{second}"]}}"#);
    let metadata = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent/metadata",
        &cookie,
        &metadata_body,
    ));
    assert_eq!(metadata.status, 200);
    let metadata_json = body_json(&metadata);
    assert_eq!(metadata_json["metadata"]["enable_ddns"], true);
    assert_eq!(
        metadata_json["metadata"]["ddns_profiles"],
        Value::from(vec![second.as_str(), first.as_str()])
    );

    let agents = harness
        .app
        .handle(&get_with_cookie("/api/v1/admin/agents", None, &cookie));
    assert_eq!(agents.status, 200);
    let agents_json = body_json(&agents);
    let agent = agents_json["agents"]
        .as_array()
        .expect("agents array")
        .iter()
        .find(|agent| agent["agent_id"] == "example-agent")
        .expect("example agent");
    assert_eq!(agent["enable_ddns"], true);
    assert_eq!(
        agent["ddns_profiles"],
        Value::from(vec![second.as_str(), first.as_str()])
    );

    let unknown_body = r#"{"ddns_profiles":["ddns-example-missing"]}"#;
    let unknown = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent/metadata",
        &cookie,
        unknown_body,
    ));
    assert_error(&unknown, 400, "bad_request");

    let delete_body = "{}";
    let deleted = harness.app.handle(&admin_json_request(
        &format!("/api/v1/admin/ddns/{second}/delete"),
        &cookie,
        delete_body,
    ));
    assert_eq!(deleted.status, 200);
    let metadata = harness
        .store
        .list_agent_metadata()
        .expect("list metadata")
        .into_iter()
        .find(|(agent_id, _)| agent_id == "example-agent")
        .map(|(_, metadata)| metadata)
        .expect("example metadata");
    assert!(metadata.enable_ddns);
    assert_eq!(metadata.ddns_profiles, vec![first]);

    let clear = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent/metadata",
        &cookie,
        r#"{"enable_ddns":false,"ddns_profiles":[]}"#,
    ));
    assert_eq!(clear.status, 200);
    let clear_json = body_json(&clear);
    assert_eq!(clear_json["metadata"]["enable_ddns"], false);
    assert_eq!(
        clear_json["metadata"]["ddns_profiles"],
        Value::from(Vec::<String>::new())
    );
}

#[test]
fn admin_ddns_endpoints_require_session_and_reject_wrong_methods() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);

    for request in [
        request("GET", "/api/v1/admin/ddns", None, &[], b"", false),
        request("POST", "/api/v1/admin/ddns", None, &[], b"{}", false),
        request(
            "POST",
            "/api/v1/admin/ddns/batch-delete",
            None,
            &[],
            b"{\"ids\":[]}",
            false,
        ),
        request(
            "POST",
            "/api/v1/admin/ddns/example/delete",
            None,
            &[],
            b"{}",
            false,
        ),
    ] {
        assert_error(&harness.app.handle(&request), 401, "unauthorized");
    }
    let providers = harness.app.handle(&request(
        "GET",
        "/api/v1/admin/ddns/providers",
        None,
        &[("cookie", cookie.as_str())],
        b"",
        false,
    ));
    assert_eq!(providers.status, 200);
    let wrong_provider_method = harness.app.handle(&request(
        "POST",
        "/api/v1/admin/ddns/providers",
        None,
        &[("cookie", cookie.as_str())],
        b"{}",
        false,
    ));
    assert_error(&wrong_provider_method, 405, "method_not_allowed");
    let wrong_batch_method = harness.app.handle(&request(
        "GET",
        "/api/v1/admin/ddns/batch-delete",
        None,
        &[("cookie", cookie.as_str())],
        b"",
        false,
    ));
    assert_error(&wrong_batch_method, 405, "method_not_allowed");
}

#[test]
fn admin_notification_crud_endpoints_work() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);

    let created_ch = harness.app.handle(&admin_json_request(
            "/api/v1/admin/notifications/channels",
            &cookie,
            "{\"id\":\"ch-1\",\"name\":\"Example Bark\",\"kind\":\"bark\",\"config\":{\"url\":\"https://example.com\",\"device_key\":\"example-key\"}}",
        ));
    assert_eq!(created_ch.status, 200);

    let list_ch = harness.app.handle(&request(
        "GET",
        "/api/v1/admin/notifications/channels",
        None,
        &[("cookie", cookie.as_str())],
        b"",
        false,
    ));
    assert_eq!(list_ch.status, 200);
    assert_eq!(
        body_json(&list_ch)
            .get("channels")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(1)
    );

    let created_grp = harness.app.handle(&admin_json_request(
        "/api/v1/admin/notifications/groups",
        &cookie,
        "{\"id\":\"grp-1\",\"name\":\"Example Ops\",\"channel_ids\":[\"ch-1\"]}",
    ));
    assert_eq!(created_grp.status, 200);

    let created_rule = harness.app.handle(&admin_json_request(
            "/api/v1/admin/notifications/rules",
            &cookie,
            "{\"id\":\"rule-1\",\"name\":\"Offline\",\"rule_type\":\"agent_offline\",\"notification_group_id\":\"grp-1\"}",
        ));
    assert_eq!(created_rule.status, 200);

    let del_rule = harness.app.handle(&request(
        "DELETE",
        "/api/v1/admin/notifications/rules/rule-1",
        None,
        &[("cookie", cookie.as_str())],
        b"",
        false,
    ));
    assert_eq!(del_rule.status, 200);

    let del_grp = harness.app.handle(&request(
        "DELETE",
        "/api/v1/admin/notifications/groups/grp-1",
        None,
        &[("cookie", cookie.as_str())],
        b"",
        false,
    ));
    assert_eq!(del_grp.status, 200);

    let del_ch = harness.app.handle(&request(
        "DELETE",
        "/api/v1/admin/notifications/channels/ch-1",
        None,
        &[("cookie", cookie.as_str())],
        b"",
        false,
    ));
    assert_eq!(del_ch.status, 200);
}

#[test]
fn mfa_totp_setup_policy_and_login_enforcement() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let methods = harness.app.handle(&request(
        "GET",
        "/api/v1/auth/methods",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(methods.status, 200);
    let methods_json: Value = serde_json::from_slice(&methods.body).unwrap();
    assert_eq!(methods_json["require_password"], Value::Bool(true));
    assert_eq!(methods_json["require_totp"], Value::Bool(false));
    assert_eq!(methods_json["totp_enabled"], Value::Bool(false));

    let login_res = login(&harness.app, ADMIN_PASSWORD, false);
    assert_eq!(login_res.status, 200);
    let cookie = cookie_pair(&login_res);

    let setup_res = harness.app.handle(&admin_json_request(
        "/api/v1/admin/security/totp/setup",
        &cookie,
        "{}",
    ));
    assert_eq!(setup_res.status, 200);
    let setup_json: Value = serde_json::from_slice(&setup_res.body).unwrap();
    let secret = setup_json["secret"].as_str().unwrap().to_owned();
    let secret_bytes = crate::mfa::base32_decode(&secret).unwrap();
    let step = (START_MS / 1000) / 30;
    let code = crate::mfa::compute_totp_at_step(&secret_bytes, step);

    let enable_body = serde_json::json!({ "code": code }).to_string();
    let enable_res = harness.app.handle(&admin_json_request(
        "/api/v1/admin/security/totp/enable",
        &cookie,
        &enable_body,
    ));
    assert_eq!(enable_res.status, 200);

    let policy_body = serde_json::json!({
        "require_password": true,
        "require_totp": true,
        "require_passkey": false
    })
    .to_string();
    let policy_res = harness.app.handle(&admin_json_request(
        "/api/v1/admin/security/policy",
        &cookie,
        &policy_body,
    ));
    assert_eq!(policy_res.status, 200);

    // 缺少 TOTP 验证码时登录被拒绝
    // Login without TOTP code is rejected
    let missing_totp = login(&harness.app, ADMIN_PASSWORD, false);
    assert_eq!(missing_totp.status, 401);

    // 提供有效 TOTP 验证码时登录成功
    // Login with valid TOTP code succeeds
    let full_login_body = serde_json::to_vec(&serde_json::json!({
        "username": ADMIN_USERNAME,
        "password": ADMIN_PASSWORD,
        "totp_code": code
    }))
    .unwrap();
    let full_login = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/login",
        None,
        &[("content-type", "application/json")],
        &full_login_body,
        false,
    ));
    assert_eq!(full_login.status, 200);

    // 禁用 TOTP 后策略自动回退为仅口令
    // Disabling TOTP resets policy back to password-only
    let disable_body = serde_json::json!({ "password": ADMIN_PASSWORD }).to_string();
    let disable_res = harness.app.handle(&admin_json_request(
        "/api/v1/admin/security/totp/disable",
        &cookie,
        &disable_body,
    ));
    assert_eq!(disable_res.status, 200);

    let methods_after = harness.app.handle(&request(
        "GET",
        "/api/v1/auth/methods",
        None,
        &[],
        b"",
        false,
    ));
    let methods_after_json: Value = serde_json::from_slice(&methods_after.body).unwrap();
    assert_eq!(methods_after_json["totp_enabled"], Value::Bool(false));
    assert_eq!(methods_after_json["require_totp"], Value::Bool(false));
    assert_eq!(methods_after_json["require_password"], Value::Bool(true));
}

#[test]
fn staged_login_enforces_ordered_factors_and_token_binding() {
    let harness = harness(Some(ADMIN_PASSWORD));
    crate::mfa::save_auth_policy(
        harness.store.as_ref(),
        crate::mfa::AuthPolicy {
            require_password: true,
            require_totp: true,
            require_passkey: true,
        },
        START_MS,
    )
    .expect("store the all-factor auth policy");

    let password_body = serde_json::json!({
        "username": ADMIN_USERNAME,
        "password": ADMIN_PASSWORD,
    })
    .to_string();
    let password_step = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/login/password",
        None,
        &[("content-type", "application/json")],
        password_body.as_bytes(),
        false,
    ));
    assert_eq!(password_step.status, 200);
    assert!(response_header(&password_step, "Set-Cookie").is_none());
    let password_json = body_json(&password_step);
    assert_eq!(password_json["next"], Value::String("passkey".to_owned()));
    let token = password_json["login_token"]
        .as_str()
        .expect("the password step should return a login token")
        .to_owned();

    // 账密之后直接提交 TOTP 会被拒绝，必须先完成通行密钥
    // Submitting TOTP right after the password step is rejected until Passkey is verified
    let totp_before_passkey = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/login/totp",
        None,
        &[("content-type", "application/json")],
        serde_json::json!({"login_token": token, "totp_code": "000000"})
            .to_string()
            .as_bytes(),
        false,
    ));
    assert_error(&totp_before_passkey, 401, "invalid_login_token");

    // 缺少通行密钥断言时不会进入下一阶段
    // A Passkey step without an assertion does not advance to the next factor
    let missing_assertion = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/login/passkey",
        None,
        &[("content-type", "application/json")],
        serde_json::json!({"login_token": token})
            .to_string()
            .as_bytes(),
        false,
    ));
    assert_error(&missing_assertion, 401, "passkey_required");

    // 未完成账密阶段时不接受空令牌的通行密钥请求
    // A Passkey request without a token is rejected before the password stage completes
    let missing_token = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/login/passkey",
        None,
        &[("content-type", "application/json")],
        b"{}",
        false,
    ));
    assert_error(&missing_token, 401, "invalid_login_token");
}

#[test]
fn staged_totp_login_preserves_the_password_step_and_clears_the_token() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let secret = "JBSWY3DPEHPK3PXP".to_owned();
    let mut settings = std::collections::BTreeMap::new();
    settings.insert(
        crate::mfa::TOTP_SECRET_SETTING_KEY.to_owned(),
        secret.clone(),
    );
    settings.insert(
        crate::mfa::TOTP_ENABLED_SETTING_KEY.to_owned(),
        "true".to_owned(),
    );
    harness
        .store
        .set_settings(&settings, START_MS)
        .expect("store the TOTP secret");
    crate::mfa::save_auth_policy(
        harness.store.as_ref(),
        crate::mfa::AuthPolicy {
            require_password: true,
            require_totp: true,
            require_passkey: false,
        },
        START_MS,
    )
    .expect("store the password and TOTP policy");
    let secret_bytes = crate::mfa::base32_decode(&secret).expect("decode the TOTP secret");
    let step = (START_MS / 1000) / 30;
    let code = crate::mfa::compute_totp_at_step(&secret_bytes, step);
    let valid_codes = [step.saturating_sub(1), step, step + 1]
        .into_iter()
        .map(|candidate| crate::mfa::compute_totp_at_step(&secret_bytes, candidate))
        .collect::<Vec<_>>();
    let wrong_code = (0..1_000_000u32)
        .map(|value| format!("{value:06}"))
        .find(|candidate| !valid_codes.contains(candidate))
        .expect("find a code outside the accepted TOTP window");

    let post_auth = |path: &str, body: &str| {
        harness.app.handle(&request(
            "POST",
            path,
            None,
            &[("content-type", "application/json")],
            body.as_bytes(),
            false,
        ))
    };
    let password_body = serde_json::json!({
        "username": ADMIN_USERNAME,
        "password": ADMIN_PASSWORD,
    })
    .to_string();
    let password_step = post_auth("/api/v1/auth/login/password", &password_body);
    assert_eq!(password_step.status, 200);
    assert!(response_header(&password_step, "Set-Cookie").is_none());
    let password_json = body_json(&password_step);
    assert_eq!(password_json["next"], Value::String("totp".to_owned()));
    let token = password_json["login_token"]
        .as_str()
        .expect("the password step should return a login token")
        .to_owned();

    let no_token = post_auth(
        "/api/v1/auth/login/totp",
        &serde_json::json!({"totp_code": code}).to_string(),
    );
    assert_error(&no_token, 401, "invalid_login_token");

    let wrong_totp = post_auth(
        "/api/v1/auth/login/totp",
        &serde_json::json!({"login_token": token, "totp_code": wrong_code}).to_string(),
    );
    assert_error(&wrong_totp, 401, "invalid_totp");
    assert!(response_header(&wrong_totp, "Set-Cookie").is_none());

    let success_body = serde_json::json!({"login_token": token, "totp_code": code}).to_string();
    let success = post_auth("/api/v1/auth/login/totp", &success_body);
    assert_eq!(success.status, 200);
    let success_json = body_json(&success);
    assert_eq!(
        success_json["expires_in_seconds"],
        Value::from(SESSION_TTL_SECONDS)
    );
    let cookie = cookie_pair(&success);
    let session = harness
        .app
        .handle(&get_with_cookie("/api/v1/auth/session", None, &cookie));
    assert_eq!(body_json(&session)["authenticated"], Value::Bool(true));

    let replay = post_auth("/api/v1/auth/login/totp", &success_body);
    assert_error(&replay, 401, "invalid_login_token");
}

#[test]
fn passkey_start_endpoints_return_webauthn_options_and_use_forwarded_host() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    crate::mfa::save_passkeys(
        harness.store.as_ref(),
        &[crate::mfa::StoredPasskey {
            id: "pk-example".to_owned(),
            name: "Example Key".to_owned(),
            credential_id_b64: "example-credential-id".to_owned(),
            public_key_b64: "example-public-key".to_owned(),
            sign_count: 0,
            created_at_ms: START_MS,
            last_used_at_ms: None,
        }],
        START_MS,
    )
    .expect("store the example passkey");

    let register = harness.app.handle(&request(
        "POST",
        "/api/v1/admin/security/passkey/register/start",
        None,
        &[
            ("content-type", "application/json"),
            ("cookie", cookie.as_str()),
            ("host", "lanx.example.com"),
            ("x-forwarded-host", "lanx.example.com:8443"),
        ],
        br#"{"name":"Example Key"}"#,
        false,
    ));
    assert_eq!(register.status, 200);
    let register_json = body_json(&register);
    assert_eq!(register_json["rp"]["id"], "lanx.example.com");
    assert_eq!(register_json["user"]["displayName"], ADMIN_USERNAME);
    assert_eq!(
        register_json["pubKeyCredParams"],
        serde_json::json!([{"type": "public-key", "alg": -7}])
    );
    assert_eq!(
        register_json["excludeCredentials"],
        serde_json::json!([{"id": "example-credential-id", "type": "public-key"}])
    );
    assert!(register_json["authenticatorSelection"].is_object());
    assert_eq!(register_json["attestation"], "none");
    assert!(register_json["challenge"].as_str().is_some());

    let login_start = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/passkey/start",
        None,
        &[
            ("content-type", "application/json"),
            ("host", "lanx.example.com"),
        ],
        b"{}",
        false,
    ));
    assert_eq!(login_start.status, 200);
    let login_json = body_json(&login_start);
    assert_eq!(login_json["rpId"], "lanx.example.com");
    assert_eq!(
        login_json["allowCredentials"],
        serde_json::json!([{"id": "example-credential-id", "type": "public-key"}])
    );
    assert!(login_json["challenge"].as_str().is_some());
}
