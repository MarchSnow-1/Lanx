//! DDNS provider 的请求构造与执行
//! 所有网络请求都经由可替换的传输层发送，默认实现复用通知模块的出站 HTTP 策略；错误信息只包含固定类别，不包含地址、凭据或响应正文
//!
//! Request construction and execution for DDNS providers
//! Every network request goes through a replaceable transport whose default implementation reuses the outbound HTTP policy of the notification module; error messages contain only fixed categories and no URLs, credentials or response bodies

use std::collections::{BTreeMap, HashMap};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::{SystemTime, UNIX_EPOCH};

use hmac::{Hmac, Mac};
use lanx_db::DdnsProfile;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::notifications::{send_http_request_raw, validate_http_url};

const CLOUDFLARE_BASE: &str = "https://api.cloudflare.com/client/v4";
const TENCENT_ENDPOINT: &str = "https://dnspod.tencentcloudapi.com";
const TENCENT_HOST: &str = "dnspod.tencentcloudapi.com";
const TENCENT_VERSION: &str = "2021-03-23";
const HE_UPDATE_URL: &str = "https://dyn.dns.he.net/nic/update";

/// 一个 agent 当前的出口地址
/// Current egress addresses of one agent
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Addresses {
    /// IPv4 地址，未知时为 None
    /// IPv4 address, None when unknown
    pub ipv4: Option<String>,
    /// IPv6 地址，未知时为 None
    /// IPv6 address, None when unknown
    pub ipv6: Option<String>,
}

/// 一次出站 HTTP 请求的描述
/// Description of one outbound HTTP request
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundRequest {
    /// 完整请求地址
    /// Full request URL
    pub url: String,
    /// HTTP 方法
    /// HTTP method
    pub method: String,
    /// 请求头
    /// Request headers
    pub headers: BTreeMap<String, String>,
    /// 请求体
    /// Request body
    pub body: Option<Vec<u8>>,
}

/// 一次出站 HTTP 响应
/// One outbound HTTP response
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundResponse {
    /// HTTP 状态码
    /// HTTP status code
    pub status: u16,
    /// 响应正文
    /// Response body
    pub body: Vec<u8>,
}

/// DDNS 出站请求传输层，便于测试替换网络
/// Outbound request transport for DDNS, allowing tests to replace the network
pub trait DdnsTransport: Send + Sync {
    /// 发送一次请求并返回状态码与正文
    /// Send one request and return its status code and body
    fn send(&self, request: &OutboundRequest) -> Result<OutboundResponse, String>;
}

/// 使用通知模块出站策略的默认传输层
/// Default transport using the outbound policy of the notification module
pub struct SystemTransport;

impl DdnsTransport for SystemTransport {
    fn send(&self, request: &OutboundRequest) -> Result<OutboundResponse, String> {
        let response = send_http_request_raw(
            &request.url,
            &request.method,
            &request.headers,
            request.body.as_deref(),
        )?;
        Ok(OutboundResponse {
            status: response.status,
            body: response.body,
        })
    }
}

/// 执行一个 DDNS 配置的更新，使用当前时间与系统传输层
/// Run the update of one DDNS profile using the current time and the system transport
pub fn update_profile(
    profile: &DdnsProfile,
    domains: &[String],
    addresses: &Addresses,
) -> Result<(), String> {
    update_profile_with(
        profile,
        domains,
        addresses,
        &SystemTransport,
        current_unix_secs(),
    )
}

/// 使用给定传输层与时间戳执行一个 DDNS 配置的更新
/// Run the update of one DDNS profile with a given transport and timestamp
pub fn update_profile_with(
    profile: &DdnsProfile,
    domains: &[String],
    addresses: &Addresses,
    transport: &dyn DdnsTransport,
    now_secs: u64,
) -> Result<(), String> {
    match profile.provider.as_str() {
        "dummy" => Ok(()),
        "webhook" => update_webhook(profile, domains, addresses, transport),
        "cloudflare" => update_cloudflare(profile, domains, addresses, transport),
        "tencentcloud" => update_tencent(profile, domains, addresses, transport, now_secs),
        "he" => update_he(profile, domains, addresses, transport),
        _ => Err("unsupported_provider".to_owned()),
    }
}

/// 逐个域名与地址族执行回调，缺少地址时传入 None 表示删除记录
/// Invoke the callback for each domain and enabled address family, passing None when the address is missing to delete the record
fn each_record_update<F>(
    profile: &DdnsProfile,
    domains: &[String],
    addresses: &Addresses,
    mut update: F,
) -> Result<(), String>
where
    F: FnMut(&str, &str, Option<&str>) -> Result<(), String>,
{
    for domain in domains {
        if profile.enable_ipv4 {
            let address = normalize_address(addresses.ipv4.as_deref(), true)?;
            update(domain, "A", address.as_deref())
                .map_err(|error| format!("{domain}: {error}"))?;
        }
        if profile.enable_ipv6 {
            let address = normalize_address(addresses.ipv6.as_deref(), false)?;
            update(domain, "AAAA", address.as_deref())
                .map_err(|error| format!("{domain}: {error}"))?;
        }
    }
    Ok(())
}

/// 校验并按规范形式返回地址，缺少地址时返回 None
/// Validate and canonicalise an address, returning None when the address is missing
fn normalize_address(value: Option<&str>, ipv4: bool) -> Result<Option<String>, String> {
    match value {
        None => Ok(None),
        Some(raw) if ipv4 => raw
            .parse::<Ipv4Addr>()
            .map(|address| Some(address.to_string()))
            .map_err(|_| "invalid_address".to_owned()),
        Some(raw) => raw
            .parse::<Ipv6Addr>()
            .map(|address| Some(address.to_string()))
            .map_err(|_| "invalid_address".to_owned()),
    }
}

/// 把域名拆成从完整域名到各级父域的后缀列表
/// Split a domain into suffixes from the full name up through each parent
fn domain_suffixes(domain: &str) -> Vec<String> {
    let labels: Vec<&str> = domain.split('.').collect();
    (0..labels.len())
        .map(|start| labels[start..].join("."))
        .collect()
}

/// 计算域名相对于 zone 的记录前缀，根域名返回空串
/// Compute the record prefix relative to a zone, returning an empty string for the apex
fn relative_name(domain: &str, zone: &str) -> String {
    if domain == zone {
        return String::new();
    }
    domain
        .strip_suffix(&format!(".{zone}"))
        .unwrap_or(domain)
        .to_owned()
}

