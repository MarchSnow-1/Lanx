// Webhook DDNS provider 请求构造与执行
// Webhook DDNS provider request construction and execution
use super::*;

pub(super) fn webhook_method(method: u8) -> Result<&'static str, String> {
    match method {
        1 => Ok("GET"),
        2 => Ok("POST"),
        3 => Ok("PATCH"),
        4 => Ok("DELETE"),
        5 => Ok("PUT"),
        _ => Err("invalid_webhook_method".to_owned()),
    }
}

pub(super) fn json_escape_inner(value: &str) -> String {
    let quoted = serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_owned());
    quoted
        .strip_prefix('"')
        .and_then(|text| text.strip_suffix('"'))
        .unwrap_or("")
        .to_owned()
}

/// Webhook 模板占位符的取值
/// Values of the webhook template placeholders
pub(super) struct PlaceholderValues<'a> {
    pub(super) ip: &'a str,
    pub(super) domain: &'a str,
    pub(super) ip_type: &'a str,
    pub(super) record: &'a str,
    pub(super) access_id: &'a str,
    pub(super) access_secret: &'a str,
}

/// 单次扫描替换 Webhook 占位符，避免插入值中的占位符被再次展开
/// Replace webhook placeholders in one scan so placeholders inside inserted values are not expanded again
pub(super) fn replace_placeholders(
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
pub(super) fn build_webhook_request(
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
pub(super) fn is_header_token(value: &str) -> bool {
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

pub(super) fn update_webhook(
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
