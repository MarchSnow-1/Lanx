// 后台系统设置读取、更新与服务端重启接口
// Admin settings read, update, and server restart handlers
use super::*;

impl WebApp {
    pub(super) fn admin_settings(&self) -> HttpResponse {
        match self.store.all_settings() {
            Ok(raw) => {
                let mut settings = decode_settings(&raw, true);
                settings.insert(
                    "offline_missed_reports".to_owned(),
                    serde_json::Value::from(self.effective_offline_missed_reports()),
                );
                settings.insert(
                    "offline_after_seconds".to_owned(),
                    serde_json::Value::from(self.effective_offline_after_seconds()),
                );
                let default_web = self.default_web_listen.read().ok().and_then(|guard| *guard);
                let default_web_tls_cert = self
                    .default_web_tls_cert
                    .read()
                    .ok()
                    .and_then(|guard| guard.clone())
                    .unwrap_or_default();
                let default_web_tls_key = self
                    .default_web_tls_key
                    .read()
                    .ok()
                    .and_then(|guard| guard.clone())
                    .unwrap_or_default();
                let default_report = self
                    .default_report_listen
                    .read()
                    .ok()
                    .map(|guard| *guard)
                    .unwrap_or_default();
                for (key, default_addr) in [
                    ("web_listen", default_web),
                    ("http_listen", default_report.http),
                    ("ws_listen", default_report.ws),
                    ("tcp_listen", default_report.tcp),
                ] {
                    settings.entry(key.to_owned()).or_insert_with(|| {
                        serde_json::Value::String(
                            default_addr
                                .map(|addr| addr.to_string())
                                .unwrap_or_default(),
                        )
                    });
                }
                settings
                    .entry("web_tls_cert".to_owned())
                    .or_insert_with(|| serde_json::Value::String(default_web_tls_cert));
                settings
                    .entry("web_tls_key".to_owned())
                    .or_insert_with(|| serde_json::Value::String(default_web_tls_key));
                for key in ["http_tls_cert", "http_tls_key", "ws_tls_cert", "ws_tls_key"] {
                    settings
                        .entry(key.to_owned())
                        .or_insert_with(|| serde_json::Value::String(String::new()));
                }
                settings
                    .entry("tls_reload_interval_seconds".to_owned())
                    .or_insert_with(|| {
                        serde_json::Value::from(DEFAULT_TLS_RELOAD_INTERVAL_SECONDS)
                    });
                self.json_response(200, &SettingsBody { ok: true, settings })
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

    pub(super) fn admin_update_settings(&self, request: &HttpRequest) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(body) = serde_json::from_value::<SettingsUpdateBody>(value) else {
            return self.api_error(400, "bad_request");
        };
        let mut encoded = BTreeMap::new();
        for (key, value) in &body.settings {
            let Some(stored) = encode_setting(key, value) else {
                return self.api_error(400, "bad_request");
            };
            encoded.insert(key.clone(), stored);
        }
        if !encoded.is_empty() {
            let current_for_tls = if encoded.contains_key("web_tls_cert")
                || encoded.contains_key("web_tls_key")
                || encoded.contains_key("http_tls_cert")
                || encoded.contains_key("http_tls_key")
                || encoded.contains_key("ws_tls_cert")
                || encoded.contains_key("ws_tls_key")
                || encoded.contains_key("tls_reload_interval_seconds")
            {
                match self.store.all_settings() {
                    Ok(settings) => settings,
                    Err(error) => {
                        eprintln!(
                            "lanx-server: failed to read settings for TLS validation ({})",
                            db_error_category(&error)
                        );
                        return self.api_error(500, "internal_error");
                    }
                }
            } else {
                BTreeMap::new()
            };
            for (cert_key, key_key, err_code) in [
                ("web_tls_cert", "web_tls_key", "web_tls_pair_required"),
                ("http_tls_cert", "http_tls_key", "http_tls_pair_required"),
                ("ws_tls_cert", "ws_tls_key", "ws_tls_pair_required"),
            ] {
                if encoded.contains_key(cert_key) || encoded.contains_key(key_key) {
                    let resolve_tls = |key: &str| {
                        encoded
                            .get(key)
                            .or_else(|| current_for_tls.get(key))
                            .map(|raw| raw.trim())
                            .unwrap_or("")
                    };
                    let cert_empty = resolve_tls(cert_key).is_empty();
                    let key_empty = resolve_tls(key_key).is_empty();
                    if cert_empty != key_empty {
                        return self.api_error(400, err_code);
                    }
                }
            }
            let report_listen_changed = encoded.contains_key("http_listen")
                || encoded.contains_key("ws_listen")
                || encoded.contains_key("tcp_listen")
                || encoded.contains_key("http_tls_cert")
                || encoded.contains_key("http_tls_key")
                || encoded.contains_key("ws_tls_cert")
                || encoded.contains_key("ws_tls_key")
                || encoded.contains_key("tls_reload_interval_seconds");
            if report_listen_changed {
                let reloader = self
                    .reload_report_listeners
                    .read()
                    .ok()
                    .and_then(|guard| guard.clone());
                if let Some(reloader) = reloader {
                    let current = match self.store.all_settings() {
                        Ok(settings) => settings,
                        Err(error) => {
                            eprintln!(
                                "lanx-server: failed to read settings for listener reload ({})",
                                db_error_category(&error)
                            );
                            return self.api_error(500, "internal_error");
                        }
                    };
                    let defaults = self
                        .default_report_listen
                        .read()
                        .ok()
                        .map(|guard| *guard)
                        .unwrap_or_default();
                    let resolve = |key: &str, fallback: Option<std::net::SocketAddr>| {
                        if let Some(raw) = encoded.get(key) {
                            parse_setting_socket_addr(raw)
                        } else if let Some(raw) = current.get(key) {
                            parse_setting_socket_addr(raw)
                        } else {
                            fallback
                        }
                    };
                    let resolve_opt_path = |key: &str| {
                        let raw = encoded
                            .get(key)
                            .or_else(|| current.get(key))
                            .map(|v| v.trim())
                            .unwrap_or("");
                        if raw.is_empty() {
                            None
                        } else {
                            Some(raw.to_owned())
                        }
                    };
                    let reload_interval_seconds = encoded
                        .get("tls_reload_interval_seconds")
                        .or_else(|| current.get("tls_reload_interval_seconds"))
                        .and_then(|raw| raw.parse::<u64>().ok())
                        .filter(|secs| (10..=86_400).contains(secs))
                        .unwrap_or(DEFAULT_TLS_RELOAD_INTERVAL_SECONDS);
                    let target = ReportListenAddrs {
                        http: resolve("http_listen", defaults.http),
                        ws: resolve("ws_listen", defaults.ws),
                        tcp: resolve("tcp_listen", defaults.tcp),
                    };
                    let tls_config = ReportTlsConfig {
                        http_cert: resolve_opt_path("http_tls_cert"),
                        http_key: resolve_opt_path("http_tls_key"),
                        ws_cert: resolve_opt_path("ws_tls_cert"),
                        ws_key: resolve_opt_path("ws_tls_key"),
                        reload_interval_seconds,
                    };
                    if let Err(code) = reloader(target, tls_config) {
                        return self.api_error(400, code);
                    }
                }
            }
            let now = (self.clock)();
            if let Err(error) = self.store.set_settings(&encoded, now) {
                eprintln!(
                    "lanx-server: failed to store settings ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
            if let Some(missed) = encoded
                .get("offline_missed_reports")
                .and_then(|value| value.parse::<u64>().ok())
                .filter(|count| {
                    (crate::scheduler::MIN_OFFLINE_MISSED_REPORTS
                        ..=crate::scheduler::MAX_OFFLINE_MISSED_REPORTS)
                        .contains(count)
                })
            {
                self.offline_missed_reports.store(missed, Ordering::Relaxed);
                let interval = self.effective_interval_seconds.load(Ordering::Relaxed);
                let window = crate::scheduler::offline_window_seconds(interval, missed);
                self.offline_after_seconds.store(window, Ordering::Relaxed);
            } else if let Some(seconds) = encoded
                .get("offline_after_seconds")
                .and_then(|value| value.parse::<u64>().ok())
                .filter(|seconds| (5..=3600).contains(seconds))
            {
                self.offline_after_seconds.store(seconds, Ordering::Relaxed);
            }
        }
        self.admin_settings()
    }

    pub(super) fn admin_restart_server(&self) -> HttpResponse {
        let callback = self
            .restart_server
            .read()
            .ok()
            .and_then(|guard| guard.clone());
        let Some(callback) = callback else {
            return self.api_error(503, "restart_unavailable");
        };
        callback();
        self.json_response(200, &OkBody { ok: true })
    }
}