/// 当前 Unix 秒时间戳，时钟早于纪元时返回 0
/// Current Unix timestamp in seconds, returning 0 when the clock is before the epoch
fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn webhook_method(method: u8) -> Result<&'static str, String> {
    match method {
        1 => Ok("GET"),
        2 => Ok("POST"),
        3 => Ok("PATCH"),
        4 => Ok("DELETE"),
        5 => Ok("PUT"),
        _ => Err("invalid_webhook_method".to_owned()),
    }
}

fn json_escape_inner(value: &str) -> String {
    let quoted = serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_owned());
    quoted
        .strip_prefix('"')
        .and_then(|text| text.strip_suffix('"'))
        .unwrap_or("")
        .to_owned()
}

/// Webhook 模板占位符的取值
/// Values of the webhook template placeholders
struct PlaceholderValues<'a> {
    ip: &'a str,
    domain: &'a str,
    ip_type: &'a str,
    record: &'a str,
    access_id: &'a str,
    access_secret: &'a str,
}

/// 单次扫描替换 Webhook 占位符，避免插入值中的占位符被再次展开
/// Replace webhook placeholders in one scan so placeholders inside inserted values are not expanded again
fn replace_placeholders(
    template: &str,
    values: &PlaceholderValues<'_>,
    escape: Option<fn(&str) -> String>,
) -> String {
    let values = [
        ("#ip#", values.ip),
        ("#domain#", values.domain),
        ("#type#", values.ip_type),
        ("#record#", values.record),
        ("#access_id#", values.access_id),
        ("#access_secret#", values.access_secret),
    ];
    let mut output = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(index) = rest.find('#') {
        output.push_str(&rest[..index]);
        let tail = &rest[index..];
        if let Some((token, value)) = values.iter().find(|(token, _)| tail.starts_with(token)) {
            let formatted = match escape {
                Some(escape) => escape(value),
                None => (*value).to_owned(),
            };
            output.push_str(&formatted);
            rest = &tail[token.len()..];
        } else {
            output.push('#');
            rest = &tail[1..];
        }
    }
    output.push_str(rest);
    output.replace('\r', "")
}

/// 根据配置构造一次 webhook 请求，不发起网络请求
/// Build one webhook request from the profile without performing network I/O
fn build_webhook_request(
    profile: &DdnsProfile,
    domain: &str,
    record: &str,
    ip: &str,
) -> Result<OutboundRequest, String> {
    let ip_type = match record {
        "A" => "ipv4",
        "AAAA" => "ipv6",
        _ => return Err("invalid_record_type".to_owned()),
    };
    let method = webhook_method(profile.webhook_method)?;
    let values = PlaceholderValues {
        ip,
        domain,
        ip_type,
        record,
        access_id: &profile.access_id,
        access_secret: &profile.access_secret,
    };
    let format = |template: &str, escape: Option<fn(&str) -> String>| {
        replace_placeholders(template, &values, escape)
    };

    let escaped_url = profile.webhook_url.trim().replace('#', "%23");
    let mut url = url::Url::parse(&escaped_url).map_err(|_| "invalid_webhook_url".to_owned())?;
    let query: Vec<(String, String)> = url
        .query_pairs()
        .map(|(key, value)| (key.into_owned(), format(value.trim(), None)))
        .collect();
    if !query.is_empty() {
        let mut pairs = url.query_pairs_mut();
        pairs.clear();
        for (key, value) in query {
            pairs.append_pair(&key, &value);
        }
    }
    let url = url.as_str().to_owned();
    validate_http_url(&url).map_err(|_| "invalid_webhook_url".to_owned())?;

    let mut headers: BTreeMap<String, String> = BTreeMap::new();
    if !profile.webhook_headers.trim().is_empty() {
        let parsed: Value = serde_json::from_str(&profile.webhook_headers)
            .map_err(|_| "invalid_webhook_headers".to_owned())?;
        let Some(object) = parsed.as_object() else {
            return Err("invalid_webhook_headers".to_owned());
        };
        for (key, value) in object {
            let Some(value) = value.as_str() else {
                return Err("invalid_webhook_headers".to_owned());
            };
            let key = format(key.trim(), None);
            let value = format(value.trim(), None);
            if !is_header_token(&key) || value.contains(['\r', '\n', '\0']) {
                return Err("invalid_webhook_headers".to_owned());
            }
            if let Some(existing) = headers
                .keys()
                .find(|existing| existing.eq_ignore_ascii_case(&key))
                .cloned()
            {
                headers.remove(&existing);
            }
            headers.insert(key, value);
        }
    }

    let content_type = match profile.webhook_request_type {
        1 => "application/json",
        2 => "application/x-www-form-urlencoded",
        _ => return Err("invalid_webhook_request_type".to_owned()),
    };
    let sends_body = method != "GET" && method != "DELETE";
    let body = if sends_body {
        let template = profile.webhook_request_body.trim();
        if profile.webhook_request_type == 1 {
            Some(format(template, Some(json_escape_inner)).into_bytes())
        } else {
            let formatted = if template.is_empty() {
                String::new()
            } else {
                let parsed: Value = serde_json::from_str(template)
                    .map_err(|_| "invalid_webhook_body".to_owned())?;
                let Some(object) = parsed.as_object() else {
                    return Err("invalid_webhook_body".to_owned());
                };
                let mut serializer = url::form_urlencoded::Serializer::new(String::new());
                for (key, value) in object {
                    let Some(value) = value.as_str() else {
                        return Err("invalid_webhook_body".to_owned());
                    };
                    serializer.append_pair(key, &format(value, None));
                }
                serializer.finish()
            };
            Some(formatted.into_bytes())
        }
    } else {
        None
    };
    if method != "GET"
        && !headers
            .keys()
            .any(|key| key.eq_ignore_ascii_case("content-type"))
    {
        headers.insert("Content-Type".to_owned(), content_type.to_owned());
    }
    Ok(OutboundRequest {
        url,
        method: method.to_owned(),
        headers,
        body,
    })
}

