//! 多因素认证（MFA）模块：实现 TOTP（RFC 6238）、Passkey（WebAuthn ES256/P-256）与认证策略持久化
//! 所有敏感配置均保存在保留的 settings 键中，不通过公开配置或常规设置接口暴露
//!
//! Multi-factor authentication (MFA) module implementing TOTP (RFC 6238), Passkey (WebAuthn ES256/P-256), and auth policy persistence
//! All sensitive configuration is stored under reserved settings keys and is not exposed through public config or regular settings endpoints

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use lanx_db::Store;
use ring::digest::{SHA256, digest};
use ring::hmac;
use ring::signature::{ECDSA_P256_SHA256_ASN1, UnparsedPublicKey};
use serde::{Deserialize, Serialize};

/// 保留的设置键：TOTP 密钥（Base32 编码）
/// Reserved settings key for the TOTP secret (Base32-encoded)
pub const TOTP_SECRET_SETTING_KEY: &str = "__lanx_totp_secret";

/// 保留的设置键：TOTP 是否启用
/// Reserved settings key for whether TOTP is enabled
pub const TOTP_ENABLED_SETTING_KEY: &str = "__lanx_totp_enabled";

/// 保留的设置键：已注册 Passkey 列表（JSON）
/// Reserved settings key for the registered Passkey list (JSON)
pub const PASSKEYS_SETTING_KEY: &str = "__lanx_passkeys_json";

/// 保留的设置键：多因素认证策略（JSON）
/// Reserved settings key for the multi-factor authentication policy (JSON)
pub const AUTH_POLICY_SETTING_KEY: &str = "__lanx_auth_policy_json";

/// TOTP 时间步长（秒）
/// TOTP time step in seconds
const TOTP_PERIOD_SECONDS: u64 = 30;

/// TOTP 验证码位数
/// Number of digits in a TOTP code
const TOTP_DIGITS: u32 = 6;

/// TOTP 校验在前后各一个时间步之外额外容忍的秒数
/// Extra seconds of TOTP tolerance beyond the adjacent 30-second steps
const TOTP_WINDOW_MARGIN_SECONDS: u64 = 5;

/// TOTP 密钥随机字节长度
/// Random byte length of a TOTP secret
const TOTP_SECRET_BYTES: usize = 20;

/// WebAuthn 挑战有效期（5 分钟）
/// WebAuthn challenge TTL (5 minutes)
const CHALLENGE_TTL_MS: u64 = 5 * 60 * 1000;

/// 内存中最多保留的未消费挑战数量
/// Maximum number of pending challenges kept in memory
const MAX_CHALLENGES: usize = 1024;

/// WebAuthn 挑战用途
/// Purpose of a WebAuthn challenge
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChallengeKind {
    Login,
    Register,
}

#[derive(Debug, Clone)]
struct PendingChallenge {
    kind: ChallengeKind,
    rp_id: String,
    created_at_ms: u64,
}

/// 单次使用的 WebAuthn 挑战存储，带 TTL 与容量上限
/// Single-use WebAuthn challenge store with TTL and capacity bound
pub struct ChallengeStore {
    entries: Mutex<HashMap<String, PendingChallenge>>,
}

impl Default for ChallengeStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ChallengeStore {
    /// 创建一个空的挑战存储
    /// Create an empty challenge store
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// 生成并记录一个随机挑战，返回 Base64URL 编码的挑战字符串
    /// Generate and record a random challenge, returning the Base64URL-encoded challenge string
    pub fn issue(
        &self,
        kind: ChallengeKind,
        rp_id: &str,
        now_ms: u64,
    ) -> Result<String, &'static str> {
        let mut raw = [0u8; 32];
        getrandom::fill(&mut raw).map_err(|_| "rng_failed")?;
        let challenge = base64url_encode(&raw);

