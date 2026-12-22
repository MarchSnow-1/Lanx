//! agent 元数据与站点设置
//! Agent metadata and site settings

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::error::{DbError, Result};
use crate::sqlite::schema;
use crate::store::{AgentMetadata, AgentMetadataInput};

/// 按主键查询单个 agent 的元数据，不存在时返回 None
/// Fetch metadata for one agent by primary key, returning None when absent
pub(super) fn get_metadata(
    connection: &Connection,
    agent_id: &str,
) -> Result<Option<AgentMetadata>> {
    let mut statement = connection.prepare_cached(schema::SELECT_AGENT_METADATA)?;
    let mut rows = statement.query([agent_id])?;
    match rows.next()? {
        Some(row) => Ok(Some(read_metadata(row)?)),
        None => Ok(None),
    }
}

/// 按 agent_id 升序列出全部元数据
/// List all metadata in ascending agent_id order
pub(super) fn list_metadata(connection: &Connection) -> Result<Vec<(String, AgentMetadata)>> {
    let mut statement = connection.prepare_cached(schema::LIST_AGENT_METADATA)?;
    let mut rows = statement.query([])?;
    let mut metadata = Vec::new();
    while let Some(row) = rows.next()? {
        let agent_id: String = row.get(0)?;
        metadata.push((agent_id, read_metadata(row)?));
    }
    Ok(metadata)
}

/// 写入或更新一个 agent 的元数据，更新时间取当前系统时钟
/// Insert or update the metadata of one agent, using the current system clock as update time
pub(super) fn upsert_metadata(
    connection: &Connection,
    agent_id: &str,
    metadata: &AgentMetadataInput,
) -> Result<AgentMetadata> {
    let tags_json = serde_json::to_string(&metadata.tags)?;
    let ddns_profiles_json = serde_json::to_string(&metadata.ddns_profiles)?;
    let updated_ms = super::current_time_ms();
    let updated_value = super::to_i64(updated_ms, "updated_ms")?;
    let hide_for_guest = if metadata.hide_for_guest { 1_i64 } else { 0 };
    let enable_ddns = if metadata.enable_ddns { 1_i64 } else { 0 };
    let mut statement = connection.prepare_cached(schema::UPSERT_AGENT_METADATA)?;
    statement.execute(params![
        agent_id,
        metadata.display_name.as_deref(),
        tags_json,
        metadata.group_name.as_deref(),
        metadata.display_index,
        hide_for_guest,
        metadata.note.as_deref(),
        metadata.public_note.as_deref(),
        updated_value,
        metadata.region.as_deref(),
        enable_ddns,
        ddns_profiles_json,
        metadata
            .report_interval_seconds
            .map(|value| i64::try_from(value).unwrap_or(i64::MAX)),
    ])?;
    Ok(AgentMetadata {
        display_name: metadata.display_name.clone(),
        tags: metadata.tags.clone(),
        group_name: metadata.group_name.clone(),
        display_index: metadata.display_index,
        hide_for_guest: metadata.hide_for_guest,
        note: metadata.note.clone(),
        public_note: metadata.public_note.clone(),
        region: metadata.region.clone(),
        enable_ddns: metadata.enable_ddns,
        ddns_profiles: metadata.ddns_profiles.clone(),
        report_interval_seconds: metadata.report_interval_seconds,
        updated_ms,
    })
}

/// 删除一个 agent 的元数据，返回是否删除了行
/// Delete the metadata of one agent, returning whether a row was removed
pub(super) fn delete_metadata(connection: &Connection, agent_id: &str) -> Result<bool> {
    let mut statement = connection.prepare_cached(schema::DELETE_AGENT_METADATA)?;
    Ok(statement.execute([agent_id])? > 0)
}

/// 按 name 升序列出全部分组
/// List all groups in ascending name order
pub(super) fn list_groups(connection: &Connection) -> Result<Vec<String>> {
    let mut statement = connection.prepare_cached(schema::LIST_AGENT_GROUPS)?;
    let mut rows = statement.query([])?;
    let mut groups = Vec::new();
    while let Some(row) = rows.next()? {
        groups.push(row.get(0)?);
    }
    Ok(groups)
}

