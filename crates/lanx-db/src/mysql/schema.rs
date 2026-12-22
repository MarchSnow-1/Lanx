//! MySQL 表结构与 SQL 语句（InnoDB + utf8mb4）
//! MySQL schema and SQL statements (InnoDB + utf8mb4)

/// 当前 schema 版本，存放于 `schema_meta` 表
/// Current schema version, stored in the `schema_meta` table
pub(super) const SCHEMA_VERSION: i64 = 8;

/// 逐条执行的建表语句，全部使用 `IF NOT EXISTS` 以便幂等迁移
/// Per-statement DDL executed with `IF NOT EXISTS` for idempotent migrations
pub(super) const INITIAL_STATEMENTS: &[&str] = &[
    r#"CREATE TABLE IF NOT EXISTS schema_meta (
        id TINYINT NOT NULL PRIMARY KEY,
        version BIGINT NOT NULL
    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"#,
    r#"CREATE TABLE IF NOT EXISTS agents (
        agent_id VARCHAR(191) NOT NULL PRIMARY KEY,
        hostname VARCHAR(512) NOT NULL,
        os VARCHAR(255) NOT NULL,
        arch VARCHAR(128) NOT NULL,
        agent_version VARCHAR(128) NOT NULL,
        first_seen_ms BIGINT NOT NULL,
        last_seen_ms BIGINT NOT NULL,
        latest_report_ts_ms BIGINT NOT NULL,
        latest_report_json MEDIUMTEXT NOT NULL
    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"#,
    r#"CREATE TABLE IF NOT EXISTS reports (
        id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
        agent_id VARCHAR(191) NOT NULL,
        timestamp_ms BIGINT NOT NULL,
        received_ms BIGINT NOT NULL,
        report_json MEDIUMTEXT NOT NULL,
        KEY idx_reports_agent_id_id (agent_id, id),
        KEY idx_reports_received_ms (received_ms),
        CONSTRAINT fk_reports_agent FOREIGN KEY (agent_id) REFERENCES agents(agent_id) ON DELETE CASCADE
    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"#,
    r#"CREATE TABLE IF NOT EXISTS traffic_daily (
        agent_id VARCHAR(191) NOT NULL,
        day VARCHAR(32) NOT NULL,
        interface VARCHAR(191) NOT NULL,
        rx_bytes BIGINT NOT NULL,
        tx_bytes BIGINT NOT NULL,
        PRIMARY KEY (agent_id, day, interface),
        KEY idx_traffic_daily_day (day),
        CONSTRAINT fk_traffic_daily_agent FOREIGN KEY (agent_id) REFERENCES agents(agent_id) ON DELETE CASCADE
    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"#,
    r#"CREATE TABLE IF NOT EXISTS traffic_state (
        agent_id VARCHAR(191) NOT NULL,
        interface VARCHAR(191) NOT NULL,
        rx_bytes BIGINT NOT NULL,
        tx_bytes BIGINT NOT NULL,
        last_report_ts_ms BIGINT NOT NULL,
        last_uptime_seconds BIGINT NOT NULL,
        PRIMARY KEY (agent_id, interface),
        CONSTRAINT fk_traffic_state_agent FOREIGN KEY (agent_id) REFERENCES agents(agent_id) ON DELETE CASCADE
    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"#,
    r#"CREATE TABLE IF NOT EXISTS agent_credentials (
        agent_id VARCHAR(191) NOT NULL PRIMARY KEY,
        token_digest VARBINARY(32) NOT NULL,
        created_at_ms BIGINT NOT NULL,
        token TEXT NULL
    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"#,
    r#"CREATE TABLE IF NOT EXISTS online_sessions (
        id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
        agent_id VARCHAR(191) NOT NULL,
        started_ms BIGINT NOT NULL,
        ended_ms BIGINT NULL,
        last_active_ms BIGINT NOT NULL,
        ongoing TINYINT NOT NULL,
        KEY idx_online_sessions_agent_started (agent_id, started_ms),
        KEY idx_online_sessions_ongoing_active (ongoing, last_active_ms)
    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"#,
    r#"CREATE TABLE IF NOT EXISTS service_targets (
        id VARCHAR(191) NOT NULL PRIMARY KEY,
        name VARCHAR(255) NOT NULL,
        kind VARCHAR(64) NOT NULL,
        target TEXT NOT NULL,
        interval_seconds BIGINT NOT NULL,
        timeout_ms BIGINT NOT NULL,
        enabled TINYINT NOT NULL,
        created_ms BIGINT NOT NULL,
        updated_ms BIGINT NOT NULL,
        groups_json TEXT NOT NULL,
        agents_json TEXT NOT NULL
    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"#,
    r#"CREATE TABLE IF NOT EXISTS service_results (
        id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
        service_id VARCHAR(191) NOT NULL,
        agent_id VARCHAR(191) NOT NULL,
        ok TINYINT NOT NULL,
        latency_ms BIGINT NULL,
        checked_ms BIGINT NOT NULL,
        received_ms BIGINT NOT NULL,
        KEY idx_service_results_svc_agent_checked (service_id, agent_id, checked_ms),
        KEY idx_service_results_agent_checked (agent_id, checked_ms),
        KEY idx_service_results_received (received_ms)
    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"#,
    r#"CREATE TABLE IF NOT EXISTS agent_metadata (
        agent_id VARCHAR(191) NOT NULL PRIMARY KEY,
        display_name VARCHAR(255) NULL,
        tags_json TEXT NOT NULL,
        group_name VARCHAR(191) NULL,
        display_index BIGINT NOT NULL DEFAULT 0,
        hide_for_guest TINYINT NOT NULL DEFAULT 0,
        note TEXT NULL,
        public_note TEXT NULL,
        updated_ms BIGINT NOT NULL,
        region VARCHAR(128) NULL,
        enable_ddns TINYINT NOT NULL DEFAULT 0,
        ddns_profiles_json TEXT NOT NULL,
        report_interval_seconds BIGINT NULL
    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"#,
    r#"CREATE TABLE IF NOT EXISTS settings (
        `key` VARCHAR(191) NOT NULL PRIMARY KEY,
        value MEDIUMTEXT NOT NULL,
        updated_ms BIGINT NOT NULL
    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"#,
    r#"CREATE TABLE IF NOT EXISTS agent_groups (
        name VARCHAR(191) NOT NULL PRIMARY KEY,
        created_ms BIGINT NOT NULL,
        updated_ms BIGINT NOT NULL
    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"#,
    r#"CREATE TABLE IF NOT EXISTS notification_channels (
        id VARCHAR(191) NOT NULL PRIMARY KEY,
        name VARCHAR(255) NOT NULL,
        kind VARCHAR(64) NOT NULL,
        enabled TINYINT NOT NULL DEFAULT 1,
        config_json MEDIUMTEXT NOT NULL,
        created_at_ms BIGINT NOT NULL,
        updated_at_ms BIGINT NOT NULL
    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"#,
    r#"CREATE TABLE IF NOT EXISTS notification_groups (
        id VARCHAR(191) NOT NULL PRIMARY KEY,
        name VARCHAR(255) NOT NULL,
        channel_ids_json TEXT NOT NULL,
        created_at_ms BIGINT NOT NULL,
        updated_at_ms BIGINT NOT NULL
    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"#,
    r#"CREATE TABLE IF NOT EXISTS alert_rules (
        id VARCHAR(191) NOT NULL PRIMARY KEY,
        name VARCHAR(255) NOT NULL,
        enabled TINYINT NOT NULL DEFAULT 1,
        rule_type VARCHAR(64) NOT NULL,
        params_json MEDIUMTEXT NOT NULL,
        scope_groups_json TEXT NOT NULL,
        scope_agents_json TEXT NOT NULL,
        scope_services_json TEXT NOT NULL,
        notification_group_id VARCHAR(191) NOT NULL,
        cooldown_seconds BIGINT NOT NULL DEFAULT 300,
        notify_recovery TINYINT NOT NULL DEFAULT 1,
        created_at_ms BIGINT NOT NULL,
        updated_at_ms BIGINT NOT NULL
    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"#,
    r#"CREATE TABLE IF NOT EXISTS alert_states (
        rule_id VARCHAR(191) NOT NULL,
        target_key VARCHAR(191) NOT NULL,
        firing TINYINT NOT NULL DEFAULT 0,
        last_triggered_at_ms BIGINT NULL,
        last_recovered_at_ms BIGINT NULL,
        last_value_json MEDIUMTEXT NULL,
        PRIMARY KEY (rule_id, target_key)
    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"#,
    r#"CREATE TABLE IF NOT EXISTS ddns_profiles (
        id VARCHAR(191) NOT NULL PRIMARY KEY,
        name VARCHAR(255) NOT NULL,
        provider VARCHAR(64) NOT NULL,
        enable_ipv4 TINYINT NOT NULL DEFAULT 0,
        enable_ipv6 TINYINT NOT NULL DEFAULT 0,
        max_retries BIGINT NOT NULL DEFAULT 3,
        domains_json TEXT NOT NULL,
        access_id TEXT NOT NULL,
        access_secret TEXT NOT NULL,
        webhook_url TEXT NOT NULL,
        webhook_method TINYINT NOT NULL DEFAULT 1,
        webhook_request_type TINYINT NOT NULL DEFAULT 1,
        webhook_request_body MEDIUMTEXT NOT NULL,
        webhook_headers MEDIUMTEXT NOT NULL,
        ipv4_source VARCHAR(32) NOT NULL DEFAULT 'egress',
        ipv4_interface VARCHAR(191) NOT NULL DEFAULT '',
        ipv4_match TEXT NOT NULL,
        ipv6_source VARCHAR(32) NOT NULL DEFAULT 'egress',
        ipv6_interface VARCHAR(191) NOT NULL DEFAULT '',
        ipv6_match TEXT NOT NULL,
        notify_success_group_id VARCHAR(191) NOT NULL DEFAULT '',
        notify_failure_group_id VARCHAR(191) NOT NULL DEFAULT '',
        created_ms BIGINT NOT NULL,
        updated_ms BIGINT NOT NULL
    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"#,
    r#"CREATE TABLE IF NOT EXISTS server_downtime_periods (
        id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
        start_ms BIGINT NOT NULL,
        end_ms BIGINT NULL,
        KEY idx_downtime_start_end (start_ms, end_ms)
    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"#,
    r#"CREATE TABLE IF NOT EXISTS admin_sessions (
        digest VARBINARY(32) NOT NULL PRIMARY KEY,
        expires_at_ms BIGINT NOT NULL,
        created_at_ms BIGINT NOT NULL,
        KEY idx_admin_sessions_expires (expires_at_ms)
    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"#,
    r#"CREATE TABLE IF NOT EXISTS worker_leases (
        name VARCHAR(64) NOT NULL PRIMARY KEY,
        owner_id VARCHAR(128) NOT NULL,
        lease_until_ms BIGINT NOT NULL
    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"#,
];
