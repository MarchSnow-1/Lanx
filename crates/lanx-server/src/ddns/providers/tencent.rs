// 腾讯云 DNSPod DDNS provider 实现
// Tencent Cloud DNSPod DDNS provider implementation
use super::*;

pub(super) fn update_tencent(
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
pub(super) fn is_tencent_domain_not_found(error: &str) -> bool {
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
pub(super) fn sanitize_api_code(value: &str) -> String {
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
pub(super) fn tencent_authorization(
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

pub(super) fn sha256_hex(value: &str) -> String {
    let digest = Sha256::digest(value.as_bytes());
    to_hex(&digest)
}

pub(super) fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(data);
    mac.finalize().into_bytes().into()
}

pub(super) fn to_hex(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(output, "{byte:02x}");
    }
    output
}

/// 把 Unix 秒时间戳转换为 UTC 日期字符串
/// Convert a Unix timestamp in seconds to a UTC date string
pub(super) fn utc_date_from_unix_seconds(seconds: u64) -> String {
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