        let mut guard = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.retain(|_, entry| now_ms.saturating_sub(entry.created_at_ms) <= CHALLENGE_TTL_MS);
        if guard.len() >= MAX_CHALLENGES {
            // 达到上限时移除最旧一条，保证新挑战可用
            // Evict the oldest entry when full so new challenges can still be issued
            if let Some(oldest_key) = guard
                .iter()
                .min_by_key(|(_, entry)| entry.created_at_ms)
                .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest_key);
            }
        }
        guard.insert(
            challenge.clone(),
            PendingChallenge {
                kind,
                rp_id: rp_id.to_owned(),
                created_at_ms: now_ms,
            },
        );
        Ok(challenge)
    }

    /// 消费并校验挑战，成功时返回对应的 rp_id
    /// Consume and validate a challenge, returning its rp_id on success
    pub fn consume(&self, challenge: &str, kind: ChallengeKind, now_ms: u64) -> Option<String> {
        let mut guard = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.retain(|_, entry| now_ms.saturating_sub(entry.created_at_ms) <= CHALLENGE_TTL_MS);
        let entry = guard.remove(challenge)?;
        if entry.kind == kind && now_ms.saturating_sub(entry.created_at_ms) <= CHALLENGE_TTL_MS {
            Some(entry.rp_id)
        } else {
            None
        }
    }
}

/// 持久化存储的 Passkey 记录
/// Persisted Passkey record
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredPasskey {
    pub id: String,
    pub name: String,
    pub credential_id_b64: String,
    pub public_key_b64: String,
    pub sign_count: u32,
    pub created_at_ms: u64,
    pub last_used_at_ms: Option<u64>,
}

/// 多因素认证策略
/// Multi-factor authentication policy
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthPolicy {
    pub require_password: bool,
    pub require_totp: bool,
    pub require_passkey: bool,
}

impl Default for AuthPolicy {
    fn default() -> Self {
        Self {
            require_password: true,
            require_totp: false,
            require_passkey: false,
        }
    }
}

impl AuthPolicy {
    /// 校验策略是否合法：至少启用一种认证方式，且所需因素已配置
    /// Validate policy invariants: at least one factor is required and required factors are configured
    pub fn validate(&self, totp_enabled: bool, passkey_count: usize) -> Result<(), &'static str> {
        if !self.require_password && !self.require_totp && !self.require_passkey {
            return Err("at_least_one_factor_required");
        }
        if self.require_totp && !totp_enabled {
            return Err("totp_not_enabled");
        }
        if self.require_passkey && passkey_count == 0 {
            return Err("passkey_not_configured");
        }
        Ok(())
    }
}

/// 从 Store 加载 TOTP 启用状态
/// Load TOTP enabled flag from the Store
pub fn load_totp_enabled(store: &dyn Store) -> bool {
    store
        .setting(TOTP_ENABLED_SETTING_KEY)
        .ok()
        .flatten()
        .is_some_and(|v| v == "true")
}

/// 从 Store 加载 TOTP 密钥（Base32）
/// Load TOTP secret (Base32) from the Store
pub fn load_totp_secret(store: &dyn Store) -> Option<String> {
    store.setting(TOTP_SECRET_SETTING_KEY).ok().flatten()
}

/// 从 Store 加载已注册的 Passkey 列表
/// Load registered Passkeys from the Store
pub fn load_passkeys(store: &dyn Store) -> Vec<StoredPasskey> {
    store
        .setting(PASSKEYS_SETTING_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<Vec<StoredPasskey>>(&raw).ok())
        .unwrap_or_default()
}

/// 将 Passkey 列表保存到 Store
/// Save Passkey list to the Store
pub fn save_passkeys(
    store: &dyn Store,
    passkeys: &[StoredPasskey],
    now_ms: u64,
) -> Result<(), &'static str> {
    let json = serde_json::to_string(passkeys).map_err(|_| "serialize_failed")?;
    let mut map = BTreeMap::new();
    map.insert(PASSKEYS_SETTING_KEY.to_owned(), json);
    store.set_settings(&map, now_ms).map_err(|_| "store_failed")
}