/// 判断字符串是否符合 HTTP 请求头名称的 token 规则
/// Check whether a string follows the HTTP header name token rules
fn is_header_token(value: &str) -> bool {
    !value.is_empty()
        && value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

fn update_webhook(
    profile: &DdnsProfile,
    domains: &[String],
    addresses: &Addresses,
    transport: &dyn DdnsTransport,
) -> Result<(), String> {
    each_record_update(profile, domains, addresses, |domain, record, address| {
        let Some(address) = address else {
            return Ok(());
        };
        let request = build_webhook_request(profile, domain, record, address)?;
        let response = transport.send(&request)?;
        if (200..300).contains(&response.status) {
            Ok(())
        } else {
            Err(format!("http_status_{}", response.status))
        }
    })
}

fn update_cloudflare(
    profile: &DdnsProfile,
    domains: &[String],
    addresses: &Addresses,
    transport: &dyn DdnsTransport,
) -> Result<(), String> {
    let mut zones: HashMap<String, String> = HashMap::new();
    each_record_update(profile, domains, addresses, |domain, record, address| {
        let zone_id = if let Some(zone_id) = zones.get(domain) {
            zone_id.clone()
        } else {
            let (zone_id, _zone_name) = cloudflare_find_zone(profile, domain, transport)?;
            zones.insert(domain.to_owned(), zone_id.clone());
            zone_id
        };
        let records = cloudflare_list_records(profile, &zone_id, record, domain, transport)?;
        match address {
            Some(address) => {
                if records.is_empty() {
                    let body = json!({
                        "type": record,
                        "name": domain,
                        "content": address,
                        "ttl": 60,
                        "proxied": false,
                    });
                    cloudflare_request(
                        profile,
                        transport,
                        "POST",
                        &format!("{CLOUDFLARE_BASE}/zones/{zone_id}/dns_records"),
                        Some(&body),
                    )?;
                } else if records.len() > 1 {
                    return Err("cloudflare_multiple_records".to_owned());
                } else {
                    let body = json!({ "content": address, "ttl": 60 });
                    cloudflare_request(
                        profile,
                        transport,
                        "PATCH",
                        &format!(
                            "{CLOUDFLARE_BASE}/zones/{zone_id}/dns_records/{}",
                            records[0]
                        ),
                        Some(&body),
                    )?;
                }
            }
            None => {
                for record_id in records {
                    cloudflare_request(
                        profile,
                        transport,
                        "DELETE",
                        &format!("{CLOUDFLARE_BASE}/zones/{zone_id}/dns_records/{record_id}"),
                        None,
                    )?;
                }
            }
        }
        Ok(())
    })
}

fn cloudflare_find_zone(
    profile: &DdnsProfile,
    domain: &str,
    transport: &dyn DdnsTransport,
) -> Result<(String, String), String> {
    for suffix in domain_suffixes(domain) {
        let url = format!("{CLOUDFLARE_BASE}/zones?name={suffix}&per_page=5");
        let response = cloudflare_request(profile, transport, "GET", &url, None)?;
        let Some(results) = response.get("result").and_then(Value::as_array) else {
            continue;
        };
        for zone in results {
            if zone.get("name").and_then(Value::as_str) == Some(suffix.as_str())
                && let Some(id) = zone.get("id").and_then(Value::as_str)
            {
                return Ok((id.to_owned(), suffix));
            }
        }
    }
    Err("cloudflare_zone_not_found".to_owned())
}

fn cloudflare_list_records(
    profile: &DdnsProfile,
    zone_id: &str,
    record: &str,
    domain: &str,
    transport: &dyn DdnsTransport,
) -> Result<Vec<String>, String> {
    let url = format!("{CLOUDFLARE_BASE}/zones/{zone_id}/dns_records?type={record}&name={domain}");
    let response = cloudflare_request(profile, transport, "GET", &url, None)?;
    let Some(results) = response.get("result").and_then(Value::as_array) else {
        return Err("cloudflare_invalid_response".to_owned());
    };
    let mut ids = Vec::new();
    for item in results {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            return Err("cloudflare_invalid_response".to_owned());
        };
        ids.push(id.to_owned());
    }
    Ok(ids)
}

fn cloudflare_request(
    profile: &DdnsProfile,
    transport: &dyn DdnsTransport,
    method: &str,
    url: &str,
    body: Option<&Value>,
) -> Result<Value, String> {
    let mut headers = BTreeMap::new();
    headers.insert(
        "Authorization".to_owned(),
        format!("Bearer {}", profile.access_secret),
    );
    let body = match body {
        Some(value) => {
            headers.insert("Content-Type".to_owned(), "application/json".to_owned());
            Some(serde_json::to_vec(value).map_err(|_| "cloudflare_invalid_request".to_owned())?)
        }
        None => None,
    };
    let response = transport
        .send(&OutboundRequest {
            url: url.to_owned(),
            method: method.to_owned(),
            headers,
            body,
        })
        .map_err(|error| format!("cloudflare_request_failed ({error})"))?;
    let value: Value = serde_json::from_slice(&response.body)
        .map_err(|_| "cloudflare_invalid_response".to_owned())?;
    if !(200..300).contains(&response.status) {
        return Err(format!("cloudflare_http_{}", response.status));
    }
    if value.get("success").and_then(Value::as_bool) != Some(true) {
        return Err("cloudflare_api_error".to_owned());
    }
    Ok(value)
}

fn update_tencent(
    profile: &DdnsProfile,
    domains: &[String],
    addresses: &Addresses,
    transport: &dyn DdnsTransport,
    now_secs: u64,
) -> Result<(), String> {
    let mut zones: HashMap<String, String> = HashMap::new();
    each_record_update(profile, domains, addresses, |domain, record, address| {
        let zone = if let Some(zone) = zones.get(domain) {
            zone.clone()
        } else {
            let zone = tencent_find_zone(profile, domain, transport, now_secs)?;
            zones.insert(domain.to_owned(), zone.clone());
            zone
        };
        let prefix = relative_name(domain, &zone);
        let existing = tencent_find_record(profile, &zone, &prefix, record, transport, now_secs)?;
        match (address, existing) {
            (Some(address), Some((record_id, line))) => {
                tencent_request(
                    profile,
                    transport,
                    "ModifyRecord",
                    &json!({
                        "Domain": zone,
                        "RecordId": record_id,
                        "SubDomain": prefix,
                        "RecordType": record,
                        "RecordLine": line,
                        "Value": address,
                    }),
                    now_secs,
                )?;
            }
            (Some(address), None) => {
                tencent_request(
                    profile,
                    transport,
                    "CreateRecord",
                    &json!({
                        "Domain": zone,
                        "SubDomain": prefix,
                        "RecordType": record,
                        "RecordLine": "默认",
                        "Value": address,
                        "TTL": 600,
                    }),
                    now_secs,
                )?;
            }
            (None, Some((record_id, _line))) => {
                tencent_request(
                    profile,
                    transport,
                    "DeleteRecord",
                    &json!({ "Domain": zone, "RecordId": record_id }),
                    now_secs,
                )?;
            }
            (None, None) => {}
        }
        Ok(())
    })
}

