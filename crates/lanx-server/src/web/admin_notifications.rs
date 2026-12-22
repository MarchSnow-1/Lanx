// 后台通知渠道、通知分组与告警规则管理接口
// Admin notification channel, group, and alert rule handlers
use super::*;

impl WebApp {
    pub(super) fn handle_admin_notifications(&self, request: &HttpRequest) -> HttpResponse {
        if self.authenticate(request).is_none() {
            return self.api_error(401, "unauthorized");
        }
        let rest = request
            .path
            .strip_prefix("/api/v1/admin/notifications/")
            .unwrap_or_default();
        let parts: Vec<&str> = rest.split('/').collect();
        match (parts.as_slice(), request.method.as_str()) {
            (["channels"], "GET") => self.admin_list_notification_channels(),
            (["channels"], "POST") => self.admin_upsert_notification_channel(request),
            (["channels", raw_id], "DELETE") => self.admin_delete_notification_channel(raw_id),
            (["channels", raw_id, "test"], "POST") => self.admin_test_notification_channel(raw_id),
            (["groups"], "GET") => self.admin_list_notification_groups(),
            (["groups"], "POST") => self.admin_upsert_notification_group(request),
            (["groups", raw_id], "DELETE") => self.admin_delete_notification_group(raw_id),
            (["rules"], "GET") => self.admin_list_alert_rules(),
            (["rules"], "POST") => self.admin_upsert_alert_rule(request),
            (["rules", raw_id], "DELETE") => self.admin_delete_alert_rule(raw_id),
            (["channels"] | ["groups"] | ["rules"], _) => self.api_error(405, "method_not_allowed"),
            (["channels", _] | ["groups", _] | ["rules", _], _) => {
                self.api_error(405, "method_not_allowed")
            }
            (["channels", _, "test"], _) => self.api_error(405, "method_not_allowed"),
            _ => self.api_error(404, "not_found"),
        }
    }

    pub(super) fn admin_list_notification_channels(&self) -> HttpResponse {
        match self.store.list_notification_channels() {
            Ok(channels) => {
                let views: Vec<NotificationChannelView> = channels
                    .into_iter()
                    .map(NotificationChannelView::from)
                    .collect();
                self.json_response(
                    200,
                    &NotificationChannelsBody {
                        ok: true,
                        channels: views,
                    },
                )
            }
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list notification channels ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }

    pub(super) fn admin_upsert_notification_channel(&self, request: &HttpRequest) -> HttpResponse {
        let body = match self.parse_admin_body(request) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let Ok(input) = serde_json::from_value::<NotificationChannelInput>(body) else {
            return self.api_error(400, "bad_request");
        };
        let name = input.name.trim().to_owned();
        if name.is_empty() || name.len() > 128 {
            return self.api_error(400, "bad_request");
        }
        let kind = input.kind.trim().to_owned();
        let config_json = match input.config {
            serde_json::Value::String(s) => s,
            other => other.to_string(),
        };
        if crate::notifications::validate_channel_config(&kind, &config_json).is_err() {
            return self.api_error(400, "bad_request");
        }
        let now = (self.clock)();
        let id = input
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("ch_{}", random_hex(8).unwrap_or_else(|| now.to_string())));
        let existing_created = self
            .store
            .list_notification_channels()
            .ok()
            .and_then(|list| list.into_iter().find(|c| c.id == id))
            .map(|c| c.created_at_ms);
        let channel = lanx_db::NotificationChannel {
            id: id.clone(),
            name,
            kind,
            enabled: input.enabled.unwrap_or(true),
            config_json,
            created_at_ms: existing_created.unwrap_or(now),
            updated_at_ms: now,
        };
        if let Err(error) = self.store.upsert_notification_channel(&channel) {
            eprintln!(
                "lanx-server: failed to upsert notification channel ({})",
                db_error_category(&error)
            );
            return self.api_error(500, "internal_error");
        }
        self.json_response(
            200,
            &NotificationChannelBody {
                ok: true,
                channel: NotificationChannelView::from(channel),
            },
        )
    }

