//! 后台会话、登录限速与管理员凭据校验
//! 会话表只保存会话 id 的 SHA-256 摘要，内存中的会话与失败记录都有固定容量上限
//!
//! Dashboard sessions, login rate limiting and admin credential verification
//! The session table stores only the SHA-256 digest of each session id, and both the in-memory sessions and failure records have fixed capacity limits

use std::collections::HashMap;
use std::fmt;
use std::net::IpAddr;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};

#[cfg(test)]
use argon2::Algorithm;
use argon2::Argon2;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
#[cfg(test)]
use argon2::{Params, Version};
use lanx_proto::{constant_time_eq, token_digest};

/// 会话 Cookie 的名称
/// Name of the session cookie
pub const SESSION_COOKIE_NAME: &str = "lanx_session";

/// 会话 id 的随机字节数，十六进制表示为 64 个字符
/// Number of random bytes in a session id, represented as 64 hexadecimal characters
pub const SESSION_ID_BYTES: usize = 32;

/// 会话表中同时存在的会话数量上限
/// Maximum number of sessions kept in the session table at once
pub const MAX_SESSIONS: usize = 1024;

/// 登录失败计数的窗口长度（60 秒）
/// Length of the login failure counting window (60 seconds)
pub const LOGIN_WINDOW_MS: u64 = 60 * 1000;

/// 一个 IP 在窗口内允许的登录失败次数
/// Number of login failures allowed for one IP within the window
pub const MAX_LOGIN_FAILURES: u32 = 10;

/// 登录失败计数表的条目上限
/// Entry limit of the login failure table
pub const MAX_LIMITER_ENTRIES: usize = 4096;

/// 待完成登录令牌的有效期（5 分钟）
/// Lifetime of a pending login token (5 minutes)
pub const PENDING_LOGIN_TTL_MS: u64 = 5 * 60 * 1000;

/// 同时存在的待完成登录上限
/// Maximum number of pending logins kept at once
pub const MAX_PENDING_LOGINS: usize = 1024;

/// 会话表操作失败的原因
/// Reason a session table operation failed
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionError {
    /// 清理过期项后会话表仍然已满
    /// The session table is still full after expired entries were removed
    Full,
}

/// 一次登录尝试的结果
/// Result of one login attempt
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginOutcome {
    /// 凭据正确，调用方可以创建会话
    /// The credentials matched, so the caller may create a session
    Accepted,
    /// 凭据错误，已记录一次失败
    /// The credentials were wrong and one failure was recorded
    Rejected,
    /// 该 IP 已被限速，或失败记录表已满而拒绝继续比较
    /// The IP is rate limited, or the failure table is full so no comparison is made
    RateLimited,
}

struct Session {
    expires_at_ms: u64,
}

/// 以会话 id 摘要为键的会话表，创建与查找时都会清理过期项；挂载 `Store` 时持久化到数据库以支持重启保留与多副本共享
/// Session table keyed by session id digest; persists to `Store` when attached so restarts and multi-replica deployments share sessions
pub struct SessionStore {
    sessions: Mutex<HashMap<[u8; 32], Session>>,
    store: Option<Arc<dyn lanx_db::Store>>,
    ttl_ms: u64,
}