/// 从 Store 加载认证策略，缺失或损坏时返回默认策略
/// Load authentication policy from the Store, falling back to default when missing or invalid
pub fn load_auth_policy(store: &dyn Store) -> AuthPolicy {
    store
        .setting(AUTH_POLICY_SETTING_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<AuthPolicy>(&raw).ok())
        .unwrap_or_default()
}

/// 将认证策略保存到 Store
/// Save authentication policy to the Store
pub fn save_auth_policy(
    store: &dyn Store,
    policy: AuthPolicy,
    now_ms: u64,
) -> Result<(), &'static str> {
    let json = serde_json::to_string(&policy).map_err(|_| "serialize_failed")?;
    let mut map = BTreeMap::new();
    map.insert(AUTH_POLICY_SETTING_KEY.to_owned(), json);
    store.set_settings(&map, now_ms).map_err(|_| "store_failed")
}

/// 生成随机 20 字节 TOTP 密钥并返回 Base32 编码字符串
/// Generate a random 20-byte TOTP secret and return its Base32-encoded string
pub fn generate_totp_secret() -> Result<String, &'static str> {
    let mut bytes = [0u8; TOTP_SECRET_BYTES];
    getrandom::fill(&mut bytes).map_err(|_| "rng_failed")?;
    Ok(base32_encode(&bytes))
}

/// 构造 `otpauth://totp/Lanx:<username>?secret=<base32>&issuer=Lanx` URI
/// Build an `otpauth://totp/Lanx:<username>?secret=<base32>&issuer=Lanx` URI
pub fn build_otpauth_uri(username: &str, secret_base32: &str) -> String {
    let encoded_user = url_encode_component(username);
    format!("otpauth://totp/Lanx:{encoded_user}?secret={secret_base32}&issuer=Lanx")
}

fn url_encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => {
                out.push('%');
                out.push_str(&format!("{byte:02X}"));
            }
        }
    }
    out
}

/// 计算指定时间步长的 6 位 RFC 6238 TOTP 验证码
/// Compute a 6-digit RFC 6238 TOTP code for the given time step
pub fn compute_totp_at_step(secret: &[u8], step: u64) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, secret);
    let msg = step.to_be_bytes();
    let tag = hmac::sign(&key, &msg);
    let hash = tag.as_ref();
    let offset = (hash[hash.len() - 1] & 0x0f) as usize;
    let bin_code = ((u32::from(hash[offset]) & 0x7f) << 24)
        | (u32::from(hash[offset + 1]) << 16)
        | (u32::from(hash[offset + 2]) << 8)
        | u32::from(hash[offset + 3]);
    let modulo = 10u32.pow(TOTP_DIGITS);
    format!("{:06}", bin_code % modulo)
}

/// 校验 6 位 TOTP 验证码，接受前后各一个 30 秒时间步，并在窗口两侧额外放宽 5 秒
/// Verify a 6-digit TOTP code, accepting one adjacent 30-second step on each side with an extra 5-second margin at both edges
pub fn verify_totp_code(secret_base32: &str, code: &str, unix_seconds: u64) -> bool {
    let trimmed = code.trim();
    if trimmed.len() != TOTP_DIGITS as usize || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let Some(secret) = base32_decode(secret_base32) else {
        return false;
    };
    if secret.is_empty() {
        return false;
    }
    let step = unix_seconds / TOTP_PERIOD_SECONDS;
    let offset = unix_seconds % TOTP_PERIOD_SECONDS;
    let extra_step = if offset < TOTP_WINDOW_MARGIN_SECONDS {
        Some(step.saturating_sub(2))
    } else if offset + TOTP_WINDOW_MARGIN_SECONDS >= TOTP_PERIOD_SECONDS {
        Some(step.saturating_add(2))
    } else {
        None
    };
    let mut matched = false;
    for candidate_step in [
        step.saturating_sub(1),
        step,
        step.saturating_add(1),
        extra_step.unwrap_or(step),
    ] {
        let expected = compute_totp_at_step(&secret, candidate_step);
        if constant_time_eq_bytes(expected.as_bytes(), trimmed.as_bytes()) {
            matched = true;
        }
    }
    matched
}

