//! 通知渠道、通知分组、告警规则与告警状态的 SQLite 实现
//! SQLite implementation for notification channels, notification groups, alert rules and alert states

use rusqlite::{Connection, Row, params};

use crate::error::{DbError, Result};
use crate::sqlite::schema;
use crate::store::{AlertRule, AlertState, NotificationChannel, NotificationGroup};

/// 按创建时间升序列出全部通知渠道
/// List all notification channels in ascending creation order
pub(super) fn list_channels(connection: &Connection) -> Result<Vec<NotificationChannel>> {
    let mut statement = connection.prepare_cached(schema::LIST_NOTIFICATION_CHANNELS)?;
    let mut rows = statement.query([])?;
    let mut channels = Vec::new();
    while let Some(row) = rows.next()? {
        channels.push(read_channel(row)?);
    }
    Ok(channels)
}

/// 写入或更新一个通知渠道，已存在时保留创建时间
/// Insert or update one notification channel, keeping the creation time when it exists
pub(super) fn upsert_channel(connection: &Connection, channel: &NotificationChannel) -> Result<()> {
    let enabled = if channel.enabled { 1_i64 } else { 0 };
    let created_at_ms = super::to_i64(channel.created_at_ms, "created_at_ms")?;
    let updated_at_ms = super::to_i64(channel.updated_at_ms, "updated_at_ms")?;
    let mut statement = connection.prepare_cached(schema::UPSERT_NOTIFICATION_CHANNEL)?;
    statement.execute(params![
        channel.id,
        channel.name,
        channel.kind,
        enabled,
        channel.config_json,
        created_at_ms,
        updated_at_ms,
    ])?;
    Ok(())
}

/// 删除一个通知渠道，返回是否删除了行
/// Delete one notification channel, returning whether a row was removed
pub(super) fn delete_channel(connection: &Connection, id: &str) -> Result<bool> {
    let mut statement = connection.prepare_cached(schema::DELETE_NOTIFICATION_CHANNEL)?;
    Ok(statement.execute([id])? > 0)
}

/// 按创建时间升序列出全部通知分组
/// List all notification groups in ascending creation order
pub(super) fn list_groups(connection: &Connection) -> Result<Vec<NotificationGroup>> {
    let mut statement = connection.prepare_cached(schema::LIST_NOTIFICATION_GROUPS)?;
    let mut rows = statement.query([])?;
    let mut groups = Vec::new();
    while let Some(row) = rows.next()? {
        groups.push(read_group(row)?);
    }
    Ok(groups)
}

/// 写入或更新一个通知分组，已存在时保留创建时间
/// Insert or update one notification group, keeping the creation time when it exists
pub(super) fn upsert_group(connection: &Connection, group: &NotificationGroup) -> Result<()> {
    let channel_ids_json = serde_json::to_string(&group.channel_ids)?;
    let created_at_ms = super::to_i64(group.created_at_ms, "created_at_ms")?;
    let updated_at_ms = super::to_i64(group.updated_at_ms, "updated_at_ms")?;
    let mut statement = connection.prepare_cached(schema::UPSERT_NOTIFICATION_GROUP)?;
    statement.execute(params![
        group.id,
        group.name,
        channel_ids_json,
        created_at_ms,
        updated_at_ms,
    ])?;
    Ok(())
}

/// 删除一个通知分组，返回是否删除了行
/// Delete one notification group, returning whether a row was removed
pub(super) fn delete_group(connection: &Connection, id: &str) -> Result<bool> {
    let mut statement = connection.prepare_cached(schema::DELETE_NOTIFICATION_GROUP)?;
    Ok(statement.execute([id])? > 0)
}

/// 按创建时间升序列出全部告警规则
/// List all alert rules in ascending creation order
pub(super) fn list_rules(connection: &Connection) -> Result<Vec<AlertRule>> {
    let mut statement = connection.prepare_cached(schema::LIST_ALERT_RULES)?;
    let mut rows = statement.query([])?;
    let mut rules = Vec::new();
    while let Some(row) = rows.next()? {
        rules.push(read_rule(row)?);
    }
    Ok(rules)
}