impl SessionStore {
    /// 使用以秒计的会话有效期创建内存会话表
    /// Create an in-memory session table with a lifetime given in seconds
    pub fn new(ttl_seconds: u64) -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
            store: None,
            ttl_ms: ttl_seconds.saturating_mul(1000),
        }
    }

    /// 创建持久化到 `Store` 的会话表（SQLite 单机重启不掉线、MySQL 多副本共享）
    /// Create a session table backed by `Store` (survives single-node restarts and is shared across replicas)
    pub fn with_store(ttl_seconds: u64, store: Arc<dyn lanx_db::Store>) -> Self {
        let persistent = store.supports_persistent_sessions().then_some(store);
        Self {
            sessions: Mutex::new(HashMap::new()),
            store: persistent,
            ttl_ms: ttl_seconds.saturating_mul(1000),
        }
    }

    /// 会话有效期对应的毫秒数
    /// Session lifetime in milliseconds
    pub fn ttl_ms(&self) -> u64 {
        self.ttl_ms
    }

    /// 为已生成的会话 id 创建会话，表满时在清理过期项后返回 `Full`
    /// Create a session for an already generated session id, returning `Full` after removing expired entries when the table is full
    pub fn create(&self, session_id: &str, now_ms: u64) -> Result<(), SessionError> {
        if !is_valid_session_id(session_id) {
            return Err(SessionError::Full);
        }
        let key = token_digest(session_id);
        let expires_at_ms = now_ms.saturating_add(self.ttl_ms);
        if let Some(store) = self.store.as_ref() {
            return match store.create_session(&key, expires_at_ms, now_ms, MAX_SESSIONS) {
                Ok(true) => Ok(()),
                _ => Err(SessionError::Full),
            };
        }
        let mut sessions = self.lock_sessions();
        remove_expired(&mut sessions, now_ms);
        if sessions.len() >= MAX_SESSIONS {
            return Err(SessionError::Full);
        }
        sessions.insert(key, Session { expires_at_ms });
        Ok(())
    }

    /// 查找仍有效的会话并返回到期时间，同时清理所有过期项
    /// Look up a still-valid session and return its expiry time while removing all expired entries
    pub fn lookup(&self, session_id: &str, now_ms: u64) -> Option<u64> {
        if !is_valid_session_id(session_id) {
            return None;
        }
        let key = token_digest(session_id);
        if let Some(store) = self.store.as_ref() {
            return store.lookup_session(&key, now_ms).ok().flatten();
        }
        let mut sessions = self.lock_sessions();
        remove_expired(&mut sessions, now_ms);
        sessions.get(&key).map(|session| session.expires_at_ms)
    }

    /// 删除会话，返回被删除的会话是否存在
    /// Remove a session and return whether it existed
    pub fn remove(&self, session_id: &str) -> bool {
        if !is_valid_session_id(session_id) {
            return false;
        }
        let key = token_digest(session_id);
        if let Some(store) = self.store.as_ref() {
            return store.delete_session(&key).unwrap_or(false);
        }
        self.lock_sessions().remove(&key).is_some()
    }

    /// 清空全部会话（修改或重置管理员密码时调用）
    /// Clear all sessions (called on admin password change or reset)
    pub fn clear(&self) {
        if let Some(store) = self.store.as_ref() {
            let _ = store.clear_sessions();
        }
        self.lock_sessions().clear();
    }

    /// 当前会话表中的条目数，供测试检查容量行为
    /// Number of entries in the session table, used by tests to check capacity behavior
    #[cfg(test)]
    fn len(&self) -> usize {
        self.lock_sessions().len()
    }

    fn lock_sessions(&self) -> MutexGuard<'_, HashMap<[u8; 32], Session>> {
        self.sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// 待完成登录令牌保存的状态
/// State kept for a pending login token
#[derive(Debug, Clone, Copy)]
pub struct PendingLoginState {
    /// 该令牌是否已经完成通行密钥验证
    /// Whether the token has already completed Passkey verification
    pub passkey_verified: bool,
}

struct PendingLogin {
    expires_at_ms: u64,
    peer: IpAddr,
    passkey_verified: bool,
}

/// 待完成登录表操作失败的原因
/// Reason a pending login table operation failed
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingLoginError {
    /// 清理过期项后待完成登录表仍然已满
    /// The pending login table is still full after expired entries were removed
    Full,
}

/// 以令牌摘要为键的待完成登录表，令牌绑定来源 IP 并带 TTL 与容量上限
/// Pending login table keyed by token digest; tokens are bound to the source IP and have a TTL and capacity limit
pub struct PendingLoginStore {
    entries: Mutex<HashMap<[u8; 32], PendingLogin>>,
    ttl_ms: u64,
}

impl Default for PendingLoginStore {
    fn default() -> Self {
        Self::new()
    }
}

