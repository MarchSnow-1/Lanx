// Hurricane Electric DDNS provider 实现
// Hurricane Electric DDNS provider implementation
use super::*;

pub(super) fn update_he(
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