    pub(super) fn admin_delete_notification_channel(&self, raw_id: &str) -> HttpResponse {
        let Some(id) = decode_component(raw_id) else {
            return self.api_error(400, "bad_request");
        };
        match self.store.delete_notification_channel(&id) {
            Ok(true) => self.json_response(200, &OkBody { ok: true }),
            Ok(false) => self.api_error(404, "not_found"),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to delete notification channel ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }

    pub(super) fn admin_test_notification_channel(&self, raw_id: &str) -> HttpResponse {
        let Some(id) = decode_component(raw_id) else {
            return self.api_error(400, "bad_request");
        };
        let channels = match self.store.list_notification_channels() {
            Ok(list) => list,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read notification channel ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let Some(channel) = channels.into_iter().find(|c| c.id == id) else {
            return self.api_error(404, "not_found");
        };
        let result = crate::notifications::test_channel(&channel);
        self.json_response(200, &result)
    }

    pub(super) fn admin_list_notification_groups(&self) -> HttpResponse {
        match self.store.list_notification_groups() {
            Ok(groups) => {
                let views: Vec<NotificationGroupView> = groups
                    .into_iter()
                    .map(NotificationGroupView::from)
                    .collect();
                self.json_response(
                    200,
                    &NotificationGroupsBody {
                        ok: true,
                        groups: views,
                    },
                )
            }
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list notification groups ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }

    pub(super) fn admin_upsert_notification_group(&self, request: &HttpRequest) -> HttpResponse {
        let body = match self.parse_admin_body(request) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let Ok(input) = serde_json::from_value::<NotificationGroupInput>(body) else {
            return self.api_error(400, "bad_request");
        };
        let name = input.name.trim().to_owned();
        if name.is_empty() || name.len() > 128 {
            return self.api_error(400, "bad_request");
        }
        let now = (self.clock)();
        let id = input
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("grp_{}", random_hex(8).unwrap_or_else(|| now.to_string())));
        let existing_created = self
            .store
            .list_notification_groups()
            .ok()
            .and_then(|list| list.into_iter().find(|g| g.id == id))
            .map(|g| g.created_at_ms);
        let group = lanx_db::NotificationGroup {
            id,
            name,
            channel_ids: input.channel_ids,
            created_at_ms: existing_created.unwrap_or(now),
            updated_at_ms: now,
        };
        if let Err(error) = self.store.upsert_notification_group(&group) {
            eprintln!(
                "lanx-server: failed to upsert notification group ({})",
                db_error_category(&error)
            );
            return self.api_error(500, "internal_error");
        }
        self.json_response(
            200,
            &NotificationGroupBody {
                ok: true,
                group: NotificationGroupView::from(group),
            },
        )
    }

    pub(super) fn admin_delete_notification_group(&self, raw_id: &str) -> HttpResponse {
        let Some(id) = decode_component(raw_id) else {
            return self.api_error(400, "bad_request");
        };
        match self.store.delete_notification_group(&id) {
            Ok(true) => self.json_response(200, &OkBody { ok: true }),
            Ok(false) => self.api_error(404, "not_found"),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to delete notification group ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }

    pub(super) fn admin_list_alert_rules(&self) -> HttpResponse {
        match self.store.list_alert_rules() {
            Ok(rules) => {
                let views: Vec<AlertRuleView> =
                    rules.into_iter().map(AlertRuleView::from).collect();
                self.json_response(
                    200,
                    &AlertRulesBody {
                        ok: true,
                        rules: views,
                    },
                )
            }
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list alert rules ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }

    pub(super) fn admin_upsert_alert_rule(&self, request: &HttpRequest) -> HttpResponse {
        let body = match self.parse_admin_body(request) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let Ok(input) = serde_json::from_value::<AlertRuleInput>(body) else {
            return self.api_error(400, "bad_request");
        };
        let name = input.name.trim().to_owned();
        if name.is_empty() || name.len() > 128 {
            return self.api_error(400, "bad_request");
        }
        let rule_type = input.rule_type.trim().to_owned();
        if !matches!(
            rule_type.as_str(),
            "agent_offline"
                | "cpu_usage"
                | "memory_usage"
                | "disk_usage"
                | "load_average"
                | "agent_sla"
                | "service_down"
                | "service_sla"
                | "service_packet_loss"
                | "egress_ip_change"
                | "composite"
        ) {
            return self.api_error(400, "bad_request");
        }
        let params_json = match input.params {
            serde_json::Value::String(s) => s,
            other => other.to_string(),
        };
        let now = (self.clock)();
        let id = input
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| {
                format!("rule_{}", random_hex(8).unwrap_or_else(|| now.to_string()))
            });
        let existing_created = self
            .store
            .list_alert_rules()
            .ok()
            .and_then(|list| list.into_iter().find(|r| r.id == id))
            .map(|r| r.created_at_ms);
        let rule = lanx_db::AlertRule {
            id,
            name,
            enabled: input.enabled.unwrap_or(true),
            rule_type,
            params_json,
            scope_groups: input.scope_groups.unwrap_or_default(),
            scope_agents: input.scope_agents.unwrap_or_default(),
            scope_services: input.scope_services.unwrap_or_default(),
            notification_group_id: input.notification_group_id,
            cooldown_seconds: input.cooldown_seconds.unwrap_or(300),
            notify_recovery: input.notify_recovery.unwrap_or(true),
            created_at_ms: existing_created.unwrap_or(now),
            updated_at_ms: now,
        };
        if let Err(error) = self.store.upsert_alert_rule(&rule) {
            eprintln!(
                "lanx-server: failed to upsert alert rule ({})",
                db_error_category(&error)
            );
            return self.api_error(500, "internal_error");
        }
        self.json_response(
            200,
            &AlertRuleBody {
                ok: true,
                rule: AlertRuleView::from(rule),
            },
        )
    }

    pub(super) fn admin_delete_alert_rule(&self, raw_id: &str) -> HttpResponse {
        let Some(id) = decode_component(raw_id) else {
            return self.api_error(400, "bad_request");
        };
        match self.store.delete_alert_rule(&id) {
            Ok(true) => {
                if let Err(error) = self.store.delete_alert_states_by_rule(&id) {
                    eprintln!(
                        "lanx-server: failed to delete alert states for rule ({})",
                        db_error_category(&error)
                    );
                }
                self.json_response(200, &OkBody { ok: true })
            }
            Ok(false) => self.api_error(404, "not_found"),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to delete alert rule ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }
}