fn constant_time_eq_bytes(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

const BASE32_ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// RFC 4648 Base32 编码（无填充）
/// RFC 4648 Base32 encoding (unpadded)
pub fn base32_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity((data.len() * 8).div_ceil(5));
    let mut buffer: u32 = 0;
    let mut bits_left: u8 = 0;
    for &byte in data {
        buffer = (buffer << 8) | u32::from(byte);
        bits_left += 8;
        while bits_left >= 5 {
            bits_left -= 5;
            let idx = ((buffer >> bits_left) & 0x1f) as usize;
            out.push(BASE32_ALPHABET[idx] as char);
        }
    }
    if bits_left > 0 {
        let idx = ((buffer << (5 - bits_left)) & 0x1f) as usize;
        out.push(BASE32_ALPHABET[idx] as char);
    }
    out
}

/// RFC 4648 Base32 解码（忽略空白与可选 `=` 填充）
/// RFC 4648 Base32 decoding (ignoring whitespace and optional `=` padding)
pub fn base32_decode(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 5 / 8);
    let mut buffer: u32 = 0;
    let mut bits_left: u8 = 0;
    for ch in input.bytes() {
        if ch == b'=' || ch.is_ascii_whitespace() || ch == b'-' {
            continue;
        }
        let val = match ch.to_ascii_uppercase() {
            b'A'..=b'Z' => ch.to_ascii_uppercase() - b'A',
            b'2'..=b'7' => ch - b'2' + 26,
            _ => return None,
        };
        buffer = (buffer << 5) | u32::from(val);
        bits_left += 5;
        if bits_left >= 8 {
            bits_left -= 8;
            out.push(((buffer >> bits_left) & 0xff) as u8);
        }
    }
    Some(out)
}

/// Base64URL 编码（无填充）
/// Base64URL encoding (unpadded)
pub fn base64url_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        }
    }
    out
}

/// Base64URL 解码（兼容无填充与标准 `+/` 变体）
/// Base64URL decoding (accepts unpadded, padded, and standard `+/` variants)
pub fn base64url_decode(input: &str) -> Option<Vec<u8>> {
    let trimmed = input.trim().trim_end_matches('=');
    if trimmed.is_empty() {
        return Some(Vec::new());
    }
    if trimmed.len() % 4 == 1 {
        return None;
    }
    let mut vals = Vec::with_capacity(trimmed.len());
    for b in trimmed.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        vals.push(v);
    }
    let mut out = Vec::with_capacity(vals.len() * 3 / 4);
    for chunk in vals.chunks(4) {
        let v0 = u32::from(chunk[0]);
        let v1 = u32::from(chunk[1]);
        let v2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let v3 = if chunk.len() > 3 {
            u32::from(chunk[3])
        } else {
            0
        };
        let triple = (v0 << 18) | (v1 << 12) | (v2 << 6) | v3;
        out.push(((triple >> 16) & 0xff) as u8);
        if chunk.len() > 2 {
            out.push(((triple >> 8) & 0xff) as u8);
        }
        if chunk.len() > 3 {
            out.push((triple & 0xff) as u8);
        }
    }
    Some(out)
}

#[derive(Debug, Deserialize)]
struct ClientDataJson {
    #[serde(rename = "type")]
    kind: String,
    challenge: String,
    origin: String,
}

