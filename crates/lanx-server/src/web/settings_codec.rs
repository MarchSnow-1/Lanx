// 系统设置编解码、类型分类与安全校验
// System settings encoding, decoding, kind classification, and safety validation
use super::*;

pub(super) enum SettingKind {
    Bool,
    Interval,
    OfflineAfter,
    OfflineMissedReports,
    TlsReloadInterval,
    Locale,
    Links,
    LogoUrl,
    ReportUrl,
    ReportChannels,
    SocketAddr,
    FilePath,
    CustomCode,
    Text(usize),
    Color,
    FontFamily,
    SizeUnit,
    SpeedUnit,
}

pub(super) fn setting_kind(key: &str) -> Option<SettingKind> {
    match key {
        "site_title" => Some(SettingKind::Text(128)),
        "site_description" => Some(SettingKind::Text(256)),
        "logo_url" => Some(SettingKind::LogoUrl),
        "links" => Some(SettingKind::Links),
        "default_locale" => Some(SettingKind::Locale),
        "show_flag"
        | "disable_cartoon"
        | "reduce_motion"
        | "show_tag"
        | "show_tag_count"
        | "show_net_transfer"
        | "force_use_svg_flag"
        | "fixed_top_server_name"
        | "disable_index"
        | "show_ip_info"
        | "show_server_detail_summary"
        | "show_online_periods"
        | "show_version"
        | "show_version_guest"
        | "show_version_auth" => Some(SettingKind::Bool),
        "fetch_interval_ms" => Some(SettingKind::Interval),
        "offline_after_seconds" => Some(SettingKind::OfflineAfter),
        "offline_missed_reports" => Some(SettingKind::OfflineMissedReports),
        "tls_reload_interval_seconds" => Some(SettingKind::TlsReloadInterval),
        "font_family" => Some(SettingKind::FontFamily),
        "theme_color" => Some(SettingKind::Color),
        "size_unit" => Some(SettingKind::SizeUnit),
        "speed_unit" => Some(SettingKind::SpeedUnit),
        "report_http_url" | "report_ws_url" | "report_tcp_url" => Some(SettingKind::ReportUrl),
        "report_channels" => Some(SettingKind::ReportChannels),
        "web_listen" | "http_listen" | "ws_listen" | "tcp_listen" => Some(SettingKind::SocketAddr),
        "web_tls_cert" | "web_tls_key" | "http_tls_cert" | "http_tls_key" | "ws_tls_cert"
        | "ws_tls_key" => Some(SettingKind::FilePath),
        "custom_css" | "custom_html" => Some(SettingKind::CustomCode),
        _ => None,
    }
}

pub(super) fn is_valid_report_url(url: &str) -> bool {
    is_safe_admin_text(url, 256, false)
        && ["http://", "https://", "ws://", "wss://", "tcp://"]
            .iter()
            .any(|scheme| is_safe_http_url(url, scheme))
}

pub(super) fn parse_setting_socket_addr(raw: &str) -> Option<std::net::SocketAddr> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        trimmed.parse::<std::net::SocketAddr>().ok()
    }
}

