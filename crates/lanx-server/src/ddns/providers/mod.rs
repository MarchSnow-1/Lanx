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

mod cloudflare;
mod he;
mod tencent;
#[cfg(test)]
mod tests;
mod webhook;

use cloudflare::update_cloudflare;
use he::update_he;
use tencent::update_tencent;
use webhook::update_webhook;
