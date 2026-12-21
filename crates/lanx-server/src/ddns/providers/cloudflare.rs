// Cloudflare DDNS provider 实现
// Cloudflare DDNS provider implementation
use super::*;

pub(super) fn update_cloudflare(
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