fn verify_client_data(
    client_data_bytes: &[u8],
    expected_type: &str,
    expected_challenge: &str,
    rp_id: &str,
) -> Result<(), &'static str> {
    let parsed: ClientDataJson =
        serde_json::from_slice(client_data_bytes).map_err(|_| "invalid_client_data")?;
    if parsed.kind != expected_type {
        return Err("invalid_client_data_type");
    }
    if !constant_time_eq_bytes(parsed.challenge.as_bytes(), expected_challenge.as_bytes()) {
        return Err("challenge_mismatch");
    }
    let origin = url::Url::parse(&parsed.origin).map_err(|_| "invalid_origin")?;
    if !matches!(origin.scheme(), "https" | "http") {
        return Err("invalid_origin");
    }
    let Some(origin_host) = origin.host_str() else {
        return Err("invalid_origin");
    };
    let origin_host = origin_host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    let rp_id = rp_id
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if origin_host != rp_id && !origin_host.ends_with(&format!(".{rp_id}")) {
        return Err("origin_mismatch");
    }
    Ok(())
}

fn verify_auth_data_rp_and_up(auth_data: &[u8], rp_id: &str) -> Result<u32, &'static str> {
    if auth_data.len() < 37 {
        return Err("invalid_auth_data");
    }
    let expected_rp_hash = digest(&SHA256, rp_id.as_bytes());
    if !constant_time_eq_bytes(&auth_data[..32], expected_rp_hash.as_ref()) {
        return Err("rp_id_mismatch");
    }
    let flags = auth_data[32];
    // UP (User Present) 标志位必须置位
    // User Present (UP) flag bit must be set
    if flags & 0x01 == 0 {
        return Err("user_not_present");
    }
    let sign_count =
        u32::from_be_bytes([auth_data[33], auth_data[34], auth_data[35], auth_data[36]]);
    Ok(sign_count)
}

/// 解析 WebAuthn 注册响应并提取 credential_id 与 65 字节未压缩 SEC1 P-256 公钥
/// Verify a WebAuthn registration response and extract credential_id plus the 65-byte uncompressed SEC1 P-256 public key
pub fn verify_passkey_registration(
    client_data_b64: &str,
    attestation_object_b64: &str,
    expected_challenge: &str,
    rp_id: &str,
) -> Result<(Vec<u8>, Vec<u8>, u32), &'static str> {
    let client_data_bytes = base64url_decode(client_data_b64).ok_or("invalid_client_data_b64")?;
    verify_client_data(
        &client_data_bytes,
        "webauthn.create",
        expected_challenge,
        rp_id,
    )?;

    let attestation_bytes =
        base64url_decode(attestation_object_b64).ok_or("invalid_attestation_b64")?;
    let auth_data = extract_auth_data_from_attestation(&attestation_bytes)?;
    let sign_count = verify_auth_data_rp_and_up(auth_data, rp_id)?;

    // AT (Attested Credential Data) 标志位 0x40 必须置位
    // AT (Attested Credential Data) flag 0x40 must be set
    if auth_data[32] & 0x40 == 0 || auth_data.len() < 55 {
        return Err("missing_attested_credential");
    }
    let cred_len = u16::from_be_bytes([auth_data[53], auth_data[54]]) as usize;
    let cred_end = 55usize.checked_add(cred_len).ok_or("invalid_cred_len")?;
    if auth_data.len() <= cred_end || cred_len == 0 || cred_len > 1024 {
        return Err("invalid_cred_len");
    }
    let credential_id = auth_data[55..cred_end].to_vec();
    let cose_bytes = &auth_data[cred_end..];
    let public_key = parse_cose_p256_public_key(cose_bytes)?;
    Ok((credential_id, public_key, sign_count))
}