impl PendingLoginStore {
    /// 创建一个空的待完成登录表
    /// Create an empty pending login table
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            ttl_ms: PENDING_LOGIN_TTL_MS,
        }
    }

    /// 记录一个待完成登录令牌，表满时在清理过期项后返回 `Full`
    /// Record a pending login token, returning `Full` after removing expired entries when the table is full
    pub fn create(
        &self,
        token: &str,
        peer: IpAddr,
        now_ms: u64,
        passkey_verified: bool,
    ) -> Result<(), PendingLoginError> {
        if !is_valid_token(token) {
            return Err(PendingLoginError::Full);
        }
        let mut entries = self.lock_entries();
        entries.retain(|_, entry| entry.expires_at_ms > now_ms);
        if entries.len() >= MAX_PENDING_LOGINS {
            return Err(PendingLoginError::Full);
        }
        entries.insert(
            token_digest(token),
            PendingLogin {
                expires_at_ms: now_ms.saturating_add(self.ttl_ms),
                peer,
                passkey_verified,
            },
        );
        Ok(())
    }

    /// 查找仍有效且来源 IP 匹配的待完成登录状态
    /// Look up a still-valid pending login state whose source IP matches
    pub fn lookup(&self, token: &str, peer: IpAddr, now_ms: u64) -> Option<PendingLoginState> {
        if !is_valid_token(token) {
            return None;
        }
        let mut entries = self.lock_entries();
        entries.retain(|_, entry| entry.expires_at_ms > now_ms);
        entries
            .get(&token_digest(token))
            .filter(|entry| entry.peer == peer)
            .map(|entry| PendingLoginState {
                passkey_verified: entry.passkey_verified,
            })
    }

    /// 把仍有效且来源 IP 匹配的令牌标记为已完成通行密钥验证
    /// Mark a still-valid token with a matching source IP as having completed Passkey verification
    pub fn mark_passkey_verified(&self, token: &str, peer: IpAddr, now_ms: u64) -> bool {
        if !is_valid_token(token) {
            return false;
        }
        let mut entries = self.lock_entries();
        entries.retain(|_, entry| entry.expires_at_ms > now_ms);
        let Some(entry) = entries.get_mut(&token_digest(token)) else {
            return false;
        };
        if entry.peer != peer {
            return false;
        }
        entry.passkey_verified = true;
        true
    }

    /// 删除待完成登录令牌，返回该令牌是否存在
    /// Remove a pending login token and return whether it existed
    pub fn remove(&self, token: &str) -> bool {
        if !is_valid_token(token) {
            return false;
        }
        self.lock_entries().remove(&token_digest(token)).is_some()
    }

    fn lock_entries(&self) -> MutexGuard<'_, HashMap<[u8; 32], PendingLogin>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn remove_expired(sessions: &mut HashMap<[u8; 32], Session>, now_ms: u64) {
    sessions.retain(|_, session| session.expires_at_ms > now_ms);
}

/// 判断字符串是否是 64 位小写十六进制的随机令牌
/// Check whether a string is a random token of 64 lowercase hexadecimal characters
pub fn is_valid_token(value: &str) -> bool {
    value.len() == SESSION_ID_BYTES * 2
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// 判断字符串是否是 64 位小写十六进制的会话 id
/// Check whether a string is a session id of 64 lowercase hexadecimal characters
pub fn is_valid_session_id(value: &str) -> bool {
    is_valid_token(value)
}

fn generate_hex_token() -> Result<String, getrandom::Error> {
    let mut bytes = [0u8; SESSION_ID_BYTES];
    getrandom::fill(&mut bytes)?;
    let mut encoded = String::with_capacity(SESSION_ID_BYTES * 2);
    for byte in bytes {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        encoded.push(char::from(HEX[usize::from(byte >> 4)]));
        encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    Ok(encoded)
}

/// 生成 32 字节 CSPRNG 随机会话 id 并编码为 64 位小写十六进制
/// Generate a 32-byte CSPRNG session id and encode it as 64 lowercase hexadecimal characters
pub fn generate_session_id() -> Result<String, getrandom::Error> {
    generate_hex_token()
}

/// 生成待完成登录阶段使用的随机令牌，格式与会话 id 相同
/// Generate a random token for a pending login stage, using the same format as a session id
pub fn generate_login_token() -> Result<String, getrandom::Error> {
    generate_hex_token()
}

/// 把剩余毫秒换算为向上取整的剩余秒数，保证仍有效的会话不会显示为 0 秒
/// Convert remaining milliseconds into rounded-up remaining seconds so a still-valid session does not show 0 seconds
pub fn remaining_seconds(expires_at_ms: u64, now_ms: u64) -> u64 {
    expires_at_ms.saturating_sub(now_ms).div_ceil(1000)
}

/// 构造登录成功时的 `Set-Cookie` 值，TLS 请求额外带 `Secure`
/// Build the `Set-Cookie` value for a successful login, adding `Secure` for TLS requests
pub fn session_cookie_value(session_id: &str, ttl_seconds: u64, is_tls: bool) -> String {
    let secure = if is_tls { "; Secure" } else { "" };
    format!(
        "{SESSION_COOKIE_NAME}={session_id}; Path=/; HttpOnly; SameSite=Strict; Max-Age={ttl_seconds}{secure}"
    )
}

/// 构造清除会话 Cookie 时的 `Set-Cookie` 值，TLS 请求额外带 `Secure`
/// Build the `Set-Cookie` value that clears the session cookie, adding `Secure` for TLS requests
pub fn clear_cookie_value(is_tls: bool) -> String {
    let secure = if is_tls { "; Secure" } else { "" };
    format!("{SESSION_COOKIE_NAME}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0{secure}")
}

/// 从若干 Cookie 请求头值中取出第一个格式合法的会话 id，忽略同名但格式非法的值
/// Extract the first well-formed session id from Cookie request header values, ignoring malformed values with the same name
pub fn extract_session_id<'a>(cookie_values: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    for header in cookie_values {
        for part in header.split(';') {
            let Some((name, value)) = part.split_once('=') else {
                continue;
            };
            if name.trim() != SESSION_COOKIE_NAME {
                continue;
            }
            let value = value.trim();
            if is_valid_session_id(value) {
                return Some(value);
            }
        }
    }
    None
}

