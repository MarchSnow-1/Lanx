// 公开与只读状态/历史/服务探测 API 处理函数
// Public and read-only status, history, and service probe API handlers
use super::*;

impl WebApp {
    pub(super) fn list_agents(&self) -> HttpResponse {
        let now = (self.clock)();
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
        let agents = match self.store.list_agents() {
            Ok(agents) => agents,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agents ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let offline_after_seconds = self.effective_offline_after_seconds();
        let offline_after_ms = offline_after_seconds.saturating_mul(1000);
        let show_version = self.show_version_enabled(true);
        let items: Vec<AgentView<'_>> = agents
            .iter()
            .map(|agent| {
                let online = now.saturating_sub(agent.last_seen_ms) <= offline_after_ms;
                let metadata = metadata.get(&agent.agent_id);
                AgentView {
                    agent_id: &agent.agent_id,
                    hostname: &agent.hostname,
                    os: &agent.os,
                    arch: &agent.arch,
                    agent_version: show_version.then_some(agent.agent_version.as_str()),
                    os_name: agent
                        .latest
                        .as_ref()
                        .and_then(|report| report.os_name.as_deref()),
                    os_version: agent
                        .latest
                        .as_ref()
                        .and_then(|report| report.os_version.as_deref()),
                    cpu_model: agent
                        .latest
                        .as_ref()
                        .and_then(|report| report.cpu_model.as_deref()),
                    region: metadata
                        .and_then(|entry| entry.region.as_deref())
                        .or_else(|| {
                            agent
                                .latest
                                .as_ref()
                                .and_then(|report| report.region.as_deref())
                        }),
                    public_ip: agent
                        .latest
                        .as_ref()
                        .and_then(|report| report.public_ip.as_deref()),
                    last_seen_ms: agent.last_seen_ms,
                    online,
                    display_name: metadata.and_then(|entry| entry.display_name.as_deref()),
                    tags: metadata.map(|entry| entry.tags.as_slice()).unwrap_or(&[]),
                    group_name: metadata.and_then(|entry| entry.group_name.as_deref()),
                    display_index: metadata.map(|entry| entry.display_index).unwrap_or(0),
                    hide_for_guest: metadata.map(|entry| entry.hide_for_guest).unwrap_or(false),
                    note: metadata.and_then(|entry| entry.note.as_deref()),
                    public_note: metadata.and_then(|entry| entry.public_note.as_deref()),
                    latest: &agent.latest,
                }
            })
            .collect();
        self.json_response(
            200,
            &AgentsBody {
                ok: true,
                server_time_ms: now,
                offline_after_seconds,
                agents: items,
            },
        )
    }

    pub(super) fn public_agents(&self) -> HttpResponse {
        let now = (self.clock)();
        if let Some(cached_body) = self
            .public_agents_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .filter(|cached| now < cached.expires_ms)
            .map(|cached| cached.body.clone())
        {
            return self.finish_json(200, cached_body);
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
        let agents = match self.store.list_agents() {
            Ok(agents) => agents,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agents ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let offline_after_seconds = self.effective_offline_after_seconds();
        let offline_after_ms = offline_after_seconds.saturating_mul(1000);
        let show_version = self.show_version_enabled(false);
        let items: Vec<PublicAgentView<'_>> = agents
            .iter()
            .filter(|agent| {
                !metadata
                    .get(&agent.agent_id)
                    .is_some_and(|entry| entry.hide_for_guest)
            })
            .map(|agent| {
                let online = now.saturating_sub(agent.last_seen_ms) <= offline_after_ms;
                public_agent_view(agent, online, metadata.get(&agent.agent_id), show_version)
            })
            .collect();
        let body = PublicAgentsBody {
            ok: true,
            server_time_ms: now,
            offline_after_seconds,
            agents: items,
        };
        let Some(encoded) = serialize_limited(&body, self.json_limit) else {
            return self.api_error(503, "internal_error");
        };
        *self
            .public_agents_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(PublicAgentsCache {
            expires_ms: now.saturating_add(PUBLIC_AGENTS_CACHE_TTL_MS),
            body: encoded.clone(),
        });
        self.finish_json(200, encoded)
    }

    pub(super) fn handle_public_agent_subpath(&self, request: &HttpRequest) -> HttpResponse {
        let rest = request
            .path
            .strip_prefix("/api/v1/public/agents/")
            .unwrap_or_default();
        let mut parts = rest.split('/');
        let shape = (parts.next(), parts.next(), parts.next());
        let (Some(raw_agent_id), resource, None) = shape else {
            return self.api_error(404, "not_found");
        };
        let Some(agent_id) = decode_component(raw_agent_id) else {
            return self.api_error(400, "bad_request");
        };
        if !is_valid_agent_id(&agent_id) {
            return self.api_error(400, "bad_request");
        }
        match resource {
            None
            | Some("history")
            | Some("online-history")
            | Some("traffic")
            | Some("service-series") => {
                if request.method != "GET" {
                    return self.api_error(405, "method_not_allowed");
                }
            }
            _ => return self.api_error(404, "not_found"),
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
        let entry = metadata.get(&agent_id);
        if entry.is_some_and(|metadata| metadata.hide_for_guest) {
            return self.api_error(404, "not_found");
        }
        let agent = match self.store.find_agent(&agent_id) {
            Ok(agent) => agent,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to find an agent ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let Some(agent) = agent else {
            return self.api_error(404, "not_found");
        };
        match resource {
            None => self.public_agent_detail(&agent, entry),
            Some("history") => {
                let Some(limit) = parse_history_limit(request.query.as_deref()) else {
                    return self.api_error(400, "bad_request");
                };
                match self
                    .store
                    .report_history_bounded(&agent_id, limit, MAX_PUBLIC_HISTORY_BYTES)
                {
                    Ok(history) => {
                        self.history_response(&agent_id, &history, self.show_version_enabled(false))
                    }
                    Err(error) => {
                        eprintln!(
                            "lanx-server: failed to read report history ({})",
                            db_error_category(&error)
                        );
                        self.api_error(500, "internal_error")
                    }
                }
            }
            Some("online-history") => self.online_history(request, &agent_id, false),
            Some("traffic") => self.traffic_for_agent(request, &agent_id),
            Some("service-series") => self.service_series(&agent_id),
            _ => self.api_error(404, "not_found"),
        }
    }

    pub(super) fn public_agent_detail(
        &self,
        agent: &AgentSummary,
        metadata: Option<&AgentMetadata>,
    ) -> HttpResponse {
        let now = (self.clock)();
        let offline_after_seconds = self.effective_offline_after_seconds();
        let offline_after_ms = offline_after_seconds.saturating_mul(1000);
        let online = now.saturating_sub(agent.last_seen_ms) <= offline_after_ms;
        let summary = public_agent_view(agent, online, metadata, self.show_version_enabled(false));
        let latest = agent.latest.as_ref().map(|report| PublicLatest {
            timestamp_ms: report.timestamp_ms,
            metrics: &report.metrics,
        });
        self.json_response(
            200,
            &PublicAgentDetailBody {
                ok: true,
                server_time_ms: now,
                offline_after_seconds,
                agent: PublicAgentDetail { summary, latest },
            },
        )
    }

    pub(super) fn online_history(
        &self,
        request: &HttpRequest,
        agent_id: &str,
        authenticated: bool,
    ) -> HttpResponse {
        let Some(days) = parse_days_param(request.query.as_deref(), 7, self.online_retention_days)
        else {
            return self.api_error(400, "bad_request");
        };
        let now = (self.clock)();
        let window_ms = days.saturating_mul(MILLIS_PER_DAY);
        let window_start_ms = now.saturating_sub(window_ms);
        let offline_after_ms = self.effective_offline_after_seconds().saturating_mul(1000);
        let data =
            match self
                .store
                .online_history(agent_id, window_start_ms, now, now, offline_after_ms)
            {
                Ok(data) => data,
                Err(error) => {
                    eprintln!(
                        "lanx-server: failed to read online history ({})",
                        db_error_category(&error)
                    );
                    return self.api_error(500, "internal_error");
                }
            };
        let first_seen_ms = match self.store.find_agent(agent_id) {
            Ok(agent) => agent.map(|summary| summary.first_seen_ms),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read agent summary ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let show_online_periods = self
            .store
            .setting("show_online_periods")
            .ok()
            .flatten()
            .is_some_and(|raw| raw == "true");
        let periods_visible = authenticated && show_online_periods;
        let total_online_ms = data
            .daily
            .iter()
            .fold(0u64, |sum, day| sum.saturating_add(day.online_ms));
        let currently_online = data.periods.iter().any(|period| period.ongoing);
        // 以首次有效上报与最早会话起点的较早值作为观测起点，避免把创建前的无数据期计入离线与 SLA 分母
        // Anchor the observation window at the earlier of first_seen_ms and the earliest session so pre-creation time is not counted as offline or in the SLA denominator
        let earliest_period_start = data.periods.first().map(|period| period.start_ms);
        let raw_start = match (first_seen_ms, earliest_period_start) {
            (Some(first), Some(earliest)) => Some(first.min(earliest)),
            (Some(first), None) => Some(first),
            (None, Some(earliest)) => Some(earliest),
            (None, None) => None,
        };
        let observed_start_ms = raw_start.map(|start| start.max(window_start_ms));
        let raw_no_data_periods = match observed_start_ms {
            Some(start) if now > start => match self.store.list_server_downtime_periods(start, now)
            {
                Ok(list) => list,
                Err(error) => {
                    eprintln!(
                        "lanx-server: failed to read server downtime periods ({})",
                        db_error_category(&error)
                    );
                    Vec::new()
                }
            },
            _ => Vec::new(),
        };
        let total_no_data_ms = raw_no_data_periods.iter().fold(0u64, |sum, (start, end)| {
            sum.saturating_add(end.saturating_sub(*start))
        });
        let (total_offline_ms, sla_percent) = match observed_start_ms {
            Some(start) if now > start => {
                let observed_ms = now.saturating_sub(start);
                let effective_observed_ms = observed_ms.saturating_sub(total_no_data_ms);
                if effective_observed_ms > 0 {
                    let online_capped = total_online_ms.min(effective_observed_ms);
                    let offline_ms = effective_observed_ms.saturating_sub(online_capped);
                    let sla = (online_capped as f64 / effective_observed_ms as f64 * 100.0)
                        .clamp(0.0, 100.0);
                    (offline_ms, Some(sla))
                } else {
                    (0, None)
                }
            }
            _ => (0, None),
        };
        let periods: Vec<OnlinePeriodView> = if periods_visible {
            data.periods
                .iter()
                .map(|period| OnlinePeriodView {
                    start_ms: period.start_ms,
                    end_ms: period.end_ms,
                    ongoing: period.ongoing,
                })
                .collect()
        } else {
            Vec::new()
        };
        let no_data_periods: Vec<OnlinePeriodView> = if periods_visible {
            raw_no_data_periods
                .iter()
                .map(|(start_ms, end_ms)| OnlinePeriodView {
                    start_ms: *start_ms,
                    end_ms: *end_ms,
                    ongoing: false,
                })
                .collect()
        } else {
            Vec::new()
        };
        let daily: Vec<OnlineDayView> = data
            .daily
            .iter()
            .map(|day| OnlineDayView {
                day: day.day.clone(),
                online_ms: day.online_ms,
            })
            .collect();
        self.json_response(
            200,
            &OnlineHistoryBody {
                ok: true,
                agent_id,
                days,
                max_days: self.online_retention_days,
                timezone: "UTC",
                window_start_ms,
                window_end_ms: now,
                observed_start_ms,
                total_online_ms,
                total_offline_ms,
                total_no_data_ms,
                sla_percent,
                currently_online,
                periods_visible,
                periods,
                no_data_periods,
                daily,
            },
        )
    }

    pub(super) fn public_services(&self) -> HttpResponse {
        self.services_status(false, true)
    }

    pub(super) fn private_services(&self) -> HttpResponse {
        self.services_status(true, false)
    }

    pub(super) fn services_status(
        &self,
        include_hidden_agents: bool,
        use_cache: bool,
    ) -> HttpResponse {
        let now = (self.clock)();
        // 短 TTL 缓存吸收公开轮询；服务目标 CRUD 主动失效，报告更新最多滞后一个 TTL
        // A short TTL cache absorbs public polling; service target CRUD invalidates it and report updates lag by at most one TTL
        if use_cache {
            let cache = self
                .public_services_cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(cache) = cache.as_ref()
                && now < cache.expires_ms
            {
                return self.json_response(
                    200,
                    &PublicServicesBody {
                        ok: true,
                        server_time_ms: now,
                        revision: cache.revision,
                        services: cache.services.clone(),
                    },
                );
            }
        }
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
        let today = utc_day(now);
        let Some(start_day) = shift_day(&today, -(SERVICE_SUMMARY_DAYS as i64 - 1)) else {
            return self.api_error(500, "internal_error");
        };
        let Some(start_days) = parse_day(&start_day) else {
            return self.api_error(500, "internal_error");
        };
        let since_ms = u64::try_from(start_days)
            .unwrap_or(0)
            .saturating_mul(MILLIS_PER_DAY);
        let rows = match self
            .store
            .service_results_since(since_ms, MAX_SERVICE_RESULT_ROWS)
        {
            Ok(rows) => rows,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read service results ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };

        let targets_by_id: HashMap<&str, &ServiceTarget> = targets
            .iter()
            .map(|target| (target.id.as_str(), target))
            .collect();
        let mut aggregates: HashMap<String, ServiceAggregate> = HashMap::new();
        for row in rows {
            if !include_hidden_agents
                && metadata
                    .get(&row.agent_id)
                    .is_some_and(|entry| entry.hide_for_guest)
            {
                continue;
            }
            let Some(target) = targets_by_id.get(row.service_id.as_str()) else {
                continue;
            };
            let group = metadata
                .get(&row.agent_id)
                .and_then(|entry| entry.group_name.as_deref());
            if !service_applies(target, &row.agent_id, group) {
                continue;
            }
            let aggregate = aggregates.entry(row.service_id.clone()).or_default();
            aggregate
                .latest
                .entry(row.agent_id.clone())
                .or_insert(LatestServiceView {
                    agent_id: row.agent_id.clone(),
                    ok: row.ok,
                    latency_ms: row.latency_ms,
                    checked_ms: row.checked_ms,
                });
            let day = utc_day(row.checked_ms);
            if day >= start_day && day <= today {
                let entry = aggregate.days.entry(day.clone()).or_default();
                if row.ok {
                    entry.up = entry.up.saturating_add(1);
                } else {
                    entry.down = entry.down.saturating_add(1);
                }
                if let Some(latency) = row.latency_ms {
                    entry.latency_sum = entry.latency_sum.saturating_add(latency);
                    entry.latency_count = entry.latency_count.saturating_add(1);
                }
                if row.ok {
                    aggregate.up = aggregate.up.saturating_add(1);
                } else {
                    aggregate.down = aggregate.down.saturating_add(1);
                }
            }
        }

        let services: Vec<ServiceStatusView> = targets
            .iter()
            .map(|target| {
                let aggregate = aggregates.get(&target.id);
                let latest = aggregate
                    .map(|entry| entry.latest.values().cloned().collect())
                    .unwrap_or_default();
                let daily = (0..SERVICE_SUMMARY_DAYS)
                    .map(|offset| {
                        let day = format_day(start_days + i64::try_from(offset).unwrap_or(0));
                        let entry = aggregate.and_then(|entry| entry.days.get(&day));
                        ServiceDayView {
                            day,
                            up: entry.map(|entry| entry.up).unwrap_or(0),
                            down: entry.map(|entry| entry.down).unwrap_or(0),
                            avg_latency_ms: entry
                                .map(|entry| {
                                    entry
                                        .latency_sum
                                        .checked_div(entry.latency_count)
                                        .unwrap_or(0)
                                })
                                .unwrap_or(0),
                        }
                    })
                    .collect();
                let (up, down) = aggregate
                    .map(|entry| (entry.up, entry.down))
                    .unwrap_or((0, 0));
                let total = up.saturating_add(down);
                let uptime_percent_30d = if total == 0 {
                    0.0
                } else {
                    up as f64 / total as f64 * 100.0
                };
                ServiceStatusView {
                    id: target.id.clone(),
                    name: target.name.clone(),
                    kind: target.kind.clone(),
                    enabled: target.enabled,
                    latest,
                    daily,
                    uptime_percent_30d,
                }
            })
            .collect();
        if use_cache {
            let mut cache = self
                .public_services_cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *cache = Some(PublicServicesCache {
                expires_ms: now.saturating_add(PUBLIC_SERVICES_CACHE_TTL_MS),
                revision,
                services: services.clone(),
            });
        }
        self.json_response(
            200,
            &PublicServicesBody {
                ok: true,
                server_time_ms: now,
                revision,
                services,
            },
        )
    }

    pub(super) fn service_series(&self, agent_id: &str) -> HttpResponse {
        let now = (self.clock)();
        let since_ms = now.saturating_sub(SERVICE_SERIES_WINDOW_MS);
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
        let buckets = match self.store.service_result_buckets_for_agent(
            agent_id,
            since_ms,
            SERVICE_SERIES_BUCKET_MS,
        ) {
            Ok(buckets) => buckets,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read service series ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let targets_by_id: HashMap<&str, &ServiceTarget> = targets
            .iter()
            .map(|target| (target.id.as_str(), target))
            .collect();
        let group_name = metadata
            .get(agent_id)
            .and_then(|entry| entry.group_name.as_deref());
        let mut points_by_service: HashMap<String, Vec<ServiceSeriesPointView>> = HashMap::new();
        for bucket in buckets {
            let Some(target) = targets_by_id.get(bucket.service_id.as_str()) else {
                continue;
            };
            if !target.enabled || !service_applies(target, agent_id, group_name) {
                continue;
            }
            let total = bucket.up.saturating_add(bucket.down);
            let avg_delay = if bucket.latency_count == 0 {
                None
            } else {
                Some(bucket.latency_sum as f64 / bucket.latency_count as f64)
            };
            let failure_rate = if total == 0 {
                None
            } else {
                Some(bucket.down as f64 / total as f64 * 100.0)
            };
            points_by_service
                .entry(target.id.clone())
                .or_default()
                .push(ServiceSeriesPointView {
                    created_at: bucket.bucket_ms,
                    avg_delay,
                    failure_rate,
                });
        }
        let services: Vec<ServiceSeriesView> = targets
            .iter()
            .filter_map(|target| {
                if !target.enabled || !service_applies(target, agent_id, group_name) {
                    return None;
                }
                let mut points = points_by_service.remove(&target.id).unwrap_or_default();
                if points.is_empty() {
                    return None;
                }
                points.sort_by_key(|point| point.created_at);
                Some(ServiceSeriesView {
                    id: target.id.clone(),
                    name: target.name.clone(),
                    kind: target.kind.clone(),
                    points,
                })
            })
            .collect();
        self.json_response(
            200,
            &AgentServiceSeriesBody {
                ok: true,
                server_time_ms: now,
                agent_id: agent_id.to_owned(),
                bucket_ms: SERVICE_SERIES_BUCKET_MS,
                range_ms: SERVICE_SERIES_WINDOW_MS,
                services,
            },
        )
    }

    pub(super) fn public_config(&self, request: &HttpRequest) -> HttpResponse {
        let authenticated = self.authenticate(request).is_some();
        match self.store.all_settings() {
            Ok(raw) => {
                let mut config = decode_settings(&raw, false);
                // 仅在对应身份（游客/登录态）的版本显示开关开启时下发服务端版本，关闭时字段整体省略
                // Send server_version only when the version switch for the caller's auth state is enabled; omit otherwise
                if show_version_setting(&raw, authenticated) {
                    config.insert(
                        "server_version".to_owned(),
                        serde_json::Value::String(lanx_proto::version().to_owned()),
                    );
                }
                self.json_response(200, &PublicConfigBody { ok: true, config })
            }
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read settings ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }

    pub(super) fn history(&self, request: &HttpRequest, raw_agent_id: &str) -> HttpResponse {
        let Some(agent_id) = decode_component(raw_agent_id) else {
            return self.api_error(400, "bad_request");
        };
        if !is_valid_agent_id(&agent_id) {
            return self.api_error(400, "bad_request");
        }
        let Some(limit) = parse_history_limit(request.query.as_deref()) else {
            return self.api_error(400, "bad_request");
        };
        let history = match self
            .store
            .report_history_bounded(&agent_id, limit, MAX_API_JSON_BYTES)
        {
            Ok(history) => history,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read report history ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        if history.is_empty() {
            let exists = match self.store.find_agent(&agent_id) {
                Ok(agent) => agent.is_some(),
                Err(error) => {
                    eprintln!(
                        "lanx-server: failed to find an agent ({})",
                        db_error_category(&error)
                    );
                    return self.api_error(500, "internal_error");
                }
            };
            if !exists {
                return self.api_error(404, "not_found");
            }
        }
        self.history_response(&agent_id, &history, self.show_version_enabled(true))
    }
}
