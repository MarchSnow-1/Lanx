use std::collections::BTreeMap;
use std::sync::Mutex;

use lanx_db::DdnsProfile;
use serde_json::{Value, json};

use super::tencent::{hmac_sha256, tencent_authorization, to_hex, utc_date_from_unix_seconds};
use super::webhook::{
    PlaceholderValues, build_webhook_request, json_escape_inner, replace_placeholders,
};
use super::{
    Addresses, DdnsTransport, OutboundRequest, OutboundResponse, domain_suffixes, relative_name,
    update_profile_with,
};

type FakeResponder =
    Box<dyn Fn(&OutboundRequest) -> Result<OutboundResponse, String> + Send + Sync>;

struct FakeTransport {
    requests: Mutex<Vec<OutboundRequest>>,
    responder: FakeResponder,
}

impl FakeTransport {
    fn new(
        responder: impl Fn(&OutboundRequest) -> Result<OutboundResponse, String> + Send + Sync + 'static,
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
        ipv4_match: String::new(),
        ipv6_source: "egress".to_owned(),
        ipv6_interface: String::new(),
        ipv6_match: String::new(),
        notify_success_group_id: String::new(),
        notify_failure_group_id: String::new(),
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
    let transport =
        FakeTransport::new(|_request| json_response(200, json!({"success": true, "result": []})));
    let addresses = Addresses {
        ipv4: Some("192.0.2.10".to_owned()),
        ipv6: None,
    };
    let error = update_profile_with(&profile, &profile.domains, &addresses, &transport, 1_000)
        .expect_err("zone not found");
    assert!(error.contains("cloudflare_zone_not_found"), "{error}");
    assert!(!error.contains("example-secret"), "{error}");

    let transport =
        FakeTransport::new(|_request| json_response(403, json!({"success": false, "errors": []})));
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
                let payload: Value =
                    serde_json::from_slice(request.body.as_deref().expect("tencent request body"))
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
                let payload: Value =
                    serde_json::from_slice(request.body.as_deref().expect("tencent request body"))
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
