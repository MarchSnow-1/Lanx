// 认证、分步 MFA、TOTP、Passkey 与会话接口
// Authentication, staged MFA, TOTP, Passkey, and session handlers
use super::*;

impl WebApp {
    pub(super) fn login(&self, request: &HttpRequest) -> HttpResponse {
        if request.method != "POST" {
            return self.api_error(405, "method_not_allowed");
        }
        let admin = self
            .admin
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !admin.is_configured() {
            return self.api_error(503, "auth_not_configured");
        }
        if request.body.len() > MAX_AUTH_BODY_BYTES {
            return self.api_error(413, "payload_too_large");
        }
        if !content_type_is_json(request) {
            return self.api_error(415, "bad_request");
        }
        let Ok(body) = serde_json::from_slice::<LoginRequestBody>(&request.body) else {
            return self.api_error(400, "bad_request");
        };
        let policy = load_auth_policy(self.store.as_ref());
        let now = (self.clock)();

        if policy.require_password {
            if let Err((status, code)) = self.check_login_password(
                &admin,
                request,
                body.username.as_deref(),
                body.password.as_deref(),
                now,
            ) {
                return self.api_error(status, code);
            }
        } else if !self.public_limiter.check(request.peer.ip(), now) {
            return self.api_error(429, "rate_limited");
        }

        if policy.require_totp
            && let Err((status, code)) = self.verify_login_totp(body.totp_code.as_deref(), now)
        {
            return self.api_error(status, code);
        }

        if policy.require_passkey {
            let Some(passkey_req) = body.passkey.as_ref() else {
                return self.api_error(401, "passkey_required");
            };
            if let Err((status, code)) = self.verify_login_passkey(passkey_req, now) {
                return self.api_error(status, code);
            }
        }
        self.complete_login_response(request, now)
    }

    pub(super) fn check_login_password(
        &self,
        admin: &AdminCredentials,
        request: &HttpRequest,
        username: Option<&str>,
        password: Option<&str>,
        now_ms: u64,
    ) -> Result<(), (u16, &'static str)> {
        let (Some(username), Some(password)) = (username, password) else {
            return Err((400, "bad_request"));
        };
        if username.is_empty() || password.is_empty() || password.len() > MAX_LOGIN_PASSWORD_BYTES {
            return Err((400, "bad_request"));
        }
        match self
            .limiter
            .attempt(admin, request.peer.ip(), now_ms, username, password)
        {
            LoginOutcome::Accepted => Ok(()),
            LoginOutcome::Rejected => Err((401, "unauthorized")),
            LoginOutcome::RateLimited => Err((429, "rate_limited")),
        }
    }

    pub(super) fn verify_login_totp(
        &self,
        totp_code: Option<&str>,
        now_ms: u64,
    ) -> Result<(), (u16, &'static str)> {
        let Some(totp_code) = totp_code else {
            return Err((401, "totp_required"));
        };
        let Some(secret) = load_totp_secret(self.store.as_ref()) else {
            return Err((503, "totp_not_configured"));
        };
        if !verify_totp_code(&secret, totp_code, now_ms / 1000) {
            return Err((401, "invalid_totp"));
        }
        Ok(())
    }

    pub(super) fn verify_login_passkey(
        &self,
        passkey_req: &PasskeyAssertionRequest,
        now_ms: u64,
    ) -> Result<(), (u16, &'static str)> {
        let Some(challenge) = extract_challenge_from_client_data(&passkey_req.client_data_json)
        else {
            return Err((400, "bad_request"));
        };
        let Some(rp_id) = self
            .mfa_challenges
            .consume(&challenge, ChallengeKind::Login, now_ms)
        else {
            return Err((401, "invalid_challenge"));
        };
        let mut passkeys = load_passkeys(self.store.as_ref());
        let Some(pk_idx) = passkeys
            .iter()
            .position(|p| p.credential_id_b64 == passkey_req.credential_id)
        else {
            return Err((401, "unknown_passkey"));
        };
        let Some(pub_key_bytes) = base64url_decode(&passkeys[pk_idx].public_key_b64) else {
            return Err((500, "internal_error"));
        };
        let Ok(new_sign_count) = verify_passkey_assertion(
            &passkey_req.client_data_json,
            &passkey_req.authenticator_data,
            &passkey_req.signature,
            &challenge,
            &rp_id,
            &pub_key_bytes,
        ) else {
            return Err((401, "invalid_passkey_signature"));
        };
        passkeys[pk_idx].sign_count = new_sign_count;
        passkeys[pk_idx].last_used_at_ms = Some(now_ms);
        if save_passkeys(self.store.as_ref(), &passkeys, now_ms).is_err() {
            return Err((500, "internal_error"));
        }
        Ok(())
    }