fn tencent_find_zone(
    profile: &DdnsProfile,
    domain: &str,
    transport: &dyn DdnsTransport,
    now_secs: u64,
) -> Result<String, String> {
    for suffix in domain_suffixes(domain) {
        match tencent_request(
            profile,
            transport,
            "DescribeDomain",
            &json!({ "Domain": suffix }),
            now_secs,
        ) {
            Ok(value) => {
                if value
                    .get("Response")
                    .and_then(|response| response.get("Domain"))
                    .is_some_and(Value::is_object)
                {
                    return Ok(suffix);
                }
            }
            Err(error) if is_tencent_domain_not_found(&error) => continue,
            Err(error) => return Err(error),
        }
    }
    Err("tencent_zone_not_found".to_owned())
}

fn tencent_find_record(
    profile: &DdnsProfile,
    zone: &str,
    prefix: &str,
    record: &str,
    transport: &dyn DdnsTransport,
    now_secs: u64,
) -> Result<Option<(Value, String)>, String> {
    let value = tencent_request(
        profile,
        transport,
        "DescribeRecordList",
        &json!({
            "Domain": zone,
            "Subdomain": prefix,
            "RecordType": record,
            "Offset": 0,
            "Limit": 100,
        }),
        now_secs,
    )?;
    let Some(response) = value.get("Response") else {
        return Err("tencent_invalid_response".to_owned());
    };
    let Some(list) = response.get("RecordList").and_then(Value::as_array) else {
        return Err("tencent_invalid_response".to_owned());
    };
    let Some(record) = list.first() else {
        return Ok(None);
    };
    let Some(record_id) = record.get("RecordId").cloned() else {
        return Err("tencent_invalid_response".to_owned());
    };
    let line = record
        .get("Line")
        .and_then(Value::as_str)
        .filter(|line| !line.is_empty())
        .unwrap_or("默认")
        .to_owned();
    Ok(Some((record_id, line)))
}

/// 判断腾讯云错误是否表示当前后缀不是账号下的域名
/// Check whether a Tencent Cloud error means the current suffix is not a domain in the account
fn is_tencent_domain_not_found(error: &str) -> bool {
    let code = error.strip_prefix("tencent_api_").unwrap_or(error);
    code.starts_with("ResourceNotFound") || code.contains("DomainNotExist")
}

fn tencent_request(
    profile: &DdnsProfile,
    transport: &dyn DdnsTransport,
    action: &str,
    payload: &Value,
    now_secs: u64,
) -> Result<Value, String> {
    let payload_text =
        serde_json::to_string(payload).map_err(|_| "tencent_invalid_request".to_owned())?;
    let authorization = tencent_authorization(
        &profile.access_id,
        &profile.access_secret,
        action,
        &payload_text,
        now_secs,
    );
    let mut headers = BTreeMap::new();
    headers.insert("Content-Type".to_owned(), "application/json".to_owned());
    headers.insert("X-TC-Action".to_owned(), action.to_owned());
    headers.insert("X-TC-Timestamp".to_owned(), now_secs.to_string());
    headers.insert("X-TC-Version".to_owned(), TENCENT_VERSION.to_owned());
    headers.insert("Authorization".to_owned(), authorization);
    let response = transport
        .send(&OutboundRequest {
            url: TENCENT_ENDPOINT.to_owned(),
            method: "POST".to_owned(),
            headers,
            body: Some(payload_text.into_bytes()),
        })
        .map_err(|error| format!("tencent_request_failed ({error})"))?;
    if !(200..300).contains(&response.status) {
        return Err(format!("tencent_http_{}", response.status));
    }
    let value: Value = serde_json::from_slice(&response.body)
        .map_err(|_| "tencent_invalid_response".to_owned())?;
    if let Some(error) = value
        .get("Response")
        .and_then(|response| response.get("Error"))
    {
        let code = error
            .get("Code")
            .and_then(Value::as_str)
            .map(sanitize_api_code)
            .unwrap_or_else(|| "unknown".to_owned());
        return Err(format!("tencent_api_{code}"));
    }
    Ok(value)
}

/// 只保留错误码中的安全字符并限制长度，避免把响应中的任意文本写入日志
/// Keep only safe characters in an API error code and bound its length so arbitrary response text is not written to logs
fn sanitize_api_code(value: &str) -> String {
    let code: String = value
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-')
        })
        .take(64)
        .collect();
    if code.is_empty() {
        "unknown".to_owned()
    } else {
        code
    }
}

/// 计算腾讯云 API 3.0 的 TC3-HMAC-SHA256 授权头
/// Compute the TC3-HMAC-SHA256 authorization header of Tencent Cloud API 3.0
fn tencent_authorization(
    secret_id: &str,
    secret_key: &str,
    action: &str,
    payload: &str,
    timestamp: u64,
) -> String {
    let date = utc_date_from_unix_seconds(timestamp);
    let canonical_headers = format!(
        "content-type:application/json\nhost:{TENCENT_HOST}\nx-tc-action:{}\n",
        action.to_ascii_lowercase()
    );
    let signed_headers = "content-type;host;x-tc-action";
    let canonical_request = format!(
        "POST\n/\n\n{canonical_headers}\n{signed_headers}\n{}",
        sha256_hex(payload)
    );
    let credential_scope = format!("{date}/dnspod/tc3_request");
    let string_to_sign = format!(
        "TC3-HMAC-SHA256\n{timestamp}\n{credential_scope}\n{}",
        sha256_hex(&canonical_request)
    );
    let secret_date = hmac_sha256(format!("TC3{secret_key}").as_bytes(), date.as_bytes());
    let secret_service = hmac_sha256(&secret_date, b"dnspod");
    let secret_signing = hmac_sha256(&secret_service, b"tc3_request");
    let signature = to_hex(&hmac_sha256(&secret_signing, string_to_sign.as_bytes()));
    format!(
        "TC3-HMAC-SHA256 Credential={secret_id}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}"
    )
}

