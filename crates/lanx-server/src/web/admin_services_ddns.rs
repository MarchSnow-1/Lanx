// 后台服务探测与 DDNS 配置管理接口
// Admin service probe and DDNS profile handlers
use super::*;

impl WebApp {
    pub(super) fn admin_services(&self) -> HttpResponse {
        let targets = match self.store.list_service_targets() {
            Ok(targets) => targets,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list service targets ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let revision = match actions_revision(self.store.as_ref()) {
            Ok(revision) => revision,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read the action revision ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let services: Vec<ServiceView> = targets.iter().map(ServiceView::from).collect();
        self.json_response(
            200,
            &AdminServicesBody {
                ok: true,
                revision,
                services,
            },
        )
    }

    pub(super) fn admin_upsert_service(&self, request: &HttpRequest) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(body) = serde_json::from_value::<ServiceUpsertBody>(value) else {
            return self.api_error(400, "bad_request");
        };
        let now = (self.clock)();
        let targets = match self.store.list_service_targets() {
            Ok(targets) => targets,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list service targets ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let existing = body
            .id
            .as_ref()
            .and_then(|id| targets.iter().find(|target| &target.id == id));
        if existing.is_none() && targets.len() >= MAX_SERVICE_TARGETS {
            return self.api_error(400, "bad_request");
        }
        if !is_safe_admin_text(&body.name, lanx_proto::MAX_SERVICE_NAME_LEN, false) {
            return self.api_error(400, "bad_request");
        }
        if !matches!(body.kind.as_str(), "http" | "https" | "tcp" | "icmp") {
            return self.api_error(400, "bad_request");
        }
        if !is_safe_service_target(&body.kind, &body.target) {
            return self.api_error(400, "bad_request");
        }
        let interval_seconds = body.interval_seconds.unwrap_or(60);
        if !(lanx_proto::MIN_SERVICE_INTERVAL_SECONDS..=lanx_proto::MAX_SERVICE_INTERVAL_SECONDS)
            .contains(&interval_seconds)
        {
            return self.api_error(400, "bad_request");
        }
        let timeout_ms = body.timeout_ms.unwrap_or(3000);
        if !(lanx_proto::MIN_SERVICE_TIMEOUT_MS..=lanx_proto::MAX_SERVICE_TIMEOUT_MS)
            .contains(&timeout_ms)
        {
            return self.api_error(400, "bad_request");
        }
        let groups = body.groups.unwrap_or_default();
        let agents = body.agents.unwrap_or_default();
        if groups.len() > MAX_SERVICE_GROUPS || agents.len() > MAX_SERVICE_AGENTS {
            return self.api_error(400, "bad_request");
        }
        let known_groups = match self.known_group_names() {
            Ok(groups) => groups,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agent groups ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        if groups.iter().any(|group| !known_groups.contains(group)) {
            return self.api_error(400, "bad_request");
        }
        for agent in &agents {
            match self.agent_exists(agent) {
                Ok(true) => {}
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
        let id = match body.id {
            Some(id) => {
                if !is_valid_service_id(&id) {
                    return self.api_error(400, "bad_request");
                }
                id
            }
            None => match generate_service_id(&targets) {
                Some(id) => id,
                None => return self.api_error(500, "internal_error"),
            },
        };
        let target = ServiceTarget {
            id,
            name: body.name,
            kind: body.kind,
            target: body.target,
            interval_seconds,
            timeout_ms,
            enabled: body.enabled.unwrap_or(true),
            groups,
            agents,
            created_ms: existing.map(|entry| entry.created_ms).unwrap_or(now),
            updated_ms: now,
        };
        if let Err(error) = self.store.upsert_service_target(&target) {
            eprintln!(
                "lanx-server: failed to store a service target ({})",
                db_error_category(&error)
            );
            return self.api_error(500, "internal_error");
        }
        self.invalidate_public_services_cache();
        let revision = match bump_actions_revision(self.store.as_ref(), &self.revision_lock, now) {
            Ok(revision) => revision,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to bump the action revision ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        self.json_response(
            200,
            &AdminServiceBody {
                ok: true,
                revision,
                service: ServiceView::from(&target),
            },
        )
    }

    pub(super) fn handle_admin_service_subpath(&self, request: &HttpRequest) -> HttpResponse {
        if self.authenticate(request).is_none() {
            return self.api_error(401, "unauthorized");
        }
        let rest = request
            .path
            .strip_prefix("/api/v1/admin/services/")
            .unwrap_or_default();
        let mut parts = rest.split('/');
        let shape = (parts.next(), parts.next(), parts.next());
        let (Some(raw_id), Some("delete"), None) = shape else {
            return self.api_error(404, "not_found");
        };
        if request.method != "POST" {
            return self.api_error(405, "method_not_allowed");
        }
        let Some(id) = decode_component(raw_id) else {
            return self.api_error(400, "bad_request");
        };
        if !is_valid_service_id(&id) {
            return self.api_error(400, "bad_request");
        }
        if let Err(response) = self.parse_admin_body(request) {
            return response;
        }
        self.admin_delete_service(&id)
    }

    pub(super) fn admin_delete_service(&self, id: &str) -> HttpResponse {
        let deleted = match self.store.delete_service_target(id) {
            Ok(deleted) => deleted,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to delete a service target ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        if !deleted {
            return self.api_error(404, "not_found");
        }
        self.invalidate_public_services_cache();
        let now = (self.clock)();
        match bump_actions_revision(self.store.as_ref(), &self.revision_lock, now) {
            Ok(revision) => self.json_response(200, &AdminRevisionBody { ok: true, revision }),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to bump the action revision ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }

    pub(super) fn admin_ddns_profiles(&self) -> HttpResponse {
        match self.store.list_ddns_profiles() {
            Ok(profiles) => {
                let views: Vec<DdnsProfileView> =
                    profiles.iter().map(DdnsProfileView::from).collect();
                self.json_response(
                    200,
                    &DdnsProfilesBody {
                        ok: true,
                        profiles: views,
                    },
                )
            }
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list DDNS profiles ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }

    pub(super) fn admin_ddns_providers(&self) -> HttpResponse {
        self.json_response(
            200,
            &DdnsProvidersBody {
                ok: true,
                providers: crate::ddns::PROVIDERS,
            },
        )
    }

    pub(super) fn admin_upsert_ddns_profile(&self, request: &HttpRequest) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(body) = serde_json::from_value::<DdnsProfileUpsertBody>(value) else {
            return self.api_error(400, "bad_request");
        };
        let profiles = match self.store.list_ddns_profiles() {
            Ok(profiles) => profiles,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list DDNS profiles ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let existing = match body.id.as_deref() {
            Some(raw_id) => {
                if !crate::ddns::is_valid_profile_id(raw_id) {
                    return self.api_error(400, "bad_request");
                }
                match profiles.iter().find(|profile| profile.id == raw_id) {
                    Some(profile) => Some(profile.clone()),
                    None => return self.api_error(404, "not_found"),
                }
            }
            None => None,
        };
        let now = (self.clock)();
        let id = match &existing {
            Some(profile) => profile.id.clone(),
            None => match generate_ddns_profile_id(&profiles) {
                Some(id) => id,
                None => return self.api_error(500, "internal_error"),
            },
        };
        let provider = body.provider.trim().to_owned();
        let name = body.name.trim().to_owned();
        let raw_domains = match body.domains {
            Some(domains) => domains,
            None => existing
                .as_ref()
                .map(|profile| profile.domains.clone())
                .unwrap_or_default(),
        };
        let domains = match crate::ddns::normalize_domains(&raw_domains) {
            Ok(domains) => domains,
            Err(_) => return self.api_error(400, "bad_request"),
        };
        let keep_or_set = |incoming: Option<String>, old: Option<&str>| -> String {
            match incoming {
                Some(value) if !value.is_empty() => value,
                _ => old.unwrap_or("").to_owned(),
            }
        };
        let access_id = match body.access_id {
            Some(value) => value,
            None => existing
                .as_ref()
                .map(|profile| profile.access_id.clone())
                .unwrap_or_default(),
        };
        let access_secret = keep_or_set(
            body.access_secret,
            existing
                .as_ref()
                .map(|profile| profile.access_secret.as_str()),
        );
        let webhook_url = match body.webhook_url.map(|url| url.trim().to_owned()) {
            Some(url) if !url.is_empty() => url,
            _ => existing
                .as_ref()
                .map(|profile| profile.webhook_url.clone())
                .unwrap_or_default(),
        };
        let webhook_request_body = keep_or_set(
            body.webhook_request_body,
            existing
                .as_ref()
                .map(|profile| profile.webhook_request_body.as_str()),
        );
        let webhook_headers = keep_or_set(
            body.webhook_headers,
            existing
                .as_ref()
                .map(|profile| profile.webhook_headers.as_str()),
        );
        let profile = DdnsProfile {
            id,
            name,
            provider,
            enable_ipv4: body
                .enable_ipv4
                .or_else(|| existing.as_ref().map(|profile| profile.enable_ipv4))
                .unwrap_or(false),
            enable_ipv6: body
                .enable_ipv6
                .or_else(|| existing.as_ref().map(|profile| profile.enable_ipv6))
                .unwrap_or(false),
            max_retries: body
                .max_retries
                .or_else(|| existing.as_ref().map(|profile| profile.max_retries))
                .unwrap_or(3),
            domains,
            access_id,
            access_secret,
            webhook_url,
            webhook_method: body
                .webhook_method
                .or_else(|| existing.as_ref().map(|profile| profile.webhook_method))
                .unwrap_or(1),
            webhook_request_type: body
                .webhook_request_type
                .or_else(|| {
                    existing
                        .as_ref()
                        .map(|profile| profile.webhook_request_type)
                })
                .unwrap_or(1),
            webhook_request_body,
            webhook_headers,
            ipv4_source: body
                .ipv4_source
                .map(|value| value.trim().to_ascii_lowercase())
                .filter(|value| !value.is_empty())
                .or_else(|| existing.as_ref().map(|profile| profile.ipv4_source.clone()))
                .unwrap_or_else(|| "egress".to_owned()),
            ipv4_interface: body
                .ipv4_interface
                .map(|value| value.trim().to_owned())
                .or_else(|| {
                    existing
                        .as_ref()
                        .map(|profile| profile.ipv4_interface.clone())
                })
                .unwrap_or_default(),
            ipv4_match: body
                .ipv4_match
                .map(|value| value.trim().to_owned())
                .or_else(|| existing.as_ref().map(|profile| profile.ipv4_match.clone()))
                .unwrap_or_default(),
            ipv6_source: body
                .ipv6_source
                .map(|value| value.trim().to_ascii_lowercase())
                .filter(|value| !value.is_empty())
                .or_else(|| existing.as_ref().map(|profile| profile.ipv6_source.clone()))
                .unwrap_or_else(|| "egress".to_owned()),
            ipv6_interface: body
                .ipv6_interface
                .map(|value| value.trim().to_owned())
                .or_else(|| {
                    existing
                        .as_ref()
                        .map(|profile| profile.ipv6_interface.clone())
                })
                .unwrap_or_default(),
            ipv6_match: body
                .ipv6_match
                .map(|value| value.trim().to_owned())
                .or_else(|| existing.as_ref().map(|profile| profile.ipv6_match.clone()))
                .unwrap_or_default(),
            notify_success_group_id: body
                .notify_success_group_id
                .map(|value| value.trim().to_owned())
                .or_else(|| {
                    existing
                        .as_ref()
                        .map(|profile| profile.notify_success_group_id.clone())
                })
                .unwrap_or_default(),
            notify_failure_group_id: body
                .notify_failure_group_id
                .map(|value| value.trim().to_owned())
                .or_else(|| {
                    existing
                        .as_ref()
                        .map(|profile| profile.notify_failure_group_id.clone())
                })
                .unwrap_or_default(),
            created_ms: existing
                .as_ref()
                .map(|profile| profile.created_ms)
                .unwrap_or(now),
            updated_ms: match &existing {
                Some(profile) => now.max(profile.updated_ms.saturating_add(1)),
                None => now,
            },
        };
        if crate::ddns::validate_profile(&profile).is_err() {
            return self.api_error(400, "bad_request");
        }
        if let Err(error) = self.store.upsert_ddns_profile(&profile) {
            eprintln!(
                "lanx-server: failed to store a DDNS profile ({})",
                db_error_category(&error)
            );
            return self.api_error(500, "internal_error");
        }
        self.json_response(
            200,
            &DdnsProfileBody {
                ok: true,
                profile: DdnsProfileView::from(&profile),
            },
        )
    }

    pub(super) fn handle_admin_ddns_subpath(&self, request: &HttpRequest) -> HttpResponse {
        if self.authenticate(request).is_none() {
            return self.api_error(401, "unauthorized");
        }
        let rest = request
            .path
            .strip_prefix("/api/v1/admin/ddns/")
            .unwrap_or_default();
        let mut parts = rest.split('/');
        let shape = (parts.next(), parts.next(), parts.next());
        match (shape, request.method.as_str()) {
            ((Some("providers"), None, None), "GET") => self.admin_ddns_providers(),
            ((Some("providers"), None, None), _) => self.api_error(405, "method_not_allowed"),
            ((Some("batch-delete"), None, None), "POST") => self.admin_batch_delete_ddns(request),
            ((Some("batch-delete"), None, None), _) => self.api_error(405, "method_not_allowed"),
            ((Some(raw_id), Some("delete"), None), "POST") => {
                if let Err(response) = self.parse_admin_body(request) {
                    return response;
                }
                let Some(id) = decode_component(raw_id) else {
                    return self.api_error(400, "bad_request");
                };
                if !crate::ddns::is_valid_profile_id(&id) {
                    return self.api_error(400, "bad_request");
                }
                self.admin_delete_ddns_profiles(&[id])
            }
            ((Some(_raw_id), Some("delete"), None), _) => self.api_error(405, "method_not_allowed"),
            _ => self.api_error(404, "not_found"),
        }
    }

    pub(super) fn admin_batch_delete_ddns(&self, request: &HttpRequest) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(body) = serde_json::from_value::<DdnsBatchDeleteBody>(value) else {
            return self.api_error(400, "bad_request");
        };
        if body.ids.is_empty() || body.ids.len() > MAX_DDNS_BATCH_DELETE {
            return self.api_error(400, "bad_request");
        }
        let mut unique: Vec<String> = Vec::with_capacity(body.ids.len());
        for id in body.ids {
            if !crate::ddns::is_valid_profile_id(&id) {
                return self.api_error(400, "bad_request");
            }
            if !unique.contains(&id) {
                unique.push(id);
            }
        }
        self.admin_delete_ddns_profiles(&unique)
    }

    pub(super) fn admin_delete_ddns_profiles(&self, ids: &[String]) -> HttpResponse {
        let deleted = match self.store.delete_ddns_profiles(ids) {
            Ok(deleted) => deleted,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to delete DDNS profiles ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        if deleted == 0 {
            return self.api_error(404, "not_found");
        }
        self.remove_ddns_profile_bindings(ids);
        self.json_response(200, &DdnsDeleteBody { ok: true, deleted })
    }

    /// 删除 DDNS 配置后从全部 agent 元数据中移除对应绑定
    /// Remove the deleted DDNS profile identifiers from every agent metadata binding
    pub(super) fn remove_ddns_profile_bindings(&self, ids: &[String]) {
        let entries = match self.store.list_agent_metadata() {
            Ok(entries) => entries,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agent metadata for DDNS cleanup ({})",
                    db_error_category(&error)
                );
                return;
            }
        };
        for (agent_id, metadata) in entries {
            if !metadata
                .ddns_profiles
                .iter()
                .any(|id| ids.iter().any(|removed| removed == id))
            {
                continue;
            }
            let mut input = metadata_to_input(&metadata);
            input
                .ddns_profiles
                .retain(|id| !ids.iter().any(|removed| removed == id));
            if let Err(error) = self.store.upsert_agent_metadata(&agent_id, &input) {
                eprintln!(
                    "lanx-server: failed to clear a DDNS binding ({})",
                    db_error_category(&error)
                );
            }
        }
    }

    /// 手动清除服务器监测历史；body 可为空、{} 或指定 agent_id
    /// Manually clear server report history; body may be empty, {} or specify agent_id
    pub(super) fn admin_clear_reports(&self, request: &HttpRequest) -> HttpResponse {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct ClearReportsBody {
            agent_id: Option<String>,
        }
        let agent_id = if request.body.is_empty() {
            None
        } else {
            let body: ClearReportsBody = match serde_json::from_slice(&request.body) {
                Ok(body) => body,
                Err(_) => return self.api_error(400, "bad_request"),
            };
            if let Some(ref id) = body.agent_id
                && !is_valid_agent_id(id)
            {
                return self.api_error(400, "bad_request");
            }
            body.agent_id
        };
        let deleted = match self.store.clear_reports(agent_id.as_deref()) {
            Ok(deleted) => deleted,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to clear report history ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        self.json_response(200, &DdnsDeleteBody { ok: true, deleted })
    }

    /// 手动清除探测目标监测历史；body 可为空、{} 或指定 service_id
    /// Manually clear service probe result history; body may be empty, {} or specify service_id
    pub(super) fn admin_clear_service_results(&self, request: &HttpRequest) -> HttpResponse {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct ClearServicesBody {
            service_id: Option<String>,
        }
        let service_id = if request.body.is_empty() {
            None
        } else {
            let body: ClearServicesBody = match serde_json::from_slice(&request.body) {
                Ok(body) => body,
                Err(_) => return self.api_error(400, "bad_request"),
            };
            if let Some(ref id) = body.service_id
                && !is_valid_service_id(id)
            {
                return self.api_error(400, "bad_request");
            }
            body.service_id
        };
        let deleted = match self.store.clear_service_results(service_id.as_deref()) {
            Ok(deleted) => deleted,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to clear service probe history ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        self.invalidate_public_services_cache();
        self.json_response(200, &DdnsDeleteBody { ok: true, deleted })
    }
}
