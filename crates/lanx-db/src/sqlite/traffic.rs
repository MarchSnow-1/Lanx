//! 按接口累计计数的流量差值聚合
//! Traffic delta aggregation from per-interface cumulative counters

use lanx_proto::AgentReport;
use rusqlite::{OptionalExtension, Transaction, params};

use crate::error::Result;
use crate::sqlite::schema;

/// 一个接口上次的累计计数与报告基线
/// Cumulative counters and report baseline from the previous report of one interface
struct TrafficState {
    rx_bytes: u64,
    tx_bytes: u64,
    last_report_ts_ms: u64,
    last_uptime_seconds: u64,
}

/// 在已开启的事务内更新接口基线与按日流量
/// Update interface baselines and daily traffic inside an already open transaction
pub(super) fn aggregate(
    transaction: &Transaction<'_>,
    report: &AgentReport,
    received_ms: u64,
) -> Result<()> {
    let day = utc_day_from_ms(received_ms);
    let uptime = saturate(report.metrics.uptime_seconds);
    let timestamp = saturate(report.timestamp_ms);
    let mut seen = Vec::with_capacity(report.metrics.networks.len());
    for network in &report.metrics.networks {
        let interface = network.interface.as_str();
        // 跳过本地回环接口，避免将本机进程间通信计入对外流量统计
        // Skip loopback interfaces so local inter-process traffic is not counted as external traffic
        if is_loopback_interface(interface) {
            continue;
        }
        seen.push(interface);
        let current = TrafficState {
            rx_bytes: saturate(network.rx_bytes),
            tx_bytes: saturate(network.tx_bytes),
            last_report_ts_ms: timestamp,
            last_uptime_seconds: uptime,
        };
        let Some(previous) = read_state(transaction, &report.agent_id, interface)? else {
            // 首次见接口：增量 0，只建立基线
            // First sighting of the interface: no delta, only establish the baseline
            write_state(transaction, &report.agent_id, interface, &current)?;
            continue;
        };
        if current.last_report_ts_ms < previous.last_report_ts_ms {
            // 乱序报告：跳过该接口并保留旧基线
            // Out-of-order report: skip the interface and keep the old baseline
            continue;
        }
        let elapsed_seconds = (current.last_report_ts_ms - previous.last_report_ts_ms) / 1_000;
        let uptime_delta = current
            .last_uptime_seconds
            .saturating_sub(previous.last_uptime_seconds);
        // 同一主机两次上报之间的 uptime 增量不会远超实际时间间隔，留 1 小时宽限以避开时钟抖动；跳变过大说明混入了不同主机或异常基线
        // For one host, uptime growth between consecutive reports stays near the elapsed wall time (with a 1-hour grace for clock skew); a larger jump indicates mixed hosts or an invalid baseline
        let uptime_jumped = uptime_delta > elapsed_seconds.saturating_add(3_600);
        let reset = current.last_uptime_seconds < previous.last_uptime_seconds
            || current.rx_bytes < previous.rx_bytes
            || current.tx_bytes < previous.tx_bytes
            || uptime_jumped;
        if reset {
            // 计数器重置、主机重启或 uptime 异常跳变：增量 0，基线改为当前值
            // Counter reset, host reboot or abnormal uptime jump: no delta, move the baseline to the current values
            write_state(transaction, &report.agent_id, interface, &current)?;
            continue;
        }
        let delta_rx = current.rx_bytes - previous.rx_bytes;
        let delta_tx = current.tx_bytes - previous.tx_bytes;
        write_state(transaction, &report.agent_id, interface, &current)?;
        if delta_rx > 0 || delta_tx > 0 {
            add_daily(
                transaction,
                &report.agent_id,
                &day,
                interface,
                delta_rx,
                delta_tx,
            )?;
        }
    }
    // 报告里消失的接口删除基线，下次出现时按首次见接口处理
    // Delete baselines for interfaces missing from the report; a later sighting is treated as first seen
    remove_missing_states(transaction, &report.agent_id, &seen)?;
    Ok(())
}