    pub(super) fn complete_login_response(
        &self,
        request: &HttpRequest,
        now_ms: u64,
    ) -> HttpResponse {
        let Ok(session_id) = generate_session_id() else {
            return self.api_error(500, "internal_error");
        };
        if self.sessions.create(&session_id, now_ms).is_err() {
            return self.api_error(503, "internal_error");
        }
        self.json_response(
            200,
            &LoginBody {
                ok: true,
                expires_in_seconds: self.session_ttl_seconds,
            },
        )
        .with_header(
            "Set-Cookie",
            session_cookie_value(&session_id, self.session_ttl_seconds, request.is_tls),
        )
    }

    pub(super) fn auth_configured(&self) -> bool {
        self.admin
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_configured()
    }

    pub(super) fn parse_auth_json<T: serde::de::DeserializeOwned>(
        &self,
        request: &HttpRequest,
    ) -> Result<T, HttpResponse> {
        if request.body.len() > MAX_AUTH_BODY_BYTES {
            return Err(self.api_error(413, "payload_too_large"));
        }
        if !content_type_is_json(request) {
            return Err(self.api_error(415, "bad_request"));
        }
        serde_json::from_slice::<T>(&request.body).map_err(|_| self.api_error(400, "bad_request"))
    }

    pub(super) fn issue_pending_login(
        &self,
        request: &HttpRequest,
        now_ms: u64,
        passkey_verified: bool,
    ) -> Result<String, HttpResponse> {
        let Ok(token) = generate_login_token() else {
            return Err(self.api_error(500, "internal_error"));
        };
        if self
            .pending_logins
            .create(&token, request.peer.ip(), now_ms, passkey_verified)
            .is_err()
        {
            return Err(self.api_error(503, "internal_error"));
        }
        Ok(token)
    }

    pub(super) fn pending_login_step(
        &self,
        request: &HttpRequest,
        now_ms: u64,
        passkey_verified: bool,
        next: &'static str,
    ) -> HttpResponse {
        match self.issue_pending_login(request, now_ms, passkey_verified) {
            Ok(token) => self.json_response(
                200,
                &LoginStepBody {
                    ok: true,
                    next,
                    login_token: token,
                },
            ),
            Err(response) => response,
        }
    }

    pub(super) fn login_password_step(&self, request: &HttpRequest) -> HttpResponse {
        if request.method != "POST" {
            return self.api_error(405, "method_not_allowed");
        }
        let admin = self
            .admin
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !admin.is_configured() {
            return self.api_error(503, "auth_not_configured");
        }
        let body: LoginPasswordStepRequest = match self.parse_auth_json(request) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let policy = load_auth_policy(self.store.as_ref());
        if !policy.require_password {
            return self.api_error(400, "bad_request");
        }
        let now = (self.clock)();
        if let Err((status, code)) = self.check_login_password(
            &admin,
            request,
            body.username.as_deref(),
            body.password.as_deref(),
            now,
        ) {
            return self.api_error(status, code);
        }
        if policy.require_passkey {
            return self.pending_login_step(request, now, false, "passkey");
        }
        if policy.require_totp {
            return self.pending_login_step(request, now, false, "totp");
        }
        self.complete_login_response(request, now)
    }