pub(super) fn encode_setting(key: &str, value: &serde_json::Value) -> Option<String> {
    match setting_kind(key)? {
        SettingKind::Bool => value.as_bool().map(|flag| flag.to_string()),
        SettingKind::Interval => value
            .as_u64()
            .filter(|interval| (1000..=60_000).contains(interval))
            .map(|interval| interval.to_string()),
        SettingKind::OfflineAfter => value
            .as_u64()
            .filter(|seconds| (5..=3600).contains(seconds))
            .map(|seconds| seconds.to_string()),
        SettingKind::OfflineMissedReports => value
            .as_u64()
            .filter(|count| {
                (crate::scheduler::MIN_OFFLINE_MISSED_REPORTS
                    ..=crate::scheduler::MAX_OFFLINE_MISSED_REPORTS)
                    .contains(count)
            })
            .map(|count| count.to_string()),
        SettingKind::TlsReloadInterval => value
            .as_u64()
            .filter(|seconds| (10..=86_400).contains(seconds))
            .map(|seconds| seconds.to_string()),
        SettingKind::Locale => value
            .as_str()
            .filter(|locale| matches!(*locale, "zh-Hans" | "zh-Hant" | "en-US" | "ja-JP"))
            .map(str::to_owned),
        SettingKind::Links => {
            let links = value.as_array()?;
            if links.len() > MAX_LINKS {
                return None;
            }
            let mut normalized = Vec::with_capacity(links.len());
            for link in links {
                let object = link.as_object()?;
                if object.len() != 2 {
                    return None;
                }
                let name = object.get("name")?.as_str()?;
                let url = object.get("url")?.as_str()?;
                if !is_safe_admin_text(name, 64, false) || !is_safe_admin_text(url, 512, false) {
                    return None;
                }
                if !is_safe_http_url(url, "http://") && !is_safe_http_url(url, "https://") {
                    return None;
                }
                normalized.push(serde_json::json!({ "name": name, "url": url }));
            }
            serde_json::to_string(&normalized).ok()
        }
        SettingKind::LogoUrl => value
            .as_str()
            .filter(|url| is_safe_logo_url(url))
            .map(str::to_owned),
        SettingKind::ReportUrl => value
            .as_str()
            .filter(|url| url.is_empty() || is_valid_report_url(url))
            .map(str::to_owned),
        SettingKind::ReportChannels => {
            let channels = value.as_array()?;
            if channels.len() > MAX_REPORT_CHANNELS {
                return None;
            }
            let mut normalized = Vec::with_capacity(channels.len());
            for entry in channels {
                let url = entry.as_str()?.trim();
                if !is_valid_report_url(url) {
                    return None;
                }
                normalized.push(serde_json::Value::String(url.to_owned()));
            }
            serde_json::to_string(&normalized).ok()
        }
        SettingKind::SocketAddr => value
            .as_str()
            .map(str::trim)
            .filter(|raw| raw.is_empty() || raw.parse::<std::net::SocketAddr>().is_ok())
            .map(str::to_owned),
        SettingKind::FilePath => value
            .as_str()
            .map(str::trim)
            .filter(|raw| raw.is_empty() || is_safe_admin_text(raw, 1024, false))
            .map(str::to_owned),
        SettingKind::CustomCode => value
            .as_str()
            .filter(|raw| raw.len() <= 16_384 && is_safe_custom_code(raw))
            .map(str::to_owned),
        SettingKind::Text(max_len) => value
            .as_str()
            .filter(|text| is_safe_admin_text(text, max_len, true))
            .map(str::to_owned),
        SettingKind::Color => value
            .as_str()
            .filter(|color| color.is_empty() || is_hex_color(color))
            .map(str::to_ascii_lowercase),
        SettingKind::FontFamily => value
            .as_str()
            .filter(|family| family.is_empty() || is_safe_font_family(family))
            .map(str::to_owned),
        SettingKind::SizeUnit => value
            .as_str()
            .filter(|unit| matches!(*unit, "binary" | "decimal"))
            .map(str::to_owned),
        SettingKind::SpeedUnit => value
            .as_str()
            .filter(|unit| matches!(*unit, "bytes" | "bits"))
            .map(str::to_owned),
    }
}