/// 写入或更新一条告警规则，已存在时保留创建时间
/// Insert or update one alert rule, keeping the creation time when it exists
pub(super) fn upsert_rule(connection: &Connection, rule: &AlertRule) -> Result<()> {
    let enabled = if rule.enabled { 1_i64 } else { 0 };
    let scope_groups_json = serde_json::to_string(&rule.scope_groups)?;
    let scope_agents_json = serde_json::to_string(&rule.scope_agents)?;
    let scope_services_json = serde_json::to_string(&rule.scope_services)?;
    let cooldown_seconds = i64::from(rule.cooldown_seconds);
    let notify_recovery = if rule.notify_recovery { 1_i64 } else { 0 };
    let created_at_ms = super::to_i64(rule.created_at_ms, "created_at_ms")?;
    let updated_at_ms = super::to_i64(rule.updated_at_ms, "updated_at_ms")?;
    let mut statement = connection.prepare_cached(schema::UPSERT_ALERT_RULE)?;
    statement.execute(params![
        rule.id,
        rule.name,
        enabled,
        rule.rule_type,
        rule.params_json,
        scope_groups_json,
        scope_agents_json,
        scope_services_json,
        rule.notification_group_id,
        cooldown_seconds,
        notify_recovery,
        created_at_ms,
        updated_at_ms,
    ])?;
    Ok(())
}

/// 在同一事务内删除告警规则及其关联的告警状态，返回是否删除了规则行
/// Delete an alert rule and its associated alert states in one transaction, returning whether a rule row was removed
pub(super) fn delete_rule(connection: &mut Connection, id: &str) -> Result<bool> {
    let transaction = connection.transaction()?;
    transaction.execute(schema::DELETE_ALERT_STATES_BY_RULE, [id])?;
    let removed = transaction.execute(schema::DELETE_ALERT_RULE, [id])? > 0;
    transaction.commit()?;
    Ok(removed)
}

/// 读取指定规则与目标的告警状态
/// Read the alert state for one rule and target
pub(super) fn get_state(
    connection: &Connection,
    rule_id: &str,
    target_key: &str,
) -> Result<Option<AlertState>> {
    let mut statement = connection.prepare_cached(schema::SELECT_ALERT_STATE)?;
    let mut rows = statement.query(params![rule_id, target_key])?;
    match rows.next()? {
        Some(row) => Ok(Some(read_state(row)?)),
        None => Ok(None),
    }
}

/// 列出指定规则下的全部告警状态，按 target_key 升序
/// List all alert states for one rule in ascending target_key order
pub(super) fn list_states(connection: &Connection, rule_id: &str) -> Result<Vec<AlertState>> {
    let mut statement = connection.prepare_cached(schema::LIST_ALERT_STATES_BY_RULE)?;
    let mut rows = statement.query([rule_id])?;
    let mut states = Vec::new();
    while let Some(row) = rows.next()? {
        states.push(read_state(row)?);
    }
    Ok(states)
}

/// 写入或更新一条告警状态
/// Insert or update one alert state
pub(super) fn upsert_state(connection: &Connection, state: &AlertState) -> Result<()> {
    let firing = if state.firing { 1_i64 } else { 0 };
    let last_triggered_at_ms = state
        .last_triggered_at_ms
        .map(|value| super::to_i64(value, "last_triggered_at_ms"))
        .transpose()?;
    let last_recovered_at_ms = state
        .last_recovered_at_ms
        .map(|value| super::to_i64(value, "last_recovered_at_ms"))
        .transpose()?;
    let mut statement = connection.prepare_cached(schema::UPSERT_ALERT_STATE)?;
    statement.execute(params![
        state.rule_id,
        state.target_key,
        firing,
        last_triggered_at_ms,
        last_recovered_at_ms,
        state.last_value_json.as_deref(),
    ])?;
    Ok(())
}

/// 删除指定规则下的全部告警状态，返回删除行数
/// Delete all alert states for one rule, returning the deleted row count
pub(super) fn delete_states_by_rule(connection: &Connection, rule_id: &str) -> Result<u64> {
    let mut statement = connection.prepare_cached(schema::DELETE_ALERT_STATES_BY_RULE)?;
    let deleted = statement.execute([rule_id])?;
    Ok(deleted as u64)
}

