// 认证、TOTP 与 Passkey 请求/响应类型及解析辅助函数
// Auth, TOTP, and Passkey DTOs and parsing helpers
use super::*;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LoginRequestBody {
    pub(super) username: Option<String>,
    pub(super) password: Option<String>,
    pub(super) totp_code: Option<String>,
    pub(super) passkey: Option<PasskeyAssertionRequest>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LoginPasswordStepRequest {
    pub(super) username: Option<String>,
    pub(super) password: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LoginPasskeyStepRequest {
    pub(super) login_token: Option<String>,
    pub(super) passkey: Option<PasskeyAssertionRequest>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LoginTotpStepRequest {
    pub(super) login_token: Option<String>,
    pub(super) totp_code: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct LoginStepBody {
    pub(super) ok: bool,
    pub(super) next: &'static str,
    pub(super) login_token: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct PasskeyAssertionRequest {
    pub(super) credential_id: String,
    pub(super) client_data_json: String,
    pub(super) authenticator_data: String,
    pub(super) signature: String,
}

#[derive(Debug, Serialize)]
pub(super) struct AuthMethodsBody {
    pub(super) ok: bool,
    pub(super) require_password: bool,
    pub(super) require_totp: bool,
    pub(super) require_passkey: bool,
    pub(super) totp_enabled: bool,
    pub(super) has_passkey: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PasskeyStartBody {
    pub(super) ok: bool,
    pub(super) challenge: String,
    pub(super) rp_id: String,
    pub(super) allow_credentials: Vec<PasskeyCredentialDescriptor>,
}

#[derive(Debug, Serialize)]
pub(super) struct PasskeyCredentialDescriptor {
    pub(super) id: String,
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
}

#[derive(Debug, Serialize)]
pub(super) struct PasskeyCredentialParam {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) alg: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PasskeyAuthenticatorSelection {
    pub(super) resident_key: &'static str,
    pub(super) user_verification: &'static str,
}

#[derive(Debug, Serialize)]
pub(super) struct PasskeySummary {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) created_at_ms: u64,
    pub(super) last_used_at_ms: Option<u64>,
}

#[derive(Debug, Serialize)]
pub(super) struct AdminSecurityBody {
    pub(super) ok: bool,
    pub(super) totp_enabled: bool,
    pub(super) passkeys: Vec<PasskeySummary>,
    pub(super) auth_policy: AuthPolicy,
}

#[derive(Debug, Serialize)]
pub(super) struct TotpSetupBody {
    pub(super) ok: bool,
    pub(super) secret: String,
    pub(super) otpauth_uri: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct TotpEnableRequest {
    pub(super) code: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct TotpDisableRequest {
    pub(super) password: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct PasskeyRegisterStartRequest {
    pub(super) name: String,
}

#[derive(Debug, Serialize)]
pub(super) struct PasskeyRp {
    pub(super) id: String,
    pub(super) name: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PasskeyUser {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) display_name: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PasskeyRegisterStartBody {
    pub(super) ok: bool,
    pub(super) challenge: String,
    pub(super) rp: PasskeyRp,
    pub(super) user: PasskeyUser,
    pub(super) pub_key_cred_params: Vec<PasskeyCredentialParam>,
    pub(super) timeout: u64,
    pub(super) exclude_credentials: Vec<PasskeyCredentialDescriptor>,
    pub(super) authenticator_selection: PasskeyAuthenticatorSelection,
    pub(super) attestation: &'static str,
}

#[derive(Debug, Deserialize)]
pub(super) struct PasskeyRegisterFinishRequest {
    pub(super) name: String,
    pub(super) client_data_json: String,
    pub(super) attestation_object: String,
}

#[derive(Debug, Serialize)]
pub(super) struct PasskeyRegisterFinishBody {
    pub(super) ok: bool,
    pub(super) passkey: PasskeySummary,
}

#[derive(Debug, Serialize)]
pub(super) struct AuthPolicyBody {
    pub(super) ok: bool,
    pub(super) auth_policy: AuthPolicy,
}

pub(super) fn request_rp_id(request: &HttpRequest) -> String {
    // 反向代理可用 X-Forwarded-Host 传递对外域名，取首个值并按逗号分隔
    // A reverse proxy may pass the external domain via X-Forwarded-Host; take the first comma-separated value
    let host = request
        .header("x-forwarded-host")
        .and_then(|value| value.split(',').next())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| request.header("host"));
    let Some(host) = host else {
        return "localhost".to_owned();
    };
    let trimmed = host.trim();
    if trimmed.starts_with('[') {
        trimmed
            .split(']')
            .next()
            .map(|s| s.trim_start_matches('[').to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "localhost".to_owned())
    } else {
        trimmed
            .split(':')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("localhost")
            .to_owned()
    }
}

pub(super) fn extract_challenge_from_client_data(client_data_b64: &str) -> Option<String> {
    let bytes = base64url_decode(client_data_b64)?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    value
        .get("challenge")
        .and_then(|v| v.as_str())
        .map(str::to_owned)
}