/// 同时允许执行的 Argon2id 计算上限，限制并发登录或改密时的瞬时内存峰值（约 2 × 19 MiB）
/// Maximum concurrent Argon2id operations, bounding the transient memory peak during concurrent logins or password updates (about 2 x 19 MiB)
const MAX_CONCURRENT_ARGON2: usize = 2;

struct Argon2Limiter {
    active: Mutex<usize>,
    available: Condvar,
}

struct Argon2Guard(&'static Argon2Limiter);

impl Drop for Argon2Guard {
    fn drop(&mut self) {
        let mut active = self.0.active.lock().unwrap_or_else(|e| e.into_inner());
        *active = active.saturating_sub(1);
        self.0.available.notify_one();
    }
}

fn acquire_argon2_slot() -> Argon2Guard {
    static LIMITER: OnceLock<Argon2Limiter> = OnceLock::new();
    let limiter = LIMITER.get_or_init(|| Argon2Limiter {
        active: Mutex::new(0),
        available: Condvar::new(),
    });
    let mut active = limiter.active.lock().unwrap_or_else(|e| e.into_inner());
    while *active >= MAX_CONCURRENT_ARGON2 {
        active = limiter
            .available
            .wait(active)
            .unwrap_or_else(|e| e.into_inner());
    }
    *active += 1;
    Argon2Guard(limiter)
}

/// 管理员用户名与 Argon2id 口令哈希，未配置时登录不可用
/// Admin username and Argon2id password hash; login is unavailable when they are not configured
pub struct AdminCredentials {
    username: Option<String>,
    password_hash: Option<String>,
}

impl AdminCredentials {
    /// 从配置值构建管理员凭据，两项都缺失时表示未配置
    /// Build admin credentials from configured values; both being absent means not configured
    pub fn from_config(username: Option<&str>, password_hash: Option<&str>) -> Self {
        Self {
            username: username.map(str::to_owned),
            password_hash: password_hash.map(str::to_owned),
        }
    }

    /// 是否同时配置了用户名与口令哈希
    /// Whether both the username and the password hash are configured
    pub fn is_configured(&self) -> bool {
        self.username.is_some() && self.password_hash.is_some()
    }

    /// 当前管理员用户名
    /// Current admin username
    pub fn username(&self) -> Option<&str> {
        self.username.as_deref()
    }

    /// 当前管理员口令哈希
    /// Current admin password hash
    pub fn password_hash(&self) -> Option<&str> {
        self.password_hash.as_deref()
    }

    /// 校验候选用户名与口令，用户名比较与 Argon2 校验都会执行
    /// Verify a candidate username and password, running both the username comparison and the Argon2 check
    pub fn verify(&self, username: &str, password: &str) -> bool {
        let (Some(expected_username), Some(expected_hash)) = (&self.username, &self.password_hash)
        else {
            return false;
        };
        let password_ok = PasswordHash::new(expected_hash)
            .map(|parsed| {
                let _slot = acquire_argon2_slot();
                Argon2::default()
                    .verify_password(password.as_bytes(), &parsed)
                    .is_ok()
            })
            .unwrap_or(false);
        let username_ok = constant_time_eq(username.as_bytes(), expected_username.as_bytes());
        username_ok && password_ok
    }
}

impl fmt::Debug for AdminCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AdminCredentials")
            .field("username", &self.username)
            .field(
                "password_hash",
                &self.password_hash.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

/// 判断字符串是否是 Argon2id 的 PHC 字符串
/// Check whether a string is an Argon2id PHC string
pub fn is_valid_admin_password_hash(value: &str) -> bool {
    match PasswordHash::new(value) {
        Ok(hash) => {
            hash.algorithm.as_str() == "argon2id" && hash.salt.is_some() && hash.hash.is_some()
        }
        Err(_) => false,
    }
}

/// 用随机盐把口令哈希为 Argon2id PHC 字符串，随机源失败时返回 None
/// Hash a password with a random salt into an Argon2id PHC string, returning None when the random source fails
pub fn hash_admin_password(password: &str) -> Option<String> {
    let mut salt_bytes = [0u8; 16];
    getrandom::fill(&mut salt_bytes).ok()?;
    let salt = SaltString::encode_b64(&salt_bytes).ok()?;
    let _slot = acquire_argon2_slot();
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .ok()
        .map(|hash| hash.to_string())
}

/// 测试用低成本 Argon2id 哈希，参数写进 PHC 字符串后校验仍按该参数执行
/// Low-cost Argon2id hash for tests; the parameters are embedded in the PHC string and verification follows them
#[cfg(test)]
pub(crate) fn example_admin_hash() -> &'static str {
    use std::sync::OnceLock;

    static HASH: OnceLock<String> = OnceLock::new();
    HASH.get_or_init(|| {
        let params = Params::new(8, 1, 1, None).expect("example Argon2 parameters");
        let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
        let salt = SaltString::encode_b64(b"example-salt-16").expect("example salt");
        argon
            .hash_password(b"example-password", &salt)
            .expect("example password hash")
            .to_string()
    })
}

struct FailureRecord {
    window_start_ms: u64,
    count: u32,
    pending: u32,
}

/// 按对端 IP 计数的登录失败限速表
/// Login failure rate-limit table counted per peer IP
pub struct LoginLimiter {
    entries: Mutex<HashMap<IpAddr, FailureRecord>>,
}

impl LoginLimiter {
    /// 创建空的失败计数表
    /// Create an empty failure table
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// 先在短临界区内预留一次尝试并检查限速，再在锁外执行 Argon2 校验，最后回到锁内记录结果
    /// 失败表清理过期项后仍然已满且该 IP 没有记录时按限速处理，不执行校验
    ///
    /// Reserve one attempt and check the limit inside a short critical section, run Argon2 outside the lock, then record the result under the lock again
    /// When the failure table is still full after removing expired entries and the IP has no record, the attempt is treated as rate limited without verification
    pub fn attempt(
        &self,
        admin: &AdminCredentials,
        peer: IpAddr,
        now_ms: u64,
        username: &str,
        password: &str,
    ) -> LoginOutcome {
        self.attempt_using(peer, now_ms, || admin.verify(username, password))
    }

    fn attempt_using(
        &self,
        peer: IpAddr,
        now_ms: u64,
        verify: impl FnOnce() -> bool,
    ) -> LoginOutcome {
        {
            let mut entries = self.lock_entries();
            entries.retain(|_, record| {
                now_ms.saturating_sub(record.window_start_ms) < LOGIN_WINDOW_MS
            });
            if let Some(record) = entries.get(&peer)
                && record.count.saturating_add(record.pending) >= MAX_LOGIN_FAILURES
            {
                return LoginOutcome::RateLimited;
            }
            if !entries.contains_key(&peer) && entries.len() >= MAX_LIMITER_ENTRIES {
                return LoginOutcome::RateLimited;
            }
            let record = entries.entry(peer).or_insert(FailureRecord {
                window_start_ms: now_ms,
                count: 0,
                pending: 0,
            });
            record.pending = record.pending.saturating_add(1);
        }

        let verified = verify();

        let mut entries = self.lock_entries();
        if verified {
            entries.remove(&peer);
            return LoginOutcome::Accepted;
        }
        match entries.get_mut(&peer) {
            Some(record) => {
                record.pending = record.pending.saturating_sub(1);
                record.count = record.count.saturating_add(1);
            }
            None => {
                entries.insert(
                    peer,
                    FailureRecord {
                        window_start_ms: now_ms,
                        count: 1,
                        pending: 0,
                    },
                );
            }
        }
        LoginOutcome::Rejected
    }

    fn lock_entries(&self) -> MutexGuard<'_, HashMap<IpAddr, FailureRecord>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Default for LoginLimiter {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for LoginLimiter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f.debug_struct("LoginLimiter")
            .field("entries", &entries.len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    use super::{
        AdminCredentials, LOGIN_WINDOW_MS, LoginLimiter, LoginOutcome, MAX_LIMITER_ENTRIES,
        MAX_LOGIN_FAILURES, MAX_SESSIONS, PENDING_LOGIN_TTL_MS, PendingLoginStore, SessionError,
        SessionStore, clear_cookie_value, example_admin_hash, extract_session_id,
        generate_session_id, is_valid_admin_password_hash, is_valid_session_id, remaining_seconds,
        session_cookie_value,
    };

    const ADMIN_USERNAME: &str = "example";
    const ADMIN_PASSWORD: &str = "example-password";
    const WRONG_PASSWORD: &str = "example-wrong-password";

    fn admin() -> AdminCredentials {
        AdminCredentials::from_config(Some(ADMIN_USERNAME), Some(example_admin_hash()))
    }

    fn ip(last: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(192, 0, 2, last))
    }

    fn session_id(fill: u8) -> String {
        format!("{fill:02x}").repeat(32)
    }

    #[test]
    fn pending_login_tokens_bind_peer_and_expire() {
        let store = PendingLoginStore::new();
        let token = session_id(0x11);
        store
            .create(&token, ip(1), 1_000, false)
            .expect("create a pending login");
        let state = store
            .lookup(&token, ip(1), 2_000)
            .expect("the pending login should exist");
        assert!(!state.passkey_verified);
        assert!(store.lookup(&token, ip(2), 2_000).is_none());
        assert!(!store.mark_passkey_verified(&token, ip(2), 2_000));
        assert!(store.mark_passkey_verified(&token, ip(1), 2_000));
        assert!(
            store
                .lookup(&token, ip(1), 2_000)
                .expect("the pending login should exist")
                .passkey_verified
        );
        assert!(store.remove(&token));
        assert!(store.lookup(&token, ip(1), 3_000).is_none());
        store
            .create(&token, ip(1), 3_000, false)
            .expect("create an expired pending login");
        assert!(
            store
                .lookup(&token, ip(1), 3_000 + PENDING_LOGIN_TTL_MS)
                .is_none()
        );
    }

    #[test]
    fn generates_lowercase_hex_session_ids() {
        let first = generate_session_id().expect("random session id");
        let second = generate_session_id().expect("random session id");
        assert_eq!(first.len(), 64);
        assert!(is_valid_session_id(&first));
        assert!(
            first
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        );
        assert_ne!(first, second);
        assert!(!is_valid_session_id(&first.to_uppercase()));
        assert!(!is_valid_session_id(&first[..63]));
        assert!(!is_valid_session_id(""));
    }

    #[test]
    fn creates_looks_up_and_removes_sessions() {
        let store = SessionStore::new(300);
        let id = session_id(0xab);
        assert_eq!(store.create(&id, 1_000), Ok(()));
        assert_eq!(store.lookup(&id, 1_000), Some(301_000));
        assert_eq!(store.lookup(&session_id(0xcd), 1_000), None);
        assert!(store.remove(&id));
        assert_eq!(store.lookup(&id, 1_000), None);
        assert!(!store.remove(&id));
    }

    #[test]
    fn expires_sessions_at_their_deadline() {
        let store = SessionStore::new(300);
        let id = session_id(0x11);
        assert_eq!(store.create(&id, 1_000), Ok(()));
        assert_eq!(store.lookup(&id, 300_999), Some(301_000));
        assert_eq!(store.lookup(&id, 301_000), None);
        assert_eq!(store.len(), 0);
    }

    #[test]
    fn rejects_new_sessions_when_full_but_cleans_expired_ones_first() {
        let store = SessionStore::new(300);
        for index in 0..MAX_SESSIONS {
            let id = format!("{index:064x}");
            assert_eq!(store.create(&id, 1_000), Ok(()), "{index}");
        }
        assert_eq!(store.len(), MAX_SESSIONS);
        assert_eq!(
            store.create(&session_id(0xff), 1_000),
            Err(SessionError::Full)
        );

        let later = 1_000 + 300_000;
        assert_eq!(store.create(&session_id(0xff), later), Ok(()));
        assert_eq!(store.len(), 1);
    }

    #[test]
    fn rounds_remaining_seconds_up() {
        assert_eq!(remaining_seconds(301_000, 1_000), 300);
        assert_eq!(remaining_seconds(301_000, 300_001), 1);
        assert_eq!(remaining_seconds(301_000, 301_000), 0);
        assert_eq!(remaining_seconds(1_000, 2_000), 0);
    }

    #[test]
    fn builds_cookie_values_with_and_without_tls() {
        let id = session_id(0x12);
        assert_eq!(
            session_cookie_value(&id, 43_200, false),
            format!("lanx_session={id}; Path=/; HttpOnly; SameSite=Strict; Max-Age=43200")
        );
        assert_eq!(
            session_cookie_value(&id, 43_200, true),
            format!("lanx_session={id}; Path=/; HttpOnly; SameSite=Strict; Max-Age=43200; Secure")
        );
        assert_eq!(
            clear_cookie_value(false),
            "lanx_session=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0"
        );
        assert_eq!(
            clear_cookie_value(true),
            "lanx_session=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0; Secure"
        );
    }

    #[test]
    fn extracts_only_well_formed_session_cookies() {
        let id = session_id(0x34);
        let header = format!("theme=dark; lanx_session={id}; other=value");
        assert_eq!(
            extract_session_id([header.as_str()].into_iter()),
            Some(id.as_str())
        );

        let malformed = "lanx_session=not-a-session-id";
        assert_eq!(extract_session_id([malformed].into_iter()), None);
        let mixed = format!("lanx_session=bad; lanx_session={id}");
        assert_eq!(
            extract_session_id([mixed.as_str()].into_iter()),
            Some(id.as_str())
        );
        assert_eq!(
            extract_session_id(["theme=dark".to_owned()].iter().map(String::as_str)),
            None
        );
        assert_eq!(extract_session_id(std::iter::empty()), None);
    }

    #[test]
    fn verifies_only_the_configured_admin_credentials() {
        let configured = admin();
        assert!(configured.is_configured());
        assert!(configured.verify(ADMIN_USERNAME, ADMIN_PASSWORD));
        assert!(!configured.verify(ADMIN_USERNAME, WRONG_PASSWORD));
        assert!(!configured.verify("other", ADMIN_PASSWORD));
        assert!(!configured.verify("", ""));

        let unconfigured = AdminCredentials::from_config(None, None);
        assert!(!unconfigured.is_configured());
        assert!(!unconfigured.verify(ADMIN_USERNAME, ADMIN_PASSWORD));
        assert!(!format!("{unconfigured:?}").contains(example_admin_hash()));
        assert!(!format!("{configured:?}").contains(example_admin_hash()));
        assert!(is_valid_admin_password_hash(example_admin_hash()));
        assert!(!is_valid_admin_password_hash("example-password"));
        assert!(!is_valid_admin_password_hash(""));
    }

    #[test]
    fn allows_ten_failures_then_rate_limits_the_ip() {
        let limiter = LoginLimiter::new();
        let admin = admin();
        for attempt in 0..MAX_LOGIN_FAILURES {
            assert_eq!(
                limiter.attempt(&admin, ip(1), 1_000, ADMIN_USERNAME, WRONG_PASSWORD),
                LoginOutcome::Rejected,
                "{attempt}"
            );
        }
        assert_eq!(
            limiter.attempt(&admin, ip(1), 1_000, ADMIN_USERNAME, ADMIN_PASSWORD),
            LoginOutcome::RateLimited
        );
        assert_eq!(
            limiter.attempt(&admin, ip(1), 1_000, ADMIN_USERNAME, WRONG_PASSWORD),
            LoginOutcome::RateLimited
        );
        assert_eq!(
            limiter.attempt(&admin, ip(2), 1_000, ADMIN_USERNAME, ADMIN_PASSWORD),
            LoginOutcome::Accepted
        );
    }

    #[test]
    fn resets_failures_after_success_and_after_the_window() {
        let limiter = LoginLimiter::new();
        let admin = admin();
        for _ in 0..MAX_LOGIN_FAILURES {
            assert_eq!(
                limiter.attempt(&admin, ip(1), 1_000, ADMIN_USERNAME, WRONG_PASSWORD),
                LoginOutcome::Rejected
            );
        }
        assert_eq!(
            limiter.attempt(
                &admin,
                ip(1),
                1_000 + LOGIN_WINDOW_MS,
                ADMIN_USERNAME,
                WRONG_PASSWORD
            ),
            LoginOutcome::Rejected
        );
        assert_eq!(
            limiter.attempt(
                &admin,
                ip(1),
                1_000 + LOGIN_WINDOW_MS,
                ADMIN_USERNAME,
                ADMIN_PASSWORD
            ),
            LoginOutcome::Accepted
        );

        let reset_at = 1_000 + LOGIN_WINDOW_MS;
        for _ in 0..MAX_LOGIN_FAILURES - 1 {
            assert_eq!(
                limiter.attempt(&admin, ip(1), reset_at, ADMIN_USERNAME, WRONG_PASSWORD),
                LoginOutcome::Rejected
            );
        }
        assert_eq!(
            limiter.attempt(&admin, ip(1), reset_at, ADMIN_USERNAME, ADMIN_PASSWORD),
            LoginOutcome::Accepted
        );
        for _ in 0..MAX_LOGIN_FAILURES {
            assert_eq!(
                limiter.attempt(&admin, ip(1), reset_at, ADMIN_USERNAME, WRONG_PASSWORD),
                LoginOutcome::Rejected
            );
        }
        assert_eq!(
            limiter.attempt(&admin, ip(1), reset_at, ADMIN_USERNAME, ADMIN_PASSWORD),
            LoginOutcome::RateLimited
        );
        assert_eq!(
            limiter.attempt(
                &admin,
                ip(1),
                reset_at + LOGIN_WINDOW_MS,
                ADMIN_USERNAME,
                ADMIN_PASSWORD
            ),
            LoginOutcome::Accepted
        );
    }

    #[test]
    fn fails_closed_when_the_failure_table_is_full() {
        let limiter = LoginLimiter::new();
        let admin = admin();
        for index in 0..MAX_LIMITER_ENTRIES {
            let peer = IpAddr::V6(Ipv6Addr::from(u128::from(index as u64) + 1));
            assert_eq!(
                limiter.attempt(&admin, peer, 1_000, ADMIN_USERNAME, WRONG_PASSWORD),
                LoginOutcome::Rejected
            );
        }
        let fresh = IpAddr::V6(Ipv6Addr::from(0xffff_ffff_ffff_ffff));
        assert_eq!(
            limiter.attempt(&admin, fresh, 1_000, ADMIN_USERNAME, ADMIN_PASSWORD),
            LoginOutcome::RateLimited
        );
        assert_eq!(
            limiter.attempt(&admin, fresh, 1_000, ADMIN_USERNAME, WRONG_PASSWORD),
            LoginOutcome::RateLimited
        );
        let existing = IpAddr::V6(Ipv6Addr::from(1));
        assert_eq!(
            limiter.attempt(&admin, existing, 1_000, ADMIN_USERNAME, WRONG_PASSWORD),
            LoginOutcome::Rejected
        );
        assert_eq!(
            limiter.attempt(
                &admin,
                fresh,
                1_000 + LOGIN_WINDOW_MS,
                ADMIN_USERNAME,
                ADMIN_PASSWORD
            ),
            LoginOutcome::Accepted
        );
    }

    #[test]
    fn runs_credential_verification_outside_the_limiter_lock() {
        let limiter = LoginLimiter::new();
        let outcome = limiter.attempt_using(ip(1), 1_000, || limiter.entries.try_lock().is_ok());
        assert_eq!(outcome, LoginOutcome::Accepted);
    }
}