/// 从结果行解析通知渠道
/// Decode a notification channel from a query row
fn read_channel(row: &Row<'_>) -> Result<NotificationChannel> {
    let id: String = row.get(0)?;
    let name: String = row.get(1)?;
    let kind: String = row.get(2)?;
    let enabled: i64 = row.get(3)?;
    let config_json: String = row.get(4)?;
    let created_at_ms: i64 = row.get(5)?;
    let updated_at_ms: i64 = row.get(6)?;
    Ok(NotificationChannel {
        id,
        name,
        kind,
        enabled: enabled != 0,
        config_json,
        created_at_ms: super::to_u64(created_at_ms, "created_at_ms")?,
        updated_at_ms: super::to_u64(updated_at_ms, "updated_at_ms")?,
    })
}

/// 从结果行解析通知分组
/// Decode a notification group from a query row
fn read_group(row: &Row<'_>) -> Result<NotificationGroup> {
    let id: String = row.get(0)?;
    let name: String = row.get(1)?;
    let channel_ids_json: String = row.get(2)?;
    let channel_ids: Vec<String> =
        serde_json::from_str(&channel_ids_json).map_err(|_| DbError::CorruptData {
            context: "notification_groups.channel_ids_json",
        })?;
    let created_at_ms: i64 = row.get(3)?;
    let updated_at_ms: i64 = row.get(4)?;
    Ok(NotificationGroup {
        id,
        name,
        channel_ids,
        created_at_ms: super::to_u64(created_at_ms, "created_at_ms")?,
        updated_at_ms: super::to_u64(updated_at_ms, "updated_at_ms")?,
    })
}

/// 从结果行解析告警规则
/// Decode an alert rule from a query row
fn read_rule(row: &Row<'_>) -> Result<AlertRule> {
    let id: String = row.get(0)?;
    let name: String = row.get(1)?;
    let enabled: i64 = row.get(2)?;
    let rule_type: String = row.get(3)?;
    let params_json: String = row.get(4)?;
    let scope_groups_json: String = row.get(5)?;
    let scope_agents_json: String = row.get(6)?;
    let scope_services_json: String = row.get(7)?;
    let scope_groups: Vec<String> =
        serde_json::from_str(&scope_groups_json).map_err(|_| DbError::CorruptData {
            context: "alert_rules.scope_groups_json",
        })?;
    let scope_agents: Vec<String> =
        serde_json::from_str(&scope_agents_json).map_err(|_| DbError::CorruptData {
            context: "alert_rules.scope_agents_json",
        })?;
    let scope_services: Vec<String> =
        serde_json::from_str(&scope_services_json).map_err(|_| DbError::CorruptData {
            context: "alert_rules.scope_services_json",
        })?;
    let notification_group_id: String = row.get(8)?;
    let cooldown_seconds: i64 = row.get(9)?;
    let cooldown_seconds = u32::try_from(cooldown_seconds).map_err(|_| DbError::CorruptData {
        context: "alert_rules.cooldown_seconds",
    })?;
    let notify_recovery: i64 = row.get(10)?;
    let created_at_ms: i64 = row.get(11)?;
    let updated_at_ms: i64 = row.get(12)?;
    Ok(AlertRule {
        id,
        name,
        enabled: enabled != 0,
        rule_type,
        params_json,
        scope_groups,
        scope_agents,
        scope_services,
        notification_group_id,
        cooldown_seconds,
        notify_recovery: notify_recovery != 0,
        created_at_ms: super::to_u64(created_at_ms, "created_at_ms")?,
        updated_at_ms: super::to_u64(updated_at_ms, "updated_at_ms")?,
    })
}

/// 从结果行解析告警状态
/// Decode an alert state from a query row
fn read_state(row: &Row<'_>) -> Result<AlertState> {
    let rule_id: String = row.get(0)?;
    let target_key: String = row.get(1)?;
    let firing: i64 = row.get(2)?;
    let last_triggered_at_ms: Option<i64> = row.get(3)?;
    let last_recovered_at_ms: Option<i64> = row.get(4)?;
    let last_value_json: Option<String> = row.get(5)?;
    Ok(AlertState {
        rule_id,
        target_key,
        firing: firing != 0,
        last_triggered_at_ms: last_triggered_at_ms
            .map(|value| super::to_u64(value, "last_triggered_at_ms"))
            .transpose()?,
        last_recovered_at_ms: last_recovered_at_ms
            .map(|value| super::to_u64(value, "last_recovered_at_ms"))
            .transpose()?,
        last_value_json,
    })
}