/// 写入或更新一个分组，已存在时保留创建时间
/// Insert or update one group, keeping the creation time when it exists
pub(super) fn upsert_group(connection: &Connection, name: &str, now_ms: u64) -> Result<()> {
    let now_value = super::to_i64(now_ms, "now_ms")?;
    let mut statement = connection.prepare_cached(schema::UPSERT_AGENT_GROUP)?;
    statement.execute(params![name, now_value])?;
    Ok(())
}

/// 删除一个分组，返回是否删除了行
/// Delete one group, returning whether a row was removed
pub(super) fn delete_group(connection: &Connection, name: &str) -> Result<bool> {
    let mut statement = connection.prepare_cached(schema::DELETE_AGENT_GROUP)?;
    Ok(statement.execute([name])? > 0)
}

/// 按 key 升序读取全部设置项
/// Read all settings in ascending key order
pub(super) fn all_settings(connection: &Connection) -> Result<BTreeMap<String, String>> {
    let mut statement = connection.prepare_cached(schema::LIST_SETTINGS)?;
    let mut rows = statement.query([])?;
    let mut settings = BTreeMap::new();
    while let Some(row) = rows.next()? {
        settings.insert(row.get(0)?, row.get(1)?);
    }
    Ok(settings)
}

/// 在一个事务内逐项写入或更新设置
/// Insert or update settings one by one in one transaction
pub(super) fn set_settings(
    connection: &mut Connection,
    settings: &BTreeMap<String, String>,
    updated_ms: u64,
) -> Result<()> {
    if settings.is_empty() {
        return Ok(());
    }
    let updated_value = super::to_i64(updated_ms, "updated_ms")?;
    let transaction = connection.transaction()?;
    {
        let mut statement = transaction.prepare_cached(schema::UPSERT_SETTING)?;
        for (key, value) in settings {
            statement.execute(params![key, value, updated_value])?;
        }
    }
    transaction.commit()?;
    Ok(())
}

/// 删除一个设置项，返回是否删除了行
/// Delete one setting, returning whether a row was removed
pub(super) fn delete_setting(connection: &Connection, key: &str) -> Result<bool> {
    let mut statement = connection.prepare_cached(schema::DELETE_SETTING)?;
    Ok(statement.execute([key])? > 0)
}

/// 读取一个设置项，不存在时返回 None
/// Read one setting, returning None when it does not exist
pub(super) fn setting(connection: &Connection, key: &str) -> Result<Option<String>> {
    let mut statement = connection.prepare_cached(schema::SELECT_SETTING)?;
    Ok(statement.query_row([key], |row| row.get(0)).optional()?)
}

/// 从查询行读取一个 agent 的元数据
/// Read the metadata of one agent from a query row
fn read_metadata(row: &Row<'_>) -> Result<AgentMetadata> {
    let tags_json: String = row.get(2)?;
    let tags: Vec<String> = serde_json::from_str(&tags_json).map_err(|_| DbError::CorruptData {
        context: "agent_metadata.tags_json",
    })?;
    let ddns_profiles_json: String = row.get(11)?;
    let ddns_profiles: Vec<String> =
        serde_json::from_str(&ddns_profiles_json).map_err(|_| DbError::CorruptData {
            context: "agent_metadata.ddns_profiles_json",
        })?;
    let hide_for_guest: i64 = row.get(5)?;
    let updated_ms: i64 = row.get(8)?;
    let region: Option<String> = row.get(9)?;
    let enable_ddns: i64 = row.get(10)?;
    let raw_report_interval: Option<i64> = row.get(12)?;
    let report_interval_seconds = raw_report_interval
        .map(|value| super::to_u64(value, "agent_metadata.report_interval_seconds"))
        .transpose()?;
    Ok(AgentMetadata {
        display_name: row.get(1)?,
        tags,
        group_name: row.get(3)?,
        display_index: row.get(4)?,
        hide_for_guest: hide_for_guest != 0,
        note: row.get(6)?,
        public_note: row.get(7)?,
        region,
        enable_ddns: enable_ddns != 0,
        ddns_profiles,
        report_interval_seconds,
        updated_ms: super::to_u64(updated_ms, "agent_metadata.updated_ms")?,
    })
}