/// 校验 WebAuthn 登录签名（ES256 / P-256），成功时返回新的 sign_count
/// Verify a WebAuthn login assertion (ES256 / P-256), returning the new sign_count on success
pub fn verify_passkey_assertion(
    client_data_b64: &str,
    authenticator_data_b64: &str,
    signature_b64: &str,
    expected_challenge: &str,
    rp_id: &str,
    public_key_sec1: &[u8],
) -> Result<u32, &'static str> {
    let client_data_bytes = base64url_decode(client_data_b64).ok_or("invalid_client_data_b64")?;
    verify_client_data(
        &client_data_bytes,
        "webauthn.get",
        expected_challenge,
        rp_id,
    )?;

    let auth_data = base64url_decode(authenticator_data_b64).ok_or("invalid_auth_data_b64")?;
    let sign_count = verify_auth_data_rp_and_up(&auth_data, rp_id)?;

    let signature = base64url_decode(signature_b64).ok_or("invalid_signature_b64")?;
    let client_data_hash = digest(&SHA256, &client_data_bytes);

    let mut signed_payload = Vec::with_capacity(auth_data.len() + 32);
    signed_payload.extend_from_slice(&auth_data);
    signed_payload.extend_from_slice(client_data_hash.as_ref());

    let peer_key = UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, public_key_sec1);
    peer_key
        .verify(&signed_payload, &signature)
        .map_err(|_| "invalid_signature")?;
    Ok(sign_count)
}

// ---------------------------------------------------------------------------
// 极简 CBOR 解析器（仅覆盖 attestationObject 与 COSE P-256 公钥所需子集）
// Minimal CBOR parser (covers only the subset needed for attestationObject and COSE P-256 keys)
// ---------------------------------------------------------------------------

struct CborReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> CborReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn read_u8(&mut self) -> Result<u8, &'static str> {
        let b = *self.data.get(self.pos).ok_or("cbor_eof")?;
        self.pos += 1;
        Ok(b)
    }

    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8], &'static str> {
        let end = self.pos.checked_add(len).ok_or("cbor_overflow")?;
        let slice = self.data.get(self.pos..end).ok_or("cbor_eof")?;
        self.pos = end;
        Ok(slice)
    }

    fn read_uint_arg(&mut self, info: u8) -> Result<u64, &'static str> {
        match info {
            0..=23 => Ok(u64::from(info)),
            24 => Ok(u64::from(self.read_u8()?)),
            25 => {
                let b = self.read_bytes(2)?;
                Ok(u64::from(u16::from_be_bytes([b[0], b[1]])))
            }
            26 => {
                let b = self.read_bytes(4)?;
                Ok(u64::from(u32::from_be_bytes([b[0], b[1], b[2], b[3]])))
            }
            27 => {
                let b = self.read_bytes(8)?;
                Ok(u64::from_be_bytes([
                    b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
                ]))
            }
            _ => Err("cbor_unsupported_arg"),
        }
    }

    fn skip_item(&mut self) -> Result<(), &'static str> {
        let head = self.read_u8()?;
        let major = head >> 5;
        let info = head & 0x1f;
        match major {
            0 | 1 | 7 => {
                if (24..=27).contains(&info) {
                    let _ = self.read_uint_arg(info)?;
                }
                Ok(())
            }
            2 | 3 => {
                let len = self.read_uint_arg(info)? as usize;
                let _ = self.read_bytes(len)?;
                Ok(())
            }
            4 => {
                let len = self.read_uint_arg(info)?;
                for _ in 0..len {
                    self.skip_item()?;
                }
                Ok(())
            }
            5 => {
                let len = self.read_uint_arg(info)?;
                for _ in 0..len {
                    self.skip_item()?;
                    self.skip_item()?;
                }
                Ok(())
            }
            6 => {
                let _ = self.read_uint_arg(info)?;
                self.skip_item()
            }
            _ => Err("cbor_invalid_major"),
        }
    }

    fn read_int(&mut self) -> Result<i64, &'static str> {
        let head = self.read_u8()?;
        let major = head >> 5;
        let info = head & 0x1f;
        let val = self.read_uint_arg(info)?;
        match major {
            0 => i64::try_from(val).map_err(|_| "cbor_int_overflow"),
            1 => {
                let v = i64::try_from(val).map_err(|_| "cbor_int_overflow")?;
                Ok(-1 - v)
            }
            _ => Err("cbor_expected_int"),
        }
    }

    fn read_bstr(&mut self) -> Result<&'a [u8], &'static str> {
        let head = self.read_u8()?;
        if (head >> 5) != 2 {
            return Err("cbor_expected_bstr");
        }
        let len = self.read_uint_arg(head & 0x1f)? as usize;
        self.read_bytes(len)
    }

    fn read_tstr(&mut self) -> Result<&'a str, &'static str> {
        let head = self.read_u8()?;
        if (head >> 5) != 3 {
            return Err("cbor_expected_tstr");
        }
        let len = self.read_uint_arg(head & 0x1f)? as usize;
        let bytes = self.read_bytes(len)?;
        std::str::from_utf8(bytes).map_err(|_| "cbor_invalid_utf8")
    }

    fn read_map_len(&mut self) -> Result<u64, &'static str> {
        let head = self.read_u8()?;
        if (head >> 5) != 5 {
            return Err("cbor_expected_map");
        }
        self.read_uint_arg(head & 0x1f)
    }
}