pub(super) fn decode_settings(
    raw: &BTreeMap<String, String>,
    include_admin_only: bool,
) -> serde_json::Map<String, serde_json::Value> {
    let mut decoded = serde_json::Map::new();
    for (key, stored) in raw {
        let Some(kind) = setting_kind(key) else {
            continue;
        };
        if !include_admin_only
            && matches!(
                kind,
                SettingKind::ReportUrl
                    | SettingKind::ReportChannels
                    | SettingKind::OfflineAfter
                    | SettingKind::TlsReloadInterval
                    | SettingKind::SocketAddr
                    | SettingKind::FilePath
            )
        {
            continue;
        }
        let value = match kind {
            SettingKind::Bool => stored.parse::<bool>().ok().map(serde_json::Value::Bool),
            SettingKind::Interval => stored
                .parse::<u64>()
                .ok()
                .filter(|interval| (1000..=60_000).contains(interval))
                .map(serde_json::Value::from),
            SettingKind::OfflineAfter => stored
                .parse::<u64>()
                .ok()
                .filter(|seconds| (5..=3600).contains(seconds))
                .map(serde_json::Value::from),
            SettingKind::OfflineMissedReports => stored
                .parse::<u64>()
                .ok()
                .filter(|count| {
                    (crate::scheduler::MIN_OFFLINE_MISSED_REPORTS
                        ..=crate::scheduler::MAX_OFFLINE_MISSED_REPORTS)
                        .contains(count)
                })
                .map(serde_json::Value::from),
            SettingKind::TlsReloadInterval => stored
                .parse::<u64>()
                .ok()
                .filter(|seconds| (10..=86_400).contains(seconds))
                .map(serde_json::Value::from),
            SettingKind::Locale
            | SettingKind::Text(_)
            | SettingKind::Color
            | SettingKind::FontFamily
            | SettingKind::LogoUrl
            | SettingKind::ReportUrl
            | SettingKind::SocketAddr
            | SettingKind::FilePath
            | SettingKind::CustomCode
            | SettingKind::SizeUnit
            | SettingKind::SpeedUnit => Some(serde_json::Value::String(stored.clone())),
            SettingKind::Links | SettingKind::ReportChannels => {
                serde_json::from_str::<serde_json::Value>(stored)
                    .ok()
                    .filter(serde_json::Value::is_array)
            }
        };
        if let Some(value) = value {
            decoded.insert(key.clone(), value);
        }
    }
    // 未显式配置时默认关闭看板娘
    // Default disable_cartoon to true when not explicitly configured
    decoded
        .entry("disable_cartoon".to_owned())
        .or_insert(serde_json::Value::Bool(true));
    decoded
        .entry("show_online_periods".to_owned())
        .or_insert(serde_json::Value::Bool(false));
    decoded
        .entry("show_version".to_owned())
        .or_insert(serde_json::Value::Bool(true));
    let legacy_show_version = decoded
        .get("show_version")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    decoded
        .entry("show_version_guest".to_owned())
        .or_insert(serde_json::Value::Bool(legacy_show_version));
    decoded
        .entry("show_version_auth".to_owned())
        .or_insert(serde_json::Value::Bool(legacy_show_version));
    decoded
}

// 判断指定身份（游客/登录态）的版本显示开关是否开启，未单独配置时回落到旧版 show_version
// Decide whether version display is enabled for guest or signed-in callers, falling back to legacy show_version
pub(super) fn show_version_setting(raw: &BTreeMap<String, String>, authenticated: bool) -> bool {
    let key = if authenticated {
        "show_version_auth"
    } else {
        "show_version_guest"
    };
    raw.get(key)
        .or_else(|| raw.get("show_version"))
        .map(|value| value == "true")
        .unwrap_or(true)
}

// 自定义 CSS/HTML 允许换行与制表符，但拒绝 NUL 与其他控制字符，且长度不超过 16 KiB
// Custom CSS/HTML allows newlines and tabs while rejecting NUL and other control characters, capped at 16 KiB
pub(super) fn is_safe_custom_code(value: &str) -> bool {
    value
        .chars()
        .all(|ch| !ch.is_control() || matches!(ch, '\n' | '\r' | '\t'))
}

pub(super) fn is_hex_color(value: &str) -> bool {
    value.len() == 7 && value.starts_with('#') && value[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) fn is_safe_font_family(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b' ' | b',' | b'-' | b'_'))
}

/// 校验 logo 地址：空值表示未设置，站内相对路径不得以 `//` 开头，其余只接受 http 或 https
/// Validate a logo address: an empty value means unset, a site-relative path must not start with `//`, and everything else must be http or https
pub(super) fn is_safe_logo_url(value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    if value.starts_with('/') {
        return !value.starts_with("//")
            && !value
                .chars()
                .any(|character| character.is_control() || character.is_whitespace());
    }
    is_safe_http_url(value, "http://") || is_safe_http_url(value, "https://")
}