fn sha256_hex(value: &str) -> String {
    let digest = Sha256::digest(value.as_bytes());
    to_hex(&digest)
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(data);
    mac.finalize().into_bytes().into()
}

fn to_hex(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(output, "{byte:02x}");
    }
    output
}

/// 把 Unix 秒时间戳转换为 UTC 日期字符串
/// Convert a Unix timestamp in seconds to a UTC date string
fn utc_date_from_unix_seconds(seconds: u64) -> String {
    let days = i64::try_from(seconds / 86_400).unwrap_or(i64::MAX);
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day:02}")
}

fn update_he(
    profile: &DdnsProfile,
    domains: &[String],
    addresses: &Addresses,
    transport: &dyn DdnsTransport,
) -> Result<(), String> {
    each_record_update(profile, domains, addresses, |domain, record, address| {
        // Hurricane Electric 的动态 DNS 接口没有删除操作，清空记录时提交回环地址
        // The Hurricane Electric dynamic DNS endpoint has no delete operation, so clearing a record submits a loopback address
        let myip = match address {
            Some(address) => address.to_owned(),
            None if record == "A" => "127.0.0.1".to_owned(),
            None => "::1".to_owned(),
        };
        let mut url = url::Url::parse(HE_UPDATE_URL).map_err(|_| "invalid_he_url".to_owned())?;
        url.query_pairs_mut()
            .append_pair("hostname", domain)
            .append_pair("password", &profile.access_secret)
            .append_pair("myip", &myip);
        let mut headers = BTreeMap::new();
        headers.insert(
            "Content-Type".to_owned(),
            "application/x-www-form-urlencoded".to_owned(),
        );
        let response = transport.send(&OutboundRequest {
            url: url.into(),
            method: "POST".to_owned(),
            headers,
            body: None,
        })?;
        if !(200..300).contains(&response.status) {
            return Err(format!("he_http_{}", response.status));
        }
        let body = String::from_utf8_lossy(&response.body);
        let code = body.split_whitespace().next().unwrap_or("");
        match code {
            "good" | "nochg" => Ok(()),
            "abuse" => Err("he_abuse".to_owned()),
            "badagent" => Err("he_badagent".to_owned()),
            "badauth" => Err("he_badauth".to_owned()),
            "interval" => Err("he_interval".to_owned()),
            "nohost" => Err("he_nohost".to_owned()),
            "notfqdn" => Err("he_notfqdn".to_owned()),
            "notxt" => Err("he_notxt".to_owned()),
            _ => Err("he_unknown_response".to_owned()),
        }
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use lanx_db::DdnsProfile;
    use serde_json::{Value, json};

    use super::{
        Addresses, DdnsTransport, OutboundRequest, OutboundResponse, PlaceholderValues,
        build_webhook_request, domain_suffixes, hmac_sha256, json_escape_inner, relative_name,
        replace_placeholders, tencent_authorization, to_hex, update_profile_with,
        utc_date_from_unix_seconds,
    };

    type FakeResponder =
        Box<dyn Fn(&OutboundRequest) -> Result<OutboundResponse, String> + Send + Sync>;

    struct FakeTransport {
        requests: Mutex<Vec<OutboundRequest>>,
        responder: FakeResponder,
    }

    impl FakeTransport {
        fn new(
            responder: impl Fn(&OutboundRequest) -> Result<OutboundResponse, String>
            + Send
            + Sync
            + 'static,
        ) -> Self {
            Self {
                requests: Mutex::new(Vec::new()),
                responder: Box::new(responder),
            }
        }

        fn requests(&self) -> Vec<OutboundRequest> {
            self.requests.lock().expect("lock requests").clone()
        }
    }

    impl DdnsTransport for FakeTransport {
        fn send(&self, request: &OutboundRequest) -> Result<OutboundResponse, String> {
            self.requests
                .lock()
                .expect("lock requests")
                .push(request.clone());
            (self.responder)(request)
        }
    }

    fn response(status: u16, body: impl Into<Vec<u8>>) -> Result<OutboundResponse, String> {
        Ok(OutboundResponse {
            status,
            body: body.into(),
        })
    }

    fn json_response(status: u16, body: Value) -> Result<OutboundResponse, String> {
        response(
            status,
            serde_json::to_vec(&body).expect("serialize response"),
        )
    }

    fn example_profile(provider: &str) -> DdnsProfile {
        DdnsProfile {
            id: "ddns-example-000001".to_owned(),
            name: "Example DDNS".to_owned(),
            provider: provider.to_owned(),
            enable_ipv4: true,
            enable_ipv6: false,
            max_retries: 3,
            domains: vec!["www.example.com".to_owned()],
            access_id: "example-id".to_owned(),
            access_secret: "example-secret".to_owned(),
            webhook_url: String::new(),
            webhook_method: 2,
            webhook_request_type: 1,
            webhook_request_body: String::new(),
            webhook_headers: String::new(),
            ipv4_source: "egress".to_owned(),
            ipv4_interface: String::new(),
            ipv6_source: "egress".to_owned(),
            ipv6_interface: String::new(),
            notification_group_id: String::new(),
            notify_on_success: false,
            notify_on_failure: true,
            created_ms: 1_000,
            updated_ms: 1_000,
        }
    }

    fn header<'a>(request: &'a OutboundRequest, name: &str) -> Option<&'a str> {
        request
            .headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    #[test]
    fn splits_domain_suffixes_and_relative_names() {
        assert_eq!(
            domain_suffixes("www.example.com"),
            vec!["www.example.com", "example.com", "com"]
        );
        assert_eq!(relative_name("www.example.com", "example.com"), "www");
        assert_eq!(relative_name("example.com", "example.com"), "");
        assert_eq!(relative_name("a.b.example.com", "example.com"), "a.b");
    }

    #[test]
    fn replaces_placeholders_once_and_escapes_json_values() {
        let rendered = replace_placeholders(
            "#domain# #ip# #type# #record# #access_id# #access_secret# #unknown#",
            &PlaceholderValues {
                ip: "192.0.2.10",
                domain: "www.example.com",
                ip_type: "ipv4",
                record: "A",
                access_id: "example-id",
                access_secret: "example-secret",
            },
            None,
        );
        assert_eq!(
            rendered,
            "www.example.com 192.0.2.10 ipv4 A example-id example-secret #unknown#"
        );
        let rendered = replace_placeholders(
            "#access_secret#",
            &PlaceholderValues {
                ip: "192.0.2.10",
                domain: "www.example.com",
                ip_type: "ipv4",
                record: "A",
                access_id: "example-id",
                access_secret: "#ip#",
            },
            None,
        );
        assert_eq!(rendered, "#ip#");
        assert_eq!(json_escape_inner("a\"b"), "a\\\"b");
        assert_eq!(json_escape_inner("a\\b"), "a\\\\b");
    }

    #[test]
    fn builds_webhook_requests_with_query_body_and_headers() {
        let mut profile = example_profile("webhook");
        profile.webhook_url = "https://ddns.example.com/update?hostname=#domain#&type=#record#&ip=#ip#&token=#access_secret#".to_owned();
        profile.webhook_headers =
            r##"{"Authorization":"Bearer #access_secret#","X-Record":"#record#"}"##.to_owned();
        profile.webhook_request_body =
            r##"{"ip":"#ip#","domain":"#domain#","id":"#access_id#","type":"#type#"}"##.to_owned();
        let request =
            build_webhook_request(&profile, "www.example.com", "A", "192.0.2.10").expect("webhook");
        assert_eq!(request.method, "POST");
        let url = url::Url::parse(&request.url).expect("parse request URL");
        let query: BTreeMap<String, String> = url.query_pairs().into_owned().collect();
        assert_eq!(
            query.get("hostname").map(String::as_str),
            Some("www.example.com")
        );
        assert_eq!(query.get("type").map(String::as_str), Some("A"));
        assert_eq!(query.get("ip").map(String::as_str), Some("192.0.2.10"));
        assert_eq!(
            query.get("token").map(String::as_str),
            Some("example-secret")
        );
        assert_eq!(
            header(&request, "Authorization"),
            Some("Bearer example-secret")
        );
        assert_eq!(header(&request, "X-Record"), Some("A"));
        assert_eq!(header(&request, "Content-Type"), Some("application/json"));
        let body: Value =
            serde_json::from_slice(request.body.as_deref().expect("body")).expect("JSON body");
        assert_eq!(body["ip"], "192.0.2.10");
        assert_eq!(body["domain"], "www.example.com");
        assert_eq!(body["id"], "example-id");
        assert_eq!(body["type"], "ipv4");
    }

    #[test]
    fn builds_webhook_get_and_form_requests() {
        let mut profile = example_profile("webhook");
        profile.webhook_url = "https://ddns.example.com/update?ip=#ip#".to_owned();
        profile.webhook_method = 1;
        profile.webhook_request_body = r##"{"ip":"#ip#"}"##.to_owned();
        let request = build_webhook_request(&profile, "www.example.com", "AAAA", "2001:db8::10")
            .expect("webhook GET");
        assert_eq!(request.method, "GET");
        assert!(request.body.is_none());
        assert_eq!(header(&request, "Content-Type"), None);
        assert_eq!(
            url::Url::parse(&request.url)
                .expect("parse")
                .query_pairs()
                .find(|(key, _)| key == "ip")
                .map(|(_, value)| value.into_owned()),
            Some("2001:db8::10".to_owned())
        );

        let mut profile = example_profile("webhook");
        profile.webhook_url = "https://ddns.example.com/update".to_owned();
        profile.webhook_request_type = 2;
        profile.webhook_request_body = r##"{"host":"#domain#","ip":"#ip#"}"##.to_owned();
        let request =
            build_webhook_request(&profile, "www.example.com", "A", "192.0.2.10").expect("webhook");
        assert_eq!(
            header(&request, "Content-Type"),
            Some("application/x-www-form-urlencoded")
        );
        let body = String::from_utf8(request.body.expect("form body")).expect("utf8 body");
        let pairs: BTreeMap<String, String> = url::form_urlencoded::parse(body.as_bytes())
            .into_owned()
            .collect();
        assert_eq!(
            pairs.get("host").map(String::as_str),
            Some("www.example.com")
        );
        assert_eq!(pairs.get("ip").map(String::as_str), Some("192.0.2.10"));
    }

    #[test]
    fn webhook_skips_missing_addresses_and_reports_status_without_secrets() {
        let mut profile = example_profile("webhook");
        profile.webhook_url =
            "https://ddns.example.com/update?ip=#ip#&token=#access_secret#".to_owned();
        profile.webhook_request_body = r##"{"ip":"#ip#"}"##.to_owned();
        let transport = FakeTransport::new(|_request| response(503, "unavailable"));
        let addresses = Addresses {
            ipv4: None,
            ipv6: Some("2001:db8::10".to_owned()),
        };
        profile.enable_ipv4 = true;
        profile.enable_ipv6 = true;
        let error = update_profile_with(&profile, &profile.domains, &addresses, &transport, 1_000)
            .expect_err("HTTP failure");
        assert!(error.contains("http_status_503"), "{error}");
        assert!(!error.contains("example-secret"), "{error}");
        let requests = transport.requests();
        assert_eq!(requests.len(), 1);
        let url = url::Url::parse(&requests[0].url).expect("parse request URL");
        let query: BTreeMap<String, String> = url.query_pairs().into_owned().collect();
        assert_eq!(query.get("ip").map(String::as_str), Some("2001:db8::10"));
    }

    #[test]
    fn cloudflare_creates_updates_and_deletes_records() {
        let profile = example_profile("cloudflare");
        let transport = FakeTransport::new(|request| {
            if request.method == "GET" && request.url.contains("/zones?name=www.example.com") {
                return json_response(200, json!({"success": true, "result": []}));
            }
            if request.method == "GET" && request.url.contains("/zones?name=example.com") {
                return json_response(
                    200,
                    json!({"success": true, "result": [{"id": "zone-1", "name": "example.com"}]}),
                );
            }
            if request.method == "GET" && request.url.contains("/dns_records?") {
                return json_response(200, json!({"success": true, "result": []}));
            }
            if request.method == "POST" && request.url.ends_with("/dns_records") {
                return json_response(200, json!({"success": true, "result": {"id": "rec-1"}}));
            }
            json_response(200, json!({"success": true, "result": {}}))
        });
        let addresses = Addresses {
            ipv4: Some("192.0.2.10".to_owned()),
            ipv6: None,
        };
        update_profile_with(&profile, &profile.domains, &addresses, &transport, 1_000)
            .expect("cloudflare create");
        let requests = transport.requests();
        let create = requests
            .iter()
            .find(|request| request.method == "POST")
            .expect("create request");
        assert_eq!(
            header(create, "Authorization"),
            Some("Bearer example-secret")
        );
        assert_eq!(header(create, "Content-Type"), Some("application/json"));
        let body: Value =
            serde_json::from_slice(create.body.as_deref().expect("body")).expect("JSON body");
        assert_eq!(body["type"], "A");
        assert_eq!(body["name"], "www.example.com");
        assert_eq!(body["content"], "192.0.2.10");
        assert_eq!(body["ttl"], 60);
        assert_eq!(body["proxied"], false);

        let transport = FakeTransport::new(|request| {
            if request.method == "GET" && request.url.contains("/zones?name=example.com") {
                return json_response(
                    200,
                    json!({"success": true, "result": [{"id": "zone-1", "name": "example.com"}]}),
                );
            }
            if request.method == "GET" && request.url.contains("/dns_records?") {
                return json_response(200, json!({"success": true, "result": [{"id": "rec-1"}]}));
            }
            json_response(200, json!({"success": true, "result": {}}))
        });
        update_profile_with(&profile, &profile.domains, &addresses, &transport, 1_000)
            .expect("cloudflare update");
        let patch = transport
            .requests()
            .into_iter()
            .find(|request| request.method == "PATCH")
            .expect("patch request");
        assert!(patch.url.ends_with("/zones/zone-1/dns_records/rec-1"));
        let body: Value =
            serde_json::from_slice(patch.body.as_deref().expect("body")).expect("JSON body");
        assert_eq!(body["content"], "192.0.2.10");
        assert_eq!(body["ttl"], 60);

        let transport = FakeTransport::new(|request| {
            if request.method == "GET" && request.url.contains("/zones?name=example.com") {
                return json_response(
                    200,
                    json!({"success": true, "result": [{"id": "zone-1", "name": "example.com"}]}),
                );
            }
            if request.method == "GET" && request.url.contains("/dns_records?") {
                return json_response(200, json!({"success": true, "result": [{"id": "rec-1"}]}));
            }
            json_response(200, json!({"success": true, "result": {}}))
        });
        let absent = Addresses::default();
        update_profile_with(&profile, &profile.domains, &absent, &transport, 1_000)
            .expect("cloudflare delete");
        let delete = transport
            .requests()
            .into_iter()
            .find(|request| request.method == "DELETE")
            .expect("delete request");
        assert!(delete.url.ends_with("/zones/zone-1/dns_records/rec-1"));
    }

    #[test]
    fn cloudflare_reports_zone_absence_and_api_errors_without_credentials() {
        let profile = example_profile("cloudflare");
        let transport = FakeTransport::new(|_request| {
            json_response(200, json!({"success": true, "result": []}))
        });
        let addresses = Addresses {
            ipv4: Some("192.0.2.10".to_owned()),
            ipv6: None,
        };
        let error = update_profile_with(&profile, &profile.domains, &addresses, &transport, 1_000)
            .expect_err("zone not found");
        assert!(error.contains("cloudflare_zone_not_found"), "{error}");
        assert!(!error.contains("example-secret"), "{error}");

        let transport = FakeTransport::new(|_request| {
            json_response(403, json!({"success": false, "errors": []}))
        });
        let error = update_profile_with(&profile, &profile.domains, &addresses, &transport, 1_000)
            .expect_err("forbidden");
        assert!(error.contains("cloudflare_http_403"), "{error}");
        assert!(!error.contains("example-secret"), "{error}");
    }

    #[test]
    fn tencent_signs_requests_and_creates_updates_and_deletes_records() {
        let profile = example_profile("tencentcloud");
        let transport = FakeTransport::new(|request| {
            let action = header(request, "X-TC-Action").expect("action header");
            let payload: Value =
                serde_json::from_slice(request.body.as_deref().expect("tencent request body"))
                    .expect("tencent JSON body");
            match action {
                "DescribeDomain" => {
                    if payload["Domain"] == "www.example.com" {
                        json_response(
                            200,
                            json!({"Response": {"Error": {"Code": "ResourceNotFound.NoDataOfDomain"}}}),
                        )
                    } else {
                        json_response(
                            200,
                            json!({"Response": {"Domain": {"Name": "example.com"}}}),
                        )
                    }
                }
                "DescribeRecordList" => json_response(200, json!({"Response": {"RecordList": []}})),
                "CreateRecord" => json_response(200, json!({"Response": {"RecordId": 1}})),
                _ => json_response(200, json!({"Response": {}})),
            }
        });
        let addresses = Addresses {
            ipv4: Some("192.0.2.10".to_owned()),
            ipv6: None,
        };
        update_profile_with(
            &profile,
            &profile.domains,
            &addresses,
            &transport,
            1_551_113_065,
        )
        .expect("tencent create");
        let requests = transport.requests();
        let actions: Vec<&str> = requests
            .iter()
            .map(|request| header(request, "X-TC-Action").expect("action"))
            .collect();
        assert_eq!(
            actions,
            vec![
                "DescribeDomain",
                "DescribeDomain",
                "DescribeRecordList",
                "CreateRecord"
            ]
        );
        let create = requests.last().expect("create request");
        assert_eq!(
            header(create, "Authorization").map(|value| value.starts_with(
                "TC3-HMAC-SHA256 Credential=example-id/2019-02-25/dnspod/tc3_request, SignedHeaders=content-type;host;x-tc-action, Signature="
            )),
            Some(true)
        );
        assert!(
            !create
                .headers
                .values()
                .any(|value| value.contains("example-secret"))
        );
        assert_eq!(header(create, "X-TC-Timestamp"), Some("1551113065"));
        assert_eq!(header(create, "X-TC-Version"), Some("2021-03-23"));
        let body: Value =
            serde_json::from_slice(create.body.as_deref().expect("body")).expect("JSON body");
        assert_eq!(body["Domain"], "example.com");
        assert_eq!(body["SubDomain"], "www");
        assert_eq!(body["RecordType"], "A");
        assert_eq!(body["RecordLine"], "默认");
        assert_eq!(body["Value"], "192.0.2.10");
        assert_eq!(body["TTL"], 600);

        let transport = FakeTransport::new(|request| {
            let action = header(request, "X-TC-Action").expect("action header");
            match action {
                "DescribeDomain" => {
                    let payload: Value = serde_json::from_slice(
                        request.body.as_deref().expect("tencent request body"),
                    )
                    .expect("tencent JSON body");
                    if payload["Domain"] == "www.example.com" {
                        json_response(
                            200,
                            json!({"Response": {"Error": {"Code": "ResourceNotFound.NoDataOfDomain"}}}),
                        )
                    } else {
                        json_response(
                            200,
                            json!({"Response": {"Domain": {"Name": "example.com"}}}),
                        )
                    }
                }
                "DescribeRecordList" => json_response(
                    200,
                    json!({"Response": {"RecordList": [{"RecordId": 42, "Line": "电信"}]}}),
                ),
                _ => json_response(200, json!({"Response": {"RecordId": 42}})),
            }
        });
        update_profile_with(
            &profile,
            &profile.domains,
            &addresses,
            &transport,
            1_551_113_065,
        )
        .expect("tencent modify");
        let requests = transport.requests();
        let modify = requests
            .iter()
            .find(|request| header(request, "X-TC-Action") == Some("ModifyRecord"))
            .expect("modify request");
        let body: Value =
            serde_json::from_slice(modify.body.as_deref().expect("body")).expect("JSON body");
        assert_eq!(body["RecordId"], 42);
        assert_eq!(body["RecordLine"], "电信");
        assert_eq!(body["SubDomain"], "www");

        let transport = FakeTransport::new(|request| {
            let action = header(request, "X-TC-Action").expect("action header");
            match action {
                "DescribeDomain" => {
                    let payload: Value = serde_json::from_slice(
                        request.body.as_deref().expect("tencent request body"),
                    )
                    .expect("tencent JSON body");
                    if payload["Domain"] == "www.example.com" {
                        json_response(
                            200,
                            json!({"Response": {"Error": {"Code": "ResourceNotFound.NoDataOfDomain"}}}),
                        )
                    } else {
                        json_response(
                            200,
                            json!({"Response": {"Domain": {"Name": "example.com"}}}),
                        )
                    }
                }
                "DescribeRecordList" => json_response(
                    200,
                    json!({"Response": {"RecordList": [{"RecordId": 42, "Line": "默认"}]}}),
                ),
                _ => json_response(200, json!({"Response": {}})),
            }
        });
        let absent = Addresses::default();
        update_profile_with(
            &profile,
            &profile.domains,
            &absent,
            &transport,
            1_551_113_065,
        )
        .expect("tencent delete");
        let requests = transport.requests();
        let delete = requests
            .iter()
            .find(|request| header(request, "X-TC-Action") == Some("DeleteRecord"))
            .expect("delete request");
        let body: Value =
            serde_json::from_slice(delete.body.as_deref().expect("body")).expect("JSON body");
        assert_eq!(body["Domain"], "example.com");
        assert_eq!(body["RecordId"], 42);
    }

    #[test]
    fn tencent_authorization_is_deterministic_and_hmac_matches_rfc_vector() {
        let digest = hmac_sha256(&[0x0b; 20], b"Hi There");
        assert_eq!(
            to_hex(&digest),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        assert_eq!(utc_date_from_unix_seconds(1_551_113_065), "2019-02-25");
        assert_eq!(utc_date_from_unix_seconds(0), "1970-01-01");
        let first = tencent_authorization(
            "example-id",
            "example-secret",
            "DescribeDomain",
            r#"{"Domain":"example.com"}"#,
            1_551_113_065,
        );
        let second = tencent_authorization(
            "example-id",
            "example-secret",
            "DescribeDomain",
            r#"{"Domain":"example.com"}"#,
            1_551_113_065,
        );
        assert_eq!(first, second);
        assert!(first.contains("Credential=example-id/2019-02-25/dnspod/tc3_request"));
        assert!(!first.contains("example-secret"));
        let changed = tencent_authorization(
            "example-id",
            "example-secret",
            "DescribeDomain",
            r#"{"Domain":"other.example"}"#,
            1_551_113_065,
        );
        assert_ne!(first, changed);
    }

    #[test]
    fn he_updates_and_clears_records_without_leaking_the_key() {
        let profile = example_profile("he");
        let transport = FakeTransport::new(|_request| response(200, "good 192.0.2.10"));
        let addresses = Addresses {
            ipv4: Some("192.0.2.10".to_owned()),
            ipv6: None,
        };
        update_profile_with(&profile, &profile.domains, &addresses, &transport, 1_000)
            .expect("he update");
        let requests = transport.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].method, "POST");
        let url = url::Url::parse(&requests[0].url).expect("parse request URL");
        assert_eq!(url.host_str(), Some("dyn.dns.he.net"));
        let query: BTreeMap<String, String> = url.query_pairs().into_owned().collect();
        assert_eq!(
            query.get("hostname").map(String::as_str),
            Some("www.example.com")
        );
        assert_eq!(
            query.get("password").map(String::as_str),
            Some("example-secret")
        );
        assert_eq!(query.get("myip").map(String::as_str), Some("192.0.2.10"));

        let transport = FakeTransport::new(|_request| response(200, "badauth"));
        let error = update_profile_with(&profile, &profile.domains, &addresses, &transport, 1_000)
            .expect_err("bad auth");
        assert!(error.contains("he_badauth"), "{error}");
        assert!(!error.contains("example-secret"), "{error}");

        let mut profile = example_profile("he");
        profile.enable_ipv4 = false;
        profile.enable_ipv6 = true;
        let transport = FakeTransport::new(|_request| response(200, "nochg ::1"));
        update_profile_with(
            &profile,
            &profile.domains,
            &Addresses::default(),
            &transport,
            1_000,
        )
        .expect("he clear");
        let requests = transport.requests();
        let url = url::Url::parse(&requests[0].url).expect("parse request URL");
        let query: BTreeMap<String, String> = url.query_pairs().into_owned().collect();
        assert_eq!(query.get("myip").map(String::as_str), Some("::1"));
    }

    #[test]
    fn dummy_provider_performs_no_requests() {
        let profile = example_profile("dummy");
        let transport = FakeTransport::new(|_request| response(200, "unexpected"));
        update_profile_with(
            &profile,
            &profile.domains,
            &Addresses {
                ipv4: Some("192.0.2.10".to_owned()),
                ipv6: None,
            },
            &transport,
            1_000,
        )
        .expect("dummy update");
        assert!(transport.requests().is_empty());
    }
}