fn extract_auth_data_from_attestation(attestation: &[u8]) -> Result<&[u8], &'static str> {
    let mut reader = CborReader::new(attestation);
    let len = reader.read_map_len()?;
    for _ in 0..len {
        let key = reader.read_tstr()?;
        if key == "authData" {
            return reader.read_bstr();
        }
        reader.skip_item()?;
    }
    Err("missing_auth_data")
}

fn parse_cose_p256_public_key(cose: &[u8]) -> Result<Vec<u8>, &'static str> {
    let mut reader = CborReader::new(cose);
    let len = reader.read_map_len()?;
    let mut kty: Option<i64> = None;
    let mut alg: Option<i64> = None;
    let mut crv: Option<i64> = None;
    let mut x: Option<&[u8]> = None;
    let mut y: Option<&[u8]> = None;

    for _ in 0..len {
        let key = reader.read_int()?;
        match key {
            1 => kty = Some(reader.read_int()?),
            3 => alg = Some(reader.read_int()?),
            -1 => crv = Some(reader.read_int()?),
            -2 => x = Some(reader.read_bstr()?),
            -3 => y = Some(reader.read_bstr()?),
            _ => reader.skip_item()?,
        }
    }

    if kty != Some(2) || alg != Some(-7) || crv != Some(1) {
        return Err("unsupported_cose_key");
    }
    let (Some(x), Some(y)) = (x, y) else {
        return Err("missing_cose_coordinates");
    };
    if x.len() != 32 || y.len() != 32 {
        return Err("invalid_cose_coordinate_len");
    }
    let mut sec1 = Vec::with_capacity(65);
    sec1.push(0x04);
    sec1.extend_from_slice(x);
    sec1.extend_from_slice(y);
    Ok(sec1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base32_roundtrip_and_totp_rfc6238() {
        let raw = b"12345678901234567890";
        let encoded = base32_encode(raw);
        assert_eq!(encoded, "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
        assert_eq!(base32_decode(&encoded).as_deref(), Some(raw.as_slice()));

        // RFC 6238 测试向量（SHA1, t = 59 -> step = 1 -> 94287082 -> 6位 287082）
        // RFC 6238 test vector (SHA1, t = 59 -> step = 1 -> 94287082 -> 6 digits 287082)
        assert_eq!(compute_totp_at_step(raw, 1), "287082");
        assert!(verify_totp_code(&encoded, "287082", 59));
        // ±1 步长窗口允许相邻步长
        // ±1 step window accepts adjacent steps
        assert!(verify_totp_code(&encoded, "287082", 29));
        assert!(verify_totp_code(&encoded, "287082", 89));
        assert!(!verify_totp_code(&encoded, "000000", 59));
    }

    #[test]
    fn totp_grace_extends_the_adjacent_step_window_by_five_seconds() {
        let raw = b"12345678901234567890";
        let encoded = base32_encode(raw);
        let older = compute_totp_at_step(raw, 0);
        let newer = compute_totp_at_step(raw, 4);
        // 64 秒处于当前时间步的前 5 秒，再往前两步的验证码仍被接受
        // At 64 seconds, within the first 5 seconds of the current step, a code two steps behind is still accepted
        assert!(verify_totp_code(&encoded, &older, 64));
        // 离开前后各一步加 5 秒的余量后不再接受
        // Once past the adjacent steps plus the 5-second margin, the code is rejected
        assert!(!verify_totp_code(&encoded, &older, 65));
        // 85 秒处于当前时间步的后 5 秒，再往前两步的验证码仍被接受
        // At 85 seconds, within the last 5 seconds of the current step, a code two steps ahead is still accepted
        assert!(verify_totp_code(&encoded, &newer, 85));
        assert!(!verify_totp_code(&encoded, &newer, 84));
    }

    #[test]
    fn base64url_roundtrip() {
        let data = b"example-webauthn-payload-123";
        let enc = base64url_encode(data);
        assert_eq!(base64url_decode(&enc).as_deref(), Some(data.as_slice()));
    }

    #[test]
    fn auth_policy_validation_rules() {
        let empty = AuthPolicy {
            require_password: false,
            require_totp: false,
            require_passkey: false,
        };
        assert_eq!(empty.validate(true, 1), Err("at_least_one_factor_required"));

        let need_totp = AuthPolicy {
            require_password: true,
            require_totp: true,
            require_passkey: false,
        };
        assert_eq!(need_totp.validate(false, 0), Err("totp_not_enabled"));
        assert!(need_totp.validate(true, 0).is_ok());

        let need_passkey = AuthPolicy {
            require_password: false,
            require_totp: false,
            require_passkey: true,
        };
        assert_eq!(
            need_passkey.validate(false, 0),
            Err("passkey_not_configured")
        );
        assert!(need_passkey.validate(false, 1).is_ok());
    }

    #[test]
    fn challenge_store_is_single_use_and_respects_ttl() {
        let store = ChallengeStore::new();
        let ch = store
            .issue(ChallengeKind::Login, "example.com", 1_000)
            .unwrap();
        assert_eq!(store.consume(&ch, ChallengeKind::Register, 2_000), None);
        let ch2 = store
            .issue(ChallengeKind::Login, "example.com", 1_000)
            .unwrap();
        assert_eq!(
            store.consume(&ch2, ChallengeKind::Login, 2_000).as_deref(),
            Some("example.com")
        );
        assert_eq!(store.consume(&ch2, ChallengeKind::Login, 2_000), None);
    }

    #[test]
    fn otpauth_uri_format() {
        let uri = build_otpauth_uri("example", "JBSWY3DPEHPK3PXP");
        assert_eq!(
            uri,
            "otpauth://totp/Lanx:example?secret=JBSWY3DPEHPK3PXP&issuer=Lanx"
        );
    }

    #[test]
    fn client_data_origin_must_match_the_relying_party() {
        let challenge = "example-challenge";
        let client_data = |origin: &str| {
            serde_json::json!({
                "type": "webauthn.get",
                "challenge": challenge,
                "origin": origin,
            })
            .to_string()
            .into_bytes()
        };
        assert!(
            verify_client_data(
                &client_data("https://example.com"),
                "webauthn.get",
                challenge,
                "example.com"
            )
            .is_ok()
        );
        assert!(
            verify_client_data(
                &client_data("https://sub.example.com:8443"),
                "webauthn.get",
                challenge,
                "example.com"
            )
            .is_ok()
        );
        assert_eq!(
            verify_client_data(
                &client_data("https://other.example"),
                "webauthn.get",
                challenge,
                "example.com"
            ),
            Err("origin_mismatch")
        );
        assert_eq!(
            verify_client_data(
                &client_data("ftp://example.com"),
                "webauthn.get",
                challenge,
                "example.com"
            ),
            Err("invalid_origin")
        );
    }
}
