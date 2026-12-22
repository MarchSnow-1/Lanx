// 后台节点、个人资料、分组与元数据管理接口
// Admin agent, profile, group, and metadata management handlers
use super::*;

impl WebApp {
    pub(super) fn admin_agents(&self) -> HttpResponse {
        let metadata = match self.metadata_map() {
            Ok(metadata) => metadata,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agent metadata ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let credentials = match self.store.list_agent_credentials() {
            Ok(credentials) => credentials,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agent credentials ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let summaries = match self.store.list_agents() {
            Ok(summaries) => summaries,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agents ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };

        let now = (self.clock)();
        let offline_after_ms = self.effective_offline_after_seconds().saturating_mul(1000);
        let mut views: BTreeMap<String, AdminAgentView> = BTreeMap::new();
        for credential in &credentials {
            match views.get_mut(&credential.agent_id) {
                Some(view) => {
                    if view.source == "webui" {
                        view.created_at_ms = Some(credential.created_at_ms);
                    }
                }
                None => {
                    views.insert(
                        credential.agent_id.clone(),
                        AdminAgentView::empty(
                            &credential.agent_id,
                            "webui",
                            Some(credential.created_at_ms),
                        ),
                    );
                }
            }
        }
        for summary in &summaries {
            let view = views
                .entry(summary.agent_id.clone())
                .or_insert_with(|| AdminAgentView::empty(&summary.agent_id, "webui", None));
            view.hostname = Some(summary.hostname.clone());
            view.os = Some(summary.os.clone());
            view.arch = Some(summary.arch.clone());
            view.agent_version = Some(summary.agent_version.clone());
            view.last_seen_ms = Some(summary.last_seen_ms);
            view.online = now.saturating_sub(summary.last_seen_ms) <= offline_after_ms;
            if let Some(latest) = summary.latest.as_ref() {
                view.region = latest.region.clone();
                view.os_name = latest.os_name.clone();
                view.os_version = latest.os_version.clone();
                view.cpu_model = latest.cpu_model.clone();
                view.public_ip = latest
                    .egress_ipv4
                    .clone()
                    .or_else(|| latest.public_ip.clone().filter(|ip| !ip.contains(':')))
                    .or_else(|| latest.egress_ipv6.clone())
                    .or_else(|| latest.public_ip.clone());
            }
        }
        for view in views.values_mut() {
            if let Some(entry) = metadata.get(&view.agent_id) {
                view.display_name = entry.display_name.clone();
                view.tags = entry.tags.clone();
                view.group_name = entry.group_name.clone();
                view.display_index = entry.display_index;
                view.hide_for_guest = entry.hide_for_guest;
                view.note = entry.note.clone();
                view.public_note = entry.public_note.clone();
                view.enable_ddns = entry.enable_ddns;
                view.ddns_profiles = entry.ddns_profiles.clone();
                view.report_interval_seconds = entry.report_interval_seconds;
                if entry.region.is_some() {
                    view.region = entry.region.clone();
                }
            }
        }
        let agents: Vec<AdminAgentView> = views.into_values().collect();
        self.json_response(200, &AdminAgentsBody { ok: true, agents })
    }

    pub(super) fn admin_create_agent(&self, request: &HttpRequest) -> HttpResponse {
        if let Err(response) = self.parse_admin_body(request) {
            return response;
        }
        let existing = match self.all_agent_ids() {
            Ok(existing) => existing,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agents ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let now = (self.clock)();
        for _ in 0..ADMIN_AGENT_ID_ATTEMPTS {
            let Some(agent_id) = generate_agent_id() else {
                return self.api_error(500, "internal_error");
            };
            if existing.contains(&agent_id) {
                continue;
            }
            let Some(token) = generate_agent_token() else {
                return self.api_error(500, "internal_error");
            };
            if let Err(error) = self.store.upsert_agent_credential_with_token(
                &agent_id,
                &token_digest(&token),
                &token,
                now,
            ) {
                eprintln!(
                    "lanx-server: failed to store an agent credential ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
            return self.json_response(
                200,
                &AgentCredentialBody {
                    ok: true,
                    agent_id: &agent_id,
                    token: &token,
                },
            );
        }
        self.api_error(500, "internal_error")
    }

    pub(super) fn admin_rotate_agent(&self, agent_id: &str) -> HttpResponse {
        match self.store.agent_credential_digest(agent_id) {
            Ok(Some(_)) => {}
            Ok(None) => return self.api_error(404, "not_found"),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read an agent credential ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        }
        let Some(token) = generate_agent_token() else {
            return self.api_error(500, "internal_error");
        };
        let now = (self.clock)();
        if let Err(error) = self.store.upsert_agent_credential_with_token(
            agent_id,
            &token_digest(&token),
            &token,
            now,
        ) {
            eprintln!(
                "lanx-server: failed to rotate an agent credential ({})",
                db_error_category(&error)
            );
            return self.api_error(500, "internal_error");
        }
        self.json_response(
            200,
            &AgentCredentialBody {
                ok: true,
                agent_id,
                token: &token,
            },
        )
    }

    pub(super) fn admin_delete_agent(&self, agent_id: &str) -> HttpResponse {
        match self.store.delete_agent_data(agent_id) {
            Ok(true) => {
                self.invalidate_public_services_cache();
                self.json_response(200, &OkBody { ok: true })
            }
            Ok(false) => self.api_error(404, "not_found"),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to delete agent data ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }

    pub(super) fn admin_agent_detail(&self, agent_id: &str) -> HttpResponse {
        let summary = match self.store.find_agent(agent_id) {
            Ok(Some(summary)) => summary,
            Ok(None) => return self.api_error(404, "not_found"),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to find agent detail ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let latest = match self.store.latest_report(agent_id) {
            Ok(report) => report,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read latest report for detail ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let created_at_ms = match self.store.list_agent_credentials() {
            Ok(credentials) => credentials
                .into_iter()
                .filter(|credential| credential.agent_id == agent_id)
                .map(|credential| credential.created_at_ms)
                .min(),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agent credentials for detail ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let metadata = match self.metadata_map() {
            Ok(map) => map.get(agent_id).cloned(),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read metadata for detail ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };

        let now = (self.clock)();
        let offline_after_ms = self.effective_offline_after_seconds().saturating_mul(1000);
        let online = now.saturating_sub(summary.last_seen_ms) <= offline_after_ms;
        let report = latest.as_ref();
        let interfaces = report
            .map(|r| {
                r.metrics
                    .networks
                    .iter()
                    .map(|nic| AdminNetworkInterfaceDetail {
                        name: nic.interface.clone(),
                        mac_address: nic.mac_address.clone(),
                        ipv4_addrs: nic.ipv4_addrs.clone(),
                        ipv6_addrs: nic.ipv6_addrs.clone(),
                        rx_bytes: nic.rx_bytes,
                        tx_bytes: nic.tx_bytes,
                    })
                    .collect()
            })
            .unwrap_or_default();

        let detail = AdminAgentDetail {
            agent_id: summary.agent_id,
            hostname: summary.hostname,
            display_name: metadata.and_then(|m| m.display_name),
            os: summary.os,
            os_name: report.and_then(|r| r.os_name.clone()),
            os_version: report.and_then(|r| r.os_version.clone()),
            arch: summary.arch,
            cpu_model: report.and_then(|r| r.cpu_model.clone()),
            agent_version: report.map(|r| r.agent_version.clone()),
            region: report.and_then(|r| r.region.clone()),
            online,
            last_seen_ms: summary.last_seen_ms,
            created_at_ms,
            egress_ipv4: report.and_then(|r| r.egress_ipv4.clone()),
            egress_ipv6: report.and_then(|r| r.egress_ipv6.clone()),
            interfaces,
        };

        self.json_response(
            200,
            &AdminAgentDetailBody {
                ok: true,
                agent: detail,
            },
        )
    }

    pub(super) fn admin_install_agent(&self, agent_id: &str) -> HttpResponse {
        match self.store.agent_credential_digest(agent_id) {
            Ok(Some(_)) => {}
            Ok(None) => return self.api_error(404, "not_found"),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read an agent credential ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        }
        match self.store.agent_credential_token(agent_id) {
            Ok(Some(token)) => self.json_response(
                200,
                &AgentCredentialBody {
                    ok: true,
                    agent_id,
                    token: &token,
                },
            ),
            Ok(None) => self.api_error(409, "token_unavailable"),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read an agent token ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }

    pub(super) fn admin_profile(&self) -> HttpResponse {
        let admin = self
            .admin
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.json_response(
            200,
            &ProfileBody {
                ok: true,
                profile: ProfileView {
                    username: admin.username().map(str::to_owned),
                },
            },
        )
    }

    pub(super) fn admin_update_profile(&self, request: &HttpRequest) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(body) = serde_json::from_value::<ProfileUpdateBody>(value) else {
            return self.api_error(400, "bad_request");
        };
        let now = (self.clock)();
        // 读锁在校验后立即释放，随后再获取写锁更新凭据，避免同一线程同时持有读写锁导致死锁
        // Release the read guard right after verification, then take the write guard to update credentials, avoiding one thread holding both locks at once
        let (current_username, current_password_hash) = {
            let admin = self
                .admin
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !admin.is_configured() {
                return self.api_error(503, "auth_not_configured");
            }
            let username = admin.username().unwrap_or_default().to_owned();
            match self.limiter.attempt(
                &admin,
                request.peer.ip(),
                now,
                &username,
                &body.original_password,
            ) {
                LoginOutcome::Accepted => {}
                LoginOutcome::Rejected => return self.api_error(401, "unauthorized"),
                LoginOutcome::RateLimited => return self.api_error(429, "rate_limited"),
            }
            (
                username,
                admin.password_hash().map(str::to_owned).unwrap_or_default(),
            )
        };
        let requested_username = body.new_username.filter(|value| !value.is_empty());
        let requested_password = body.new_password.filter(|value| !value.is_empty());
        if requested_username.is_none() && requested_password.is_none() {
            return self.api_error(400, "bad_request");
        }
        let new_username = match requested_username {
            Some(username) => {
                if !is_valid_admin_username(&username) {
                    return self.api_error(400, "bad_request");
                }
                username
            }
            None => current_username,
        };
        let new_password_hash = match requested_password {
            Some(password) => {
                if !is_valid_new_password(&password) {
                    return self.api_error(400, "bad_request");
                }
                match hash_admin_password(&password) {
                    Some(hash) => hash,
                    None => return self.api_error(500, "internal_error"),
                }
            }
            None => current_password_hash,
        };
        let mut settings = BTreeMap::new();
        settings.insert(ADMIN_USERNAME_SETTING_KEY.to_owned(), new_username.clone());
        settings.insert(
            ADMIN_PASSWORD_HASH_SETTING_KEY.to_owned(),
            new_password_hash.clone(),
        );
        if let Err(error) = self.store.set_settings(&settings, now) {
            eprintln!(
                "lanx-server: failed to store admin profile ({})",
                db_error_category(&error)
            );
            return self.api_error(500, "internal_error");
        }
        // 已有会话继续有效，登录凭据立即切换到新值；会话过期时间不受影响
        // Existing sessions stay valid and login credentials switch immediately; session expiry is unchanged
        let mut admin = self
            .admin
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *admin = AdminCredentials::from_config(Some(&new_username), Some(&new_password_hash));
        self.json_response(
            200,
            &ProfileBody {
                ok: true,
                profile: ProfileView {
                    username: Some(new_username),
                },
            },
        )
    }

    pub(super) fn admin_groups(&self) -> HttpResponse {
        match self.groups_view() {
            Ok(groups) => self.json_response(200, &GroupsBody { ok: true, groups }),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agent groups ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }

    pub(super) fn groups_view(&self) -> lanx_db::Result<Vec<GroupView>> {
        let mut names: BTreeSet<String> = self.store.list_agent_groups()?.into_iter().collect();
        let mut members: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (agent_id, metadata) in self.store.list_agent_metadata()? {
            if let Some(group) = metadata.group_name.filter(|value| !value.is_empty()) {
                names.insert(group.clone());
                members.entry(group).or_default().push(agent_id);
            }
        }
        Ok(names
            .into_iter()
            .map(|name| {
                let mut agents = members.remove(&name).unwrap_or_default();
                agents.sort();
                let count = agents.len();
                GroupView {
                    name,
                    agents,
                    count,
                }
            })
            .collect())
    }

    pub(super) fn admin_upsert_group(&self, request: &HttpRequest) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(body) = serde_json::from_value::<GroupUpsertBody>(value) else {
            return self.api_error(400, "bad_request");
        };
        if !is_safe_admin_text(&body.name, MAX_AGENT_GROUP_LEN, false) {
            return self.api_error(400, "bad_request");
        }
        if body.agents.len() > MAX_GROUP_AGENTS {
            return self.api_error(400, "bad_request");
        }
        let mut listed = Vec::new();
        let mut seen = HashSet::new();
        for agent_id in &body.agents {
            if !seen.insert(agent_id.clone()) {
                continue;
            }
            match self.agent_exists(agent_id) {
                Ok(true) => listed.push(agent_id.clone()),
                Ok(false) => return self.api_error(400, "bad_request"),
                Err(error) => {
                    eprintln!(
                        "lanx-server: failed to check an agent ({})",
                        db_error_category(&error)
                    );
                    return self.api_error(500, "internal_error");
                }
            }
        }
        let metadata = match self.metadata_map() {
            Ok(metadata) => metadata,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agent metadata ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let now = (self.clock)();
        let listed_set: HashSet<&str> = listed.iter().map(String::as_str).collect();
        let mut updates: Vec<(String, AgentMetadataInput)> = Vec::new();
        for (agent_id, entry) in &metadata {
            if entry.group_name.as_deref() == Some(body.name.as_str())
                && !listed_set.contains(agent_id.as_str())
            {
                let mut input = metadata_to_input(entry);
                input.group_name = None;
                updates.push((agent_id.clone(), input));
            }
        }
        for agent_id in &listed {
            let mut input = metadata
                .get(agent_id)
                .map(metadata_to_input)
                .unwrap_or_default();
            input.group_name = Some(body.name.clone());
            updates.push((agent_id.clone(), input));
        }
        for (agent_id, input) in &updates {
            if let Err(error) = self.store.upsert_agent_metadata(agent_id, input) {
                eprintln!(
                    "lanx-server: failed to store agent metadata ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        }
        if let Err(error) = self.store.upsert_agent_group(&body.name, now) {
            eprintln!(
                "lanx-server: failed to store an agent group ({})",
                db_error_category(&error)
            );
            return self.api_error(500, "internal_error");
        }
        self.invalidate_public_services_cache();
        self.admin_groups()
    }

    pub(super) fn admin_delete_group(&self, request: &HttpRequest) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(body) = serde_json::from_value::<GroupDeleteBody>(value) else {
            return self.api_error(400, "bad_request");
        };
        if !is_safe_admin_text(&body.name, MAX_AGENT_GROUP_LEN, false) {
            return self.api_error(400, "bad_request");
        }
        let metadata = match self.metadata_map() {
            Ok(metadata) => metadata,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agent metadata ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        for (agent_id, entry) in &metadata {
            if entry.group_name.as_deref() == Some(body.name.as_str()) {
                let mut input = metadata_to_input(entry);
                input.group_name = None;
                if let Err(error) = self.store.upsert_agent_metadata(agent_id, &input) {
                    eprintln!(
                        "lanx-server: failed to store agent metadata ({})",
                        db_error_category(&error)
                    );
                    return self.api_error(500, "internal_error");
                }
            }
        }
        if let Err(error) = self.store.delete_agent_group(&body.name) {
            eprintln!(
                "lanx-server: failed to delete an agent group ({})",
                db_error_category(&error)
            );
            return self.api_error(500, "internal_error");
        }
        self.invalidate_public_services_cache();
        self.admin_groups()
    }

    pub(super) fn admin_update_metadata(
        &self,
        request: &HttpRequest,
        agent_id: &str,
    ) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(body) = serde_json::from_value::<MetadataUpdateBody>(value) else {
            return self.api_error(400, "bad_request");
        };
        match self.agent_exists(agent_id) {
            Ok(true) => {}
            Ok(false) => return self.api_error(404, "not_found"),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to check an agent ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        }
        let _metadata_guard = self
            .revision_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let all_metadata = match self.store.list_agent_metadata() {
            Ok(entries) => entries,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agent metadata ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let existing = all_metadata
            .iter()
            .find(|(id, _)| id == agent_id)
            .map(|(_, metadata)| metadata.clone());
        let mut input = AgentMetadataInput {
            display_name: existing
                .as_ref()
                .and_then(|entry| entry.display_name.clone()),
            tags: existing
                .as_ref()
                .map(|entry| entry.tags.clone())
                .unwrap_or_default(),
            group_name: existing.as_ref().and_then(|entry| entry.group_name.clone()),
            display_index: existing
                .as_ref()
                .map(|entry| entry.display_index)
                .unwrap_or(0),
            hide_for_guest: existing
                .as_ref()
                .map(|entry| entry.hide_for_guest)
                .unwrap_or(false),
            note: existing.as_ref().and_then(|entry| entry.note.clone()),
            public_note: existing
                .as_ref()
                .and_then(|entry| entry.public_note.clone()),
            region: existing.as_ref().and_then(|entry| entry.region.clone()),
            enable_ddns: existing.as_ref().is_some_and(|entry| entry.enable_ddns),
            ddns_profiles: existing
                .as_ref()
                .map(|entry| entry.ddns_profiles.clone())
                .unwrap_or_default(),
            report_interval_seconds: existing
                .as_ref()
                .and_then(|entry| entry.report_interval_seconds),
        };
        if let Some(display_name) = body.display_name {
            input.display_name = match display_name {
                Some(value) if !value.trim().is_empty() => {
                    let trimmed = value.trim().to_owned();
                    if !is_safe_admin_text(&trimmed, 128, false) {
                        return self.api_error(400, "bad_request");
                    }
                    Some(trimmed)
                }
                _ => None,
            };
        }
        if let Some(name) = input.display_name.as_deref() {
            let normalized = name.trim();
            if all_metadata.iter().any(|(other_id, metadata)| {
                other_id != agent_id
                    && metadata
                        .display_name
                        .as_deref()
                        .is_some_and(|other| other.trim() == normalized)
            }) {
                return self.api_error(409, "duplicate_display_name");
            }
        }
        if let Some(tags) = body.tags {
            if tags.len() > MAX_AGENT_TAGS
                || tags
                    .iter()
                    .any(|tag| !is_safe_admin_text(tag, MAX_AGENT_TAG_LEN, false))
            {
                return self.api_error(400, "bad_request");
            }
            input.tags = tags;
        }
        if let Some(group_name) = body.group_name {
            input.group_name = match group_name {
                Some(value) if !value.is_empty() => {
                    if !is_safe_admin_text(&value, MAX_AGENT_GROUP_LEN, false) {
                        return self.api_error(400, "bad_request");
                    }
                    Some(value)
                }
                _ => None,
            };
        }
        if let Some(display_index) = body.display_index {
            input.display_index = display_index;
        }
        if let Some(hide_for_guest) = body.hide_for_guest {
            input.hide_for_guest = hide_for_guest;
        }
        if let Some(note) = body.note {
            input.note = match note {
                Some(value) if !value.is_empty() => {
                    if !is_safe_admin_text(&value, MAX_AGENT_NOTE_LEN, false) {
                        return self.api_error(400, "bad_request");
                    }
                    Some(value)
                }
                _ => None,
            };
        }
        if let Some(public_note) = body.public_note {
            input.public_note = match public_note {
                Some(value) if !value.is_empty() => {
                    if !is_safe_admin_text(&value, MAX_AGENT_NOTE_LEN, false) {
                        return self.api_error(400, "bad_request");
                    }
                    Some(value)
                }
                _ => None,
            };
        }
        if let Some(region) = body.region {
            input.region = match region {
                Some(value) if !value.is_empty() => {
                    if !is_valid_region(&value) {
                        return self.api_error(400, "bad_request");
                    }
                    Some(value)
                }
                _ => None,
            };
        }
        if let Some(enable_ddns) = body.enable_ddns {
            input.enable_ddns = enable_ddns;
        }
        if let Some(report_interval_seconds) = body.report_interval_seconds {
            input.report_interval_seconds = match report_interval_seconds {
                Some(value) if (1..=3600).contains(&value) => Some(value),
                Some(_) => return self.api_error(400, "bad_request"),
                None => None,
            };
        }
        if let Some(profiles) = body.ddns_profiles {
            let mut unique: Vec<String> = Vec::with_capacity(profiles.len());
            for id in profiles {
                if !crate::ddns::is_valid_profile_id(&id) {
                    return self.api_error(400, "bad_request");
                }
                if unique.contains(&id) {
                    continue;
                }
                unique.push(id);
            }
            if unique.len() > MAX_AGENT_DDNS_PROFILES {
                return self.api_error(400, "bad_request");
            }
            if !unique.is_empty() {
                let known = match self.store.list_ddns_profiles() {
                    Ok(profiles) => profiles,
                    Err(error) => {
                        eprintln!(
                            "lanx-server: failed to list DDNS profiles ({})",
                            db_error_category(&error)
                        );
                        return self.api_error(500, "internal_error");
                    }
                };
                if unique
                    .iter()
                    .any(|id| !known.iter().any(|profile| &profile.id == id))
                {
                    return self.api_error(400, "bad_request");
                }
            }
            input.ddns_profiles = unique;
        }
        let metadata = match self.store.upsert_agent_metadata(agent_id, &input) {
            Ok(metadata) => metadata,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to store agent metadata ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        drop(_metadata_guard);
        self.invalidate_public_services_cache();
        self.json_response(
            200,
            &MetadataBody {
                ok: true,
                agent_id,
                metadata: MetadataView::from(&metadata),
            },
        )
    }
}