/// 读取一个接口的旧基线
/// Read the previous baseline of one interface
fn read_state(
    transaction: &Transaction<'_>,
    agent_id: &str,
    interface: &str,
) -> Result<Option<TrafficState>> {
    let stored: Option<(i64, i64, i64, i64)> = {
        let mut statement = transaction.prepare_cached(schema::SELECT_TRAFFIC_STATE)?;
        statement
            .query_row(params![agent_id, interface], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .optional()?
    };
    let Some((rx_bytes, tx_bytes, last_report_ts_ms, last_uptime_seconds)) = stored else {
        return Ok(None);
    };
    Ok(Some(TrafficState {
        rx_bytes: super::to_u64(rx_bytes, "traffic_state.rx_bytes")?,
        tx_bytes: super::to_u64(tx_bytes, "traffic_state.tx_bytes")?,
        last_report_ts_ms: super::to_u64(last_report_ts_ms, "traffic_state.last_report_ts_ms")?,
        last_uptime_seconds: super::to_u64(
            last_uptime_seconds,
            "traffic_state.last_uptime_seconds",
        )?,
    }))
}

/// 写入一个接口的基线
/// Write the baseline of one interface
fn write_state(
    transaction: &Transaction<'_>,
    agent_id: &str,
    interface: &str,
    state: &TrafficState,
) -> Result<()> {
    let mut statement = transaction.prepare_cached(schema::UPSERT_TRAFFIC_STATE)?;
    statement.execute(params![
        agent_id,
        interface,
        saturate_i64(state.rx_bytes),
        saturate_i64(state.tx_bytes),
        saturate_i64(state.last_report_ts_ms),
        saturate_i64(state.last_uptime_seconds),
    ])?;
    Ok(())
}

/// 把增量累加到当天某个接口的流量上，累加使用饱和运算
/// Add deltas to the traffic of one interface on one day, using saturating arithmetic
fn add_daily(
    transaction: &Transaction<'_>,
    agent_id: &str,
    day: &str,
    interface: &str,
    delta_rx: u64,
    delta_tx: u64,
) -> Result<()> {
    let stored: Option<(i64, i64)> = {
        let mut statement = transaction.prepare_cached(schema::SELECT_TRAFFIC_DAY)?;
        statement
            .query_row(params![agent_id, day, interface], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?
    };
    let (rx_bytes, tx_bytes) = match stored {
        Some((rx_bytes, tx_bytes)) => (
            super::to_u64(rx_bytes, "traffic_daily.rx_bytes")?.saturating_add(delta_rx),
            super::to_u64(tx_bytes, "traffic_daily.tx_bytes")?.saturating_add(delta_tx),
        ),
        None => (delta_rx, delta_tx),
    };
    let mut statement = transaction.prepare_cached(schema::UPSERT_TRAFFIC_DAY)?;
    statement.execute(params![
        agent_id,
        day,
        interface,
        saturate_i64(rx_bytes),
        saturate_i64(tx_bytes),
    ])?;
    Ok(())
}

/// 删除报告中已不存在的接口基线
/// Delete baselines of interfaces that are no longer present in the report
fn remove_missing_states(
    transaction: &Transaction<'_>,
    agent_id: &str,
    seen: &[&str],
) -> Result<()> {
    let interfaces: Vec<String> = {
        let mut statement = transaction.prepare_cached(schema::LIST_TRAFFIC_STATE_INTERFACES)?;
        let rows = statement.query_map([agent_id], |row| row.get(0))?;
        let mut interfaces = Vec::new();
        for interface in rows {
            interfaces.push(interface?);
        }
        interfaces
    };
    for interface in interfaces {
        if seen.contains(&interface.as_str()) {
            continue;
        }
        let mut statement = transaction.prepare_cached(schema::DELETE_TRAFFIC_STATE)?;
        statement.execute(params![agent_id, interface])?;
    }
    Ok(())
}

/// 判断接口名是否为本地回环接口
/// Return whether the interface name refers to a loopback interface
fn is_loopback_interface(interface: &str) -> bool {
    let lower = interface.to_ascii_lowercase();
    lower == "lo" || lower == "lo0" || lower.starts_with("loopback")
}

/// 把 u64 饱和到 SQLite INTEGER 能表示的非负范围
/// Saturate a u64 to the non-negative range representable by a SQLite INTEGER
fn saturate(value: u64) -> u64 {
    value.min(i64::MAX as u64)
}

/// 把已饱和的值写入 INTEGER 列
/// Store an already saturated value into an INTEGER column
fn saturate_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// 把 Unix 毫秒时间戳转换为 UTC 日期 `YYYY-MM-DD`
/// Convert a Unix millisecond timestamp to the UTC date `YYYY-MM-DD`
pub(super) fn utc_day_from_ms(timestamp_ms: u64) -> String {
    let days = i64::try_from(timestamp_ms / 86_400_000).unwrap_or(i64::MAX);
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

/// 把 1970-01-01 起的天数转换为公历年月日
/// Convert days since 1970-01-01 into a civil year, month and day
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    // Howard Hinnant 的 civil_from_days 算法，中间值落在已知范围内
    // Howard Hinnant's civil_from_days algorithm; intermediate values stay within known ranges
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use super::utc_day_from_ms;

    #[test]
    fn converts_utc_day_boundaries() {
        assert_eq!(utc_day_from_ms(0), "1970-01-01");
        assert_eq!(utc_day_from_ms(86_399_999), "1970-01-01");
        assert_eq!(utc_day_from_ms(86_400_000), "1970-01-02");
        assert_eq!(utc_day_from_ms(1_700_000_000_000), "2023-11-14");
        assert_eq!(utc_day_from_ms(1_700_006_400_000), "2023-11-15");
        assert_eq!(utc_day_from_ms(1_709_164_800_000), "2024-02-29");
        assert_eq!(utc_day_from_ms(1_709_251_200_000), "2024-03-01");
        assert_eq!(utc_day_from_ms(951_782_400_000), "2000-02-29");
    }
}
