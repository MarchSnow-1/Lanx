//! DDNS 配置的持久化
//! Persistence of DDNS profiles

use rusqlite::{Connection, Row, params};

use crate::error::{DbError, Result};
use crate::sqlite::schema;
use crate::store::DdnsProfile;

/// 按创建时间升序列出全部 DDNS 配置
/// List all DDNS profiles in ascending creation order
pub(super) fn list_profiles(connection: &Connection) -> Result<Vec<DdnsProfile>> {
    let mut statement = connection.prepare(schema::LIST_DDNS_PROFILES)?;
    let mut rows = statement.query([])?;
    let mut profiles = Vec::new();
    while let Some(row) = rows.next()? {
        profiles.push(read_profile(row)?);
    }
    Ok(profiles)
}

/// 写入或更新一个 DDNS 配置，已存在时保留创建时间
/// Insert or update one DDNS profile, keeping the creation time when it exists
pub(super) fn upsert_profile(connection: &Connection, profile: &DdnsProfile) -> Result<()> {
    let domains_json = serde_json::to_string(&profile.domains)?;
    let enable_ipv4 = if profile.enable_ipv4 { 1_i64 } else { 0 };
    let enable_ipv6 = if profile.enable_ipv6 { 1_i64 } else { 0 };
    let max_retries = i64::from(profile.max_retries);
    let webhook_method = i64::from(profile.webhook_method);
    let webhook_request_type = i64::from(profile.webhook_request_type);
    let notify_on_success = if profile.notify_on_success { 1_i64 } else { 0 };
    let notify_on_failure = if profile.notify_on_failure { 1_i64 } else { 0 };
    let created_ms = super::to_i64(profile.created_ms, "created_ms")?;
    let updated_ms = super::to_i64(profile.updated_ms, "updated_ms")?;
    let mut statement = connection.prepare(schema::UPSERT_DDNS_PROFILE)?;
    statement.execute(params![
        profile.id,
        profile.name,
        profile.provider,
        enable_ipv4,
        enable_ipv6,
        max_retries,
        domains_json,
        profile.access_id,
        profile.access_secret,
        profile.webhook_url,
        webhook_method,
        webhook_request_type,
        profile.webhook_request_body,
        profile.webhook_headers,
        profile.ipv4_source,
        profile.ipv4_interface,
        profile.ipv6_source,
        profile.ipv6_interface,
        profile.notification_group_id,
        notify_on_success,
        notify_on_failure,
        created_ms,
        updated_ms,
    ])?;
    Ok(())
}

/// 在一个事务内删除一批 DDNS 配置，返回删除行数
/// Delete a batch of DDNS profiles in one transaction, returning the deleted row count
pub(super) fn delete_profiles(connection: &mut Connection, ids: &[String]) -> Result<u64> {
    if ids.is_empty() {
        return Ok(0);
    }
    let transaction = connection.transaction()?;
    let mut deleted = 0_u64;
    {
        let mut statement = transaction.prepare(schema::DELETE_DDNS_PROFILE)?;
        for id in ids {
            deleted = deleted.saturating_add(u64::try_from(statement.execute([id])?).unwrap_or(0));
        }
    }
    transaction.commit()?;
    Ok(deleted)
}

/// 从查询行读取一个 DDNS 配置
/// Read one DDNS profile from a query row
fn read_profile(row: &Row<'_>) -> Result<DdnsProfile> {
    let domains_json: String = row.get(6)?;
    let domains: Vec<String> =
        serde_json::from_str(&domains_json).map_err(|_| DbError::CorruptData {
            context: "ddns_profiles.domains_json",
        })?;
    let enable_ipv4: i64 = row.get(3)?;
    let enable_ipv6: i64 = row.get(4)?;
    let max_retries: i64 = row.get(5)?;
    let webhook_method: i64 = row.get(10)?;
    let webhook_request_type: i64 = row.get(11)?;
    let notify_on_success: i64 = row.get(19)?;
    let notify_on_failure: i64 = row.get(20)?;
    Ok(DdnsProfile {
        id: row.get(0)?,
        name: row.get(1)?,
        provider: row.get(2)?,
        enable_ipv4: enable_ipv4 != 0,
        enable_ipv6: enable_ipv6 != 0,
        max_retries: u32::try_from(max_retries).map_err(|_| DbError::CorruptData {
            context: "ddns_profiles.max_retries",
        })?,
        domains,
        access_id: row.get(7)?,
        access_secret: row.get(8)?,
        webhook_url: row.get(9)?,
        webhook_method: u8::try_from(webhook_method).map_err(|_| DbError::CorruptData {
            context: "ddns_profiles.webhook_method",
        })?,
        webhook_request_type: u8::try_from(webhook_request_type).map_err(|_| {
            DbError::CorruptData {
                context: "ddns_profiles.webhook_request_type",
            }
        })?,
        webhook_request_body: row.get(12)?,
        webhook_headers: row.get(13)?,
        ipv4_source: row.get(14)?,
        ipv4_interface: row.get(15)?,
        ipv6_source: row.get(16)?,
        ipv6_interface: row.get(17)?,
        notification_group_id: row.get(18)?,
        notify_on_success: notify_on_success != 0,
        notify_on_failure: notify_on_failure != 0,
        created_ms: super::to_u64(row.get(21)?, "ddns_profiles.created_ms")?,
        updated_ms: super::to_u64(row.get(22)?, "ddns_profiles.updated_ms")?,
    })
}