    pub(super) fn login_passkey_step(&self, request: &HttpRequest) -> HttpResponse {
        if request.method != "POST" {
            return self.api_error(405, "method_not_allowed");
        }
        if !self.auth_configured() {
            return self.api_error(503, "auth_not_configured");
        }
        let body: LoginPasskeyStepRequest = match self.parse_auth_json(request) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let policy = load_auth_policy(self.store.as_ref());
        if !policy.require_passkey {
            return self.api_error(400, "bad_request");
        }
        let now = (self.clock)();
        if !policy.require_password && !self.public_limiter.check(request.peer.ip(), now) {
            return self.api_error(429, "rate_limited");
        }
        let token = match body.login_token.as_deref() {
            Some(token) => {
                let Some(state) = self.pending_logins.lookup(token, request.peer.ip(), now) else {
                    return self.api_error(401, "invalid_login_token");
                };
                if state.passkey_verified {
                    return self.api_error(401, "invalid_login_token");
                }
                Some(token.to_owned())
            }
            None => {
                if policy.require_password {
                    return self.api_error(401, "invalid_login_token");
                }
                None
            }
        };
        let Some(passkey_req) = body.passkey.as_ref() else {
            return self.api_error(401, "passkey_required");
        };
        if let Err((status, code)) = self.verify_login_passkey(passkey_req, now) {
            return self.api_error(status, code);
        }
        if policy.require_totp {
            let token = match token {
                Some(token) => {
                    if !self
                        .pending_logins
                        .mark_passkey_verified(&token, request.peer.ip(), now)
                    {
                        return self.api_error(401, "invalid_login_token");
                    }
                    token
                }
                None => match self.issue_pending_login(request, now, true) {
                    Ok(token) => token,
                    Err(response) => return response,
                },
            };
            return self.json_response(
                200,
                &LoginStepBody {
                    ok: true,
                    next: "totp",
                    login_token: token,
                },
            );
        }
        if let Some(token) = token.as_deref() {
            self.pending_logins.remove(token);
        }
        self.complete_login_response(request, now)
    }

    pub(super) fn login_totp_step(&self, request: &HttpRequest) -> HttpResponse {
        if request.method != "POST" {
            return self.api_error(405, "method_not_allowed");
        }
        if !self.auth_configured() {
            return self.api_error(503, "auth_not_configured");
        }
        let body: LoginTotpStepRequest = match self.parse_auth_json(request) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let policy = load_auth_policy(self.store.as_ref());
        if !policy.require_totp {
            return self.api_error(400, "bad_request");
        }
        let now = (self.clock)();
        if !policy.require_password && !self.public_limiter.check(request.peer.ip(), now) {
            return self.api_error(429, "rate_limited");
        }
        let token = match body.login_token.as_deref() {
            Some(token) => {
                let Some(state) = self.pending_logins.lookup(token, request.peer.ip(), now) else {
                    return self.api_error(401, "invalid_login_token");
                };
                if policy.require_passkey && !state.passkey_verified {
                    return self.api_error(401, "invalid_login_token");
                }
                Some(token.to_owned())
            }
            None => {
                if policy.require_password || policy.require_passkey {
                    return self.api_error(401, "invalid_login_token");
                }
                None
            }
        };
        if let Err((status, code)) = self.verify_login_totp(body.totp_code.as_deref(), now) {
            return self.api_error(status, code);
        }
        if let Some(token) = token.as_deref() {
            self.pending_logins.remove(token);
        }
        self.complete_login_response(request, now)
    }

    pub(super) fn auth_methods(&self, request: &HttpRequest) -> HttpResponse {
        if request.method != "GET" {
            return self.api_error(405, "method_not_allowed");
        }
        let policy = load_auth_policy(self.store.as_ref());
        let totp_enabled = load_totp_enabled(self.store.as_ref());
        let has_passkey = !load_passkeys(self.store.as_ref()).is_empty();
        self.json_response(
            200,
            &AuthMethodsBody {
                ok: true,
                require_password: policy.require_password,
                require_totp: policy.require_totp,
                require_passkey: policy.require_passkey,
                totp_enabled,
                has_passkey,
            },
        )
    }

    pub(super) fn auth_passkey_start(&self, request: &HttpRequest) -> HttpResponse {
        if request.method != "POST" {
            return self.api_error(405, "method_not_allowed");
        }
        let now = (self.clock)();
        let rp_id = request_rp_id(request);
        let Ok(challenge) = self.mfa_challenges.issue(ChallengeKind::Login, &rp_id, now) else {
            return self.api_error(500, "internal_error");
        };
        let allow_credentials = load_passkeys(self.store.as_ref())
            .into_iter()
            .map(|p| PasskeyCredentialDescriptor {
                id: p.credential_id_b64,
                kind: "public-key",
            })
            .collect();
        self.json_response(
            200,
            &PasskeyStartBody {
                ok: true,
                challenge,
                rp_id,
                allow_credentials,
            },
        )
    }

