//! 在线会话与按日在线时长
//! Online sessions and per-day online duration

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, params};

use crate::error::{DbError, Result};
use crate::sqlite::schema;
use crate::sqlite::traffic::utc_day_from_ms;
use crate::store::{OnlineDay, OnlineHistoryData, OnlinePeriod};

/// 一天的毫秒数
/// Milliseconds in one day
const DAY_MS: u64 = 86_400_000;

/// 记录一次活跃上报，窗口内续接会话，窗口外关闭旧会话并开启新会话
/// Record one active report: continue the session inside the window, otherwise close the old session and open a new one
pub(super) fn record(
    connection: &mut Connection,
    agent_id: &str,
    now_ms: u64,
    online_window_ms: u64,
) -> Result<()> {
    let transaction = connection.transaction()?;
    record_in_tx(&transaction, agent_id, now_ms, online_window_ms)?;
    transaction.commit()?;
    Ok(())
}

/// 在调用方事务内记录一次活跃上报，供单事务批量入库复用
/// Record one active report inside the caller's transaction, reused by single-transaction ingestion
pub(super) fn record_in_tx(
    connection: &Connection,
    agent_id: &str,
    now_ms: u64,
    online_window_ms: u64,
) -> Result<()> {
    let now_value = super::to_i64(now_ms, "now_ms")?;
    let ongoing: Option<(i64, i64)> = {
        let mut statement = connection.prepare_cached(schema::SELECT_ONGOING_ONLINE_SESSION)?;
        statement
            .query_row([agent_id], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?
    };
    let continues = match ongoing {
        Some((_, last_active_ms)) => {
            let last_active_ms = super::to_u64(last_active_ms, "online_sessions.last_active_ms")?;
            now_ms.saturating_sub(last_active_ms) <= online_window_ms
        }
        None => false,
    };
    match (continues, ongoing) {
        (true, Some((id, _))) => {
            let mut statement = connection.prepare_cached(schema::TOUCH_ONLINE_SESSION)?;
            statement.execute(params![now_value, id])?;
        }
        _ => {
            let mut statement = connection.prepare_cached(schema::CLOSE_ONGOING_ONLINE_SESSIONS)?;
            statement.execute([agent_id])?;
            let mut statement = connection.prepare_cached(schema::INSERT_ONLINE_SESSION)?;
            statement.execute(params![agent_id, now_value])?;
        }
    }
    Ok(())
}

/// 查询一个 agent 在窗口内的在线区间与按日时长
/// Query the online periods and per-day duration of one agent within a window
pub(super) fn history(
    connection: &Connection,
    agent_id: &str,
    from_ms: u64,
    to_ms: u64,
    now_ms: u64,
    online_window_ms: u64,
) -> Result<OnlineHistoryData> {
    if to_ms < from_ms {
        return Ok(OnlineHistoryData::default());
    }
    let from_value = i64::try_from(from_ms).unwrap_or(i64::MAX);
    let to_value = i64::try_from(to_ms).unwrap_or(i64::MAX);
    let mut statement = connection.prepare_cached(schema::SELECT_ONLINE_SESSIONS_FOR_HISTORY)?;
    let mut rows = statement.query(params![agent_id, to_value, from_value])?;
    let mut periods: Vec<OnlinePeriod> = Vec::new();
    while let Some(row) = rows.next()? {
        let started_ms: i64 = row.get(0)?;
        let ended_ms: Option<i64> = row.get(1)?;
        let last_active_ms: i64 = row.get(2)?;
        let ongoing: i64 = row.get(3)?;
        let started_ms = super::to_u64(started_ms, "online_sessions.started_ms")?;
        let last_active_ms = super::to_u64(last_active_ms, "online_sessions.last_active_ms")?;
        let ended_ms = match ended_ms {
            Some(value) => Some(super::to_u64(value, "online_sessions.ended_ms")?),
            None => None,
        };
        let (effective_end_ms, is_ongoing) = if ongoing != 0 {
            if now_ms.saturating_sub(last_active_ms) > online_window_ms {
                // 超过窗口没有活动：按最后活跃时刻逻辑关闭，不延伸到现在
                // No activity within the window: close logically at the last active time instead of extending to now
                (last_active_ms, false)
            } else {
                (now_ms.max(last_active_ms), true)
            }
        } else {
            let ended_ms = ended_ms.ok_or(DbError::CorruptData {
                context: "online_sessions.ended_ms",
            })?;
            if ended_ms < started_ms {
                return Err(DbError::CorruptData {
                    context: "online_sessions.ended_ms",
                });
            }
            (ended_ms, false)
        };
        let start_ms = started_ms.max(from_ms);
        let end_ms = effective_end_ms.min(to_ms);
        if end_ms <= start_ms {
            continue;
        }
        let period_ongoing = is_ongoing && end_ms >= now_ms;
        periods.push(OnlinePeriod {
            start_ms,
            end_ms,
            ongoing: period_ongoing,
        });
    }
    // 合并重叠或相接的区间，异常数据不会造成重复计时
    // Merge overlapping or touching periods so abnormal data cannot double count time
    let mut merged: Vec<OnlinePeriod> = Vec::new();
    for period in periods {
        match merged.last_mut() {
            Some(last) if period.start_ms <= last.end_ms => {
                last.end_ms = last.end_ms.max(period.end_ms);
                last.ongoing |= period.ongoing;
            }
            _ => merged.push(period),
        }
    }
    let mut daily: BTreeMap<String, u64> = BTreeMap::new();
    for period in &merged {
        add_daily(&mut daily, period.start_ms, period.end_ms);
    }
    Ok(OnlineHistoryData {
        periods: merged,
        daily: daily
            .into_iter()
            .map(|(day, online_ms)| OnlineDay { day, online_ms })
            .collect(),
    })
}

/// 把一段区间按 UTC 日累加到在线时长
/// Accumulate one period into the online duration of each UTC day
fn add_daily(daily: &mut BTreeMap<String, u64>, start_ms: u64, end_ms: u64) {
    let mut cursor = start_ms;
    while cursor < end_ms {
        let day_start = cursor / DAY_MS * DAY_MS;
        let next_day = day_start.saturating_add(DAY_MS);
        let segment_end = end_ms.min(next_day);
        let online_ms = segment_end - cursor;
        let entry = daily.entry(utc_day_from_ms(cursor)).or_insert(0);
        *entry = entry.saturating_add(online_ms);
        cursor = segment_end;
    }
}

/// 清理过期的在线会话，返回删除行数
/// Prune expired online sessions, returning the deleted row count
pub(super) fn prune(connection: &Connection, before_ms: u64) -> Result<u64> {
    let before_value = i64::try_from(before_ms).unwrap_or(i64::MAX);
    let mut statement = connection.prepare_cached(schema::PRUNE_ONLINE_SESSIONS)?;
    let deleted = statement.execute([before_value])?;
    Ok(u64::try_from(deleted).unwrap_or(u64::MAX))
}

/// 记录服务端开始优雅关闭/重启
/// Record the start of a graceful server shutdown or restart
pub(super) fn record_server_shutdown(connection: &Connection, ts_ms: u64) -> Result<()> {
    let ts = super::to_i64(ts_ms, "server_downtime_periods.start_ms")?;
    connection.execute(schema::INSERT_SERVER_DOWNTIME, params![ts])?;
    Ok(())
}

/// 服务端启动时关闭未闭合的停机时段
/// Close any open server downtime periods on startup
pub(super) fn record_server_startup(connection: &Connection, ts_ms: u64) -> Result<()> {
    let ts = super::to_i64(ts_ms, "server_downtime_periods.end_ms")?;
    connection.execute(schema::CLOSE_SERVER_DOWNTIME, params![ts])?;
    Ok(())
}

/// 查询并合并裁剪到 `[from_ms, to_ms]` 的服务端停机时段
/// Query, clip, and merge server downtime periods within `[from_ms, to_ms]`
pub(super) fn list_server_downtime_periods(
    connection: &Connection,
    from_ms: u64,
    to_ms: u64,
) -> Result<Vec<(u64, u64)>> {
    if to_ms <= from_ms {
        return Ok(Vec::new());
    }
    let from_value = i64::try_from(from_ms).unwrap_or(i64::MAX);
    let to_value = i64::try_from(to_ms).unwrap_or(i64::MAX);
    let mut statement = connection.prepare_cached(schema::SELECT_SERVER_DOWNTIME_PERIODS)?;
    let mut rows = statement.query(params![from_value, to_value])?;
    let mut periods: Vec<(u64, u64)> = Vec::new();
    while let Some(row) = rows.next()? {
        let raw_start: i64 = row.get(0)?;
        let raw_end: Option<i64> = row.get(1)?;
        let start_ms = super::to_u64(raw_start, "server_downtime_periods.start_ms")?;
        let end_ms = match raw_end {
            Some(value) => super::to_u64(value, "server_downtime_periods.end_ms")?,
            None => to_ms,
        };
        let clipped_start = start_ms.max(from_ms);
        let clipped_end = end_ms.min(to_ms);
        if clipped_end <= clipped_start {
            continue;
        }
        if let Some(last) = periods.last_mut()
            && clipped_start <= last.1
        {
            last.1 = last.1.max(clipped_end);
        } else {
            periods.push((clipped_start, clipped_end));
        }
    }
    Ok(periods)
}