    pub(super) fn admin_security(&self) -> HttpResponse {
        let totp_enabled = load_totp_enabled(self.store.as_ref());
        let passkeys = load_passkeys(self.store.as_ref())
            .into_iter()
            .map(|p| PasskeySummary {
                id: p.id,
                name: p.name,
                created_at_ms: p.created_at_ms,
                last_used_at_ms: p.last_used_at_ms,
            })
            .collect();
        let auth_policy = load_auth_policy(self.store.as_ref());
        self.json_response(
            200,
            &AdminSecurityBody {
                ok: true,
                totp_enabled,
                passkeys,
                auth_policy,
            },
        )
    }

    pub(super) fn admin_security_totp_setup(&self) -> HttpResponse {
        let Ok(secret) = generate_totp_secret() else {
            return self.api_error(500, "internal_error");
        };
        let username = self
            .admin
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .username()
            .unwrap_or("admin")
            .to_owned();
        let otpauth_uri = build_otpauth_uri(&username, &secret);
        *self
            .pending_totp_secret
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(secret.clone());
        self.json_response(
            200,
            &TotpSetupBody {
                ok: true,
                secret,
                otpauth_uri,
            },
        )
    }

    pub(super) fn admin_security_totp_enable(&self, request: &HttpRequest) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(body) = serde_json::from_value::<TotpEnableRequest>(value) else {
            return self.api_error(400, "bad_request");
        };
        let pending = self
            .pending_totp_secret
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let Some(secret) = pending else {
            return self.api_error(400, "totp_setup_required");
        };
        let now = (self.clock)();
        if !verify_totp_code(&secret, &body.code, now / 1000) {
            return self.api_error(400, "invalid_totp");
        }
        let mut settings = BTreeMap::new();
        settings.insert(TOTP_SECRET_SETTING_KEY.to_owned(), secret);
        settings.insert(TOTP_ENABLED_SETTING_KEY.to_owned(), "true".to_owned());
        if self.store.set_settings(&settings, now).is_err() {
            return self.api_error(500, "internal_error");
        }
        *self
            .pending_totp_secret
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        self.json_response(200, &OkBody { ok: true })
    }

    pub(super) fn admin_security_totp_disable(&self, request: &HttpRequest) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(body) = serde_json::from_value::<TotpDisableRequest>(value) else {
            return self.api_error(400, "bad_request");
        };
        let admin = self
            .admin
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(username) = admin.username() else {
            return self.api_error(503, "auth_not_configured");
        };
        if !admin.verify(username, &body.password) {
            return self.api_error(400, "invalid_credentials");
        }
        drop(admin);
        let now = (self.clock)();
        let mut policy = load_auth_policy(self.store.as_ref());
        if policy.require_totp && !policy.require_password && !policy.require_passkey {
            return self.api_error(400, "at_least_one_factor_required");
        }
        let mut settings = BTreeMap::new();
        settings.insert(TOTP_ENABLED_SETTING_KEY.to_owned(), "false".to_owned());
        settings.insert(TOTP_SECRET_SETTING_KEY.to_owned(), String::new());
        if self.store.set_settings(&settings, now).is_err() {
            return self.api_error(500, "internal_error");
        }
        policy.require_totp = false;
        if save_auth_policy(self.store.as_ref(), policy, now).is_err() {
            return self.api_error(500, "internal_error");
        }
        self.json_response(200, &OkBody { ok: true })
    }

    pub(super) fn admin_security_passkey_register_start(
        &self,
        request: &HttpRequest,
    ) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(body) = serde_json::from_value::<PasskeyRegisterStartRequest>(value) else {
            return self.api_error(400, "bad_request");
        };
        let _name = body.name.trim();
        let now = (self.clock)();
        let rp_id = request_rp_id(request);
        let Ok(challenge) = self
            .mfa_challenges
            .issue(ChallengeKind::Register, &rp_id, now)
        else {
            return self.api_error(500, "internal_error");
        };
        let username = self
            .admin
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .username()
            .unwrap_or("admin")
            .to_owned();
        let user_id = base64url_encode(username.as_bytes());
        let exclude_credentials = load_passkeys(self.store.as_ref())
            .into_iter()
            .map(|p| PasskeyCredentialDescriptor {
                id: p.credential_id_b64,
                kind: "public-key",
            })
            .collect();
        self.json_response(
            200,
            &PasskeyRegisterStartBody {
                ok: true,
                challenge,
                rp: PasskeyRp {
                    id: rp_id,
                    name: "Lanx".to_owned(),
                },
                user: PasskeyUser {
                    id: user_id,
                    name: username.clone(),
                    display_name: username,
                },
                pub_key_cred_params: vec![PasskeyCredentialParam {
                    kind: "public-key",
                    alg: -7,
                }],
                timeout: 60_000,
                exclude_credentials,
                authenticator_selection: PasskeyAuthenticatorSelection {
                    resident_key: "preferred",
                    user_verification: "preferred",
                },
                attestation: "none",
            },
        )
    }

    pub(super) fn admin_security_passkey_register_finish(
        &self,
        request: &HttpRequest,
    ) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(body) = serde_json::from_value::<PasskeyRegisterFinishRequest>(value) else {
            return self.api_error(400, "bad_request");
        };
        let name = body.name.trim();
        if name.is_empty() || name.len() > 64 {
            return self.api_error(400, "bad_request");
        }
        let Some(challenge) = extract_challenge_from_client_data(&body.client_data_json) else {
            return self.api_error(400, "bad_request");
        };
        let now = (self.clock)();
        let Some(rp_id) = self
            .mfa_challenges
            .consume(&challenge, ChallengeKind::Register, now)
        else {
            return self.api_error(400, "invalid_challenge");
        };
        let Ok((credential_id, public_key, sign_count)) = verify_passkey_registration(
            &body.client_data_json,
            &body.attestation_object,
            &challenge,
            &rp_id,
        ) else {
            return self.api_error(400, "invalid_passkey_registration");
        };
        let credential_id_b64 = base64url_encode(&credential_id);
        let public_key_b64 = base64url_encode(&public_key);
        let mut passkeys = load_passkeys(self.store.as_ref());
        if passkeys
            .iter()
            .any(|p| p.credential_id_b64 == credential_id_b64)
        {
            return self.api_error(409, "passkey_already_exists");
        }
        let id = random_hex(8).unwrap_or_else(|| format!("pk_{now}"));
        passkeys.push(StoredPasskey {
            id: id.clone(),
            name: name.to_owned(),
            credential_id_b64,
            public_key_b64,
            sign_count,
            created_at_ms: now,
            last_used_at_ms: None,
        });
        if save_passkeys(self.store.as_ref(), &passkeys, now).is_err() {
            return self.api_error(500, "internal_error");
        }
        self.json_response(
            200,
            &PasskeyRegisterFinishBody {
                ok: true,
                passkey: PasskeySummary {
                    id,
                    name: name.to_owned(),
                    created_at_ms: now,
                    last_used_at_ms: None,
                },
            },
        )
    }

    pub(super) fn admin_security_passkey_delete(&self, id: &str) -> HttpResponse {
        let Some(decoded_id) = decode_component(id) else {
            return self.api_error(400, "bad_request");
        };
        let mut passkeys = load_passkeys(self.store.as_ref());
        let Some(pos) = passkeys.iter().position(|p| p.id == decoded_id) else {
            return self.api_error(404, "not_found");
        };
        let policy = load_auth_policy(self.store.as_ref());
        if policy.require_passkey && passkeys.len() <= 1 {
            return self.api_error(400, "cannot_delete_last_required_passkey");
        }
        let now = (self.clock)();
        passkeys.remove(pos);
        if save_passkeys(self.store.as_ref(), &passkeys, now).is_err() {
            return self.api_error(500, "internal_error");
        }
        self.json_response(200, &OkBody { ok: true })
    }

    pub(super) fn admin_security_policy(&self, request: &HttpRequest) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(policy) = serde_json::from_value::<AuthPolicy>(value) else {
            return self.api_error(400, "bad_request");
        };
        let totp_enabled = load_totp_enabled(self.store.as_ref());
        let passkey_count = load_passkeys(self.store.as_ref()).len();
        if let Err(code) = policy.validate(totp_enabled, passkey_count) {
            return self.api_error(400, code);
        }
        let now = (self.clock)();
        if save_auth_policy(self.store.as_ref(), policy, now).is_err() {
            return self.api_error(500, "internal_error");
        }
        self.json_response(
            200,
            &AuthPolicyBody {
                ok: true,
                auth_policy: policy,
            },
        )
    }

    /// 仅开发构建开关（dev-quick-login）启用时的 GET 302 快捷登录入口
    /// Dev-only GET 302 quick-login endpoint compiled only when the dev-quick-login feature is enabled
    #[cfg(feature = "dev-quick-login")]
    pub(super) fn dev_quick_login(&self, request: &HttpRequest) -> HttpResponse {
        if request.method != "GET" {
            return self.api_error(405, "method_not_allowed");
        }
        let admin = self
            .admin
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !admin.is_configured() {
            return self.api_error(503, "auth_not_configured");
        }
        let query = request.query.as_deref().unwrap_or("");
        let mut username: Option<String> = None;
        let mut password: Option<String> = None;
        let mut next: Option<String> = None;
        for pair in query.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                let decoded = Self::decode_query_value(v);
                match k {
                    "u" | "username" => username = Some(decoded),
                    "p" | "password" => password = Some(decoded),
                    "next" => next = Some(decoded),
                    _ => {}
                }
            }
        }
        let (Some(username), Some(password)) = (username, password) else {
            return self.api_error(400, "bad_request");
        };
        let now = (self.clock)();
        match self
            .limiter
            .attempt(&admin, request.peer.ip(), now, &username, &password)
        {
            LoginOutcome::Accepted => {}
            LoginOutcome::Rejected => return self.api_error(401, "unauthorized"),
            LoginOutcome::RateLimited => return self.api_error(429, "rate_limited"),
        }
        let Ok(session_id) = generate_session_id() else {
            return self.api_error(500, "internal_error");
        };
        if self.sessions.create(&session_id, now).is_err() {
            return self.api_error(503, "internal_error");
        }
        let location = next
            .filter(|p| p.starts_with('/') && !p.starts_with("//") && !p.contains(['\r', '\n']))
            .unwrap_or_else(|| "/admin".to_owned());
        HttpResponse::new(302, "text/plain; charset=utf-8", Vec::new())
            .with_header("Location", location)
            .with_header("Cache-Control", "no-store")
            .with_header(
                "Set-Cookie",
                session_cookie_value(&session_id, self.session_ttl_seconds, request.is_tls),
            )
    }

    #[cfg(feature = "dev-quick-login")]
    pub(super) fn decode_query_value(input: &str) -> String {
        let bytes = input.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' && i + 2 < bytes.len() {
                if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
                    && let Ok(val) = u8::from_str_radix(hex, 16)
                {
                    out.push(val);
                    i += 3;
                    continue;
                }
            } else if bytes[i] == b'+' {
                out.push(b' ');
                i += 1;
                continue;
            }
            out.push(bytes[i]);
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    pub(super) fn logout(&self, request: &HttpRequest) -> HttpResponse {
        if request.method != "POST" {
            return self.api_error(405, "method_not_allowed");
        }
        if request.body.len() > MAX_AUTH_BODY_BYTES {
            return self.api_error(413, "payload_too_large");
        }
        if !content_type_is_json(request) {
            return self.api_error(415, "bad_request");
        }
        if let Some(session_id) = session_cookie(request) {
            self.sessions.remove(session_id);
        }
        self.json_response(200, &OkBody { ok: true })
            .with_header("Set-Cookie", clear_cookie_value(request.is_tls))
    }

    pub(super) fn session_status(&self, request: &HttpRequest) -> HttpResponse {
        if request.method != "GET" {
            return self.api_error(405, "method_not_allowed");
        }
        let now = (self.clock)();
        match self.authenticate_at(request, now) {
            Some(expires_at_ms) => self.json_response(
                200,
                &SessionBody {
                    ok: true,
                    authenticated: true,
                    expires_in_seconds: Some(remaining_seconds(expires_at_ms, now)),
                    server_version: self.show_version_enabled(true).then(lanx_proto::version),
                },
            ),
            None => self.json_response(
                200,
                &SessionBody {
                    ok: true,
                    authenticated: false,
                    expires_in_seconds: None,
                    server_version: self.show_version_enabled(false).then(lanx_proto::version),
                },
            ),
        }
    }
}
