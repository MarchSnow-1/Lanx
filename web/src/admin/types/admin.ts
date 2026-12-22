// 管理后台使用的 Lanx 自有数据类型，字段名对齐服务端管理接口
// Lanx-owned data types for the admin console; field names follow the server admin APIs

export interface AdminSession {
	authenticated: boolean;
	expires_in_seconds?: number | null;
	username?: string | null;
}

export interface AdminProfile {
	username: string;
}

export interface AdminGroup {
	name: string;
	agents: string[];
	count: number;
}

export interface AdminGroupInput {
	name: string;
	agents: string[];
}

export interface AdminProfileUpdate {
	original_password: string;
	new_username?: string;
	new_password?: string;
}

export type AgentSource = "config" | "webui" | string;

export interface AdminAgent {
	agent_id: string;
	source: AgentSource;
	online: boolean;
	last_seen_ms: number | null;
	hostname: string | null;
	os: string | null;
	arch: string | null;
	agent_version: string | null;
	created_at_ms: number | null;
	region: string | null;
	os_name: string | null;
	os_version: string | null;
	cpu_model: string | null;
	public_ip: string | null;
	display_name: string | null;
	tags: string[];
	group_name: string | null;
	display_index: number;
	hide_for_guest: boolean;
	note: string | null;
	public_note: string | null;
	enable_ddns: boolean;
	ddns_profiles: string[];
	report_interval_seconds?: number | null;
}

export interface AdminAgentInterface {
	name: string;
	mac_address: string | null;
	ipv4_addrs: string[];
	ipv6_addrs: string[];
	rx_bytes: number;
	tx_bytes: number;
}

export interface AdminAgentDetail {
	agent_id: string;
	hostname: string | null;
	display_name: string | null;
	os: string | null;
	os_name: string | null;
	os_version: string | null;
	arch: string | null;
	cpu_model: string | null;
	agent_version: string | null;
	region: string | null;
	online: boolean;
	last_seen_ms: number | null;
	created_at_ms: number | null;
	egress_ipv4: string | null;
	egress_ipv6: string | null;
	interfaces: AdminAgentInterface[];
}

export type NotificationChannelKind = "bark" | "webhook";

export interface BarkChannelConfig {
	url: string;
	device_key: string;
	sound?: string;
	group?: string;
	icon?: string;
	level?: string;
}

export interface WebhookChannelConfig {
	url: string;
	method: "POST" | "GET" | "PUT";
	headers?: Record<string, string>;
	body_template?: string;
}

export interface NotificationChannel {
	id: string;
	name: string;
	kind: NotificationChannelKind;
	enabled: boolean;
	config: BarkChannelConfig | WebhookChannelConfig;
	created_at_ms?: number;
	updated_at_ms?: number;
}

export interface NotificationGroup {
	id: string;
	name: string;
	channel_ids: string[];
	created_at_ms?: number;
	updated_at_ms?: number;
}

export type AlertRuleType =
	| "agent_offline"
	| "cpu_usage"
	| "memory_usage"
	| "disk_usage"
	| "load_average"
	| "agent_sla"
	| "service_down"
	| "service_sla"
	| "service_packet_loss"
	| "egress_ip_change"
	| "composite";

export interface AlertRule {
	id: string;
	name: string;
	enabled: boolean;
	rule_type: AlertRuleType;
	params: Record<string, unknown>;
	scope_groups: string[];
	scope_agents: string[];
	scope_services: string[];
	notification_group_id: string;
	cooldown_seconds: number;
	notify_recovery: boolean;
	created_at_ms?: number;
	updated_at_ms?: number;
}

export interface AgentMetadata {
	display_name: string | null;
	tags: string[];
	group_name: string | null;
	display_index: number;
	hide_for_guest: boolean;
	note: string | null;
	public_note: string | null;
	region: string | null;
	enable_ddns: boolean;
	ddns_profiles: string[];
	report_interval_seconds?: number | null;
	updated_ms?: number;
}

export interface AgentMetadataInput {
	display_name: string | null;
	tags: string[];
	group_name: string | null;
	display_index: number;
	hide_for_guest: boolean;
	note: string | null;
	public_note: string | null;
	region: string;
	enable_ddns: boolean;
	ddns_profiles: string[];
	report_interval_seconds?: number | null;
}

export interface IssuedAgentCredential {
	agent_id: string;
	token: string;
}

export type ServiceKind = "http" | "https" | "tcp" | "icmp";

export interface AdminService {
	id: string;
	name: string;
	kind: ServiceKind;
	target: string;
	interval_seconds: number;
	timeout_ms: number;
	enabled: boolean;
	groups: string[];
	agents: string[];
	created_ms?: number;
	updated_ms?: number;
}

export interface ServiceInput {
	id?: string;
	name: string;
	kind: ServiceKind;
	target: string;
	interval_seconds?: number;
	timeout_ms?: number;
	enabled?: boolean;
	groups: string[];
	agents: string[];
}

export interface DdnsProfile {
	id: string;
	name: string;
	provider: string;
	enable_ipv4: boolean;
	enable_ipv6: boolean;
	max_retries: number;
	domains: string[];
	access_id: string;
	access_secret: string;
	webhook_url: string;
	webhook_method: number;
	webhook_request_type: number;
	webhook_request_body: string;
	webhook_headers: string;
	ipv4_source: string;
	ipv4_interface: string;
	ipv4_match: string;
	ipv6_source: string;
	ipv6_interface: string;
	ipv6_match: string;
	notify_success_group_id: string;
	notify_failure_group_id: string;
	created_ms?: number;
	updated_ms?: number;
}

export interface DdnsProfileInput {
	id?: string;
	name: string;
	provider: string;
	enable_ipv4: boolean;
	enable_ipv6: boolean;
	max_retries: number;
	domains: string[];
	access_id: string;
	access_secret: string;
	webhook_url: string;
	webhook_method: number;
	webhook_request_type: number;
	webhook_request_body: string;
	webhook_headers: string;
	ipv4_source: string;
	ipv4_interface: string;
	ipv4_match: string;
	ipv6_source: string;
	ipv6_interface: string;
	ipv6_match: string;
	notify_success_group_id: string;
	notify_failure_group_id: string;
}

export interface AdminLink {
	name: string;
	url: string;
}

export interface AdminSettings {
	site_title: string;
	site_description: string;
	logo_url: string;
	links: AdminLink[];
	default_locale: string;
	show_flag: boolean;
	disable_cartoon: boolean;
	reduce_motion: boolean;
	show_tag: boolean;
	show_tag_count: boolean;
	show_net_transfer: boolean;
	force_use_svg_flag: boolean;
	fixed_top_server_name: boolean;
	disable_index: boolean;
	show_ip_info: boolean;
	show_server_detail_summary: boolean;
	show_online_periods: boolean;
	show_version_guest: boolean;
	show_version_auth: boolean;
	offline_missed_reports: number;
	offline_after_seconds: number;
	fetch_interval_ms: number;
	font_family: string;
	theme_color: string;
	size_unit: "binary" | "decimal";
	speed_unit: "bytes" | "bits";
	report_http_url: string;
	report_ws_url: string;
	report_tcp_url: string;
	report_channels: string[];
	custom_css: string;
	custom_html: string;
	web_listen: string;
	web_tls_cert: string;
	web_tls_key: string;
	http_tls_cert: string;
	http_tls_key: string;
	ws_tls_cert: string;
	ws_tls_key: string;
	tls_reload_interval_seconds: number;
	http_listen: string;
	ws_listen: string;
	tcp_listen: string;
}

export const DEFAULT_ADMIN_SETTINGS: AdminSettings = {
	site_title: "Lanx",
	site_description: "",
	logo_url: "",
	links: [],
	default_locale: "zh-Hans",
	show_flag: false,
	disable_cartoon: true,
	reduce_motion: false,
	show_tag: false,
	show_tag_count: false,
	show_net_transfer: false,
	force_use_svg_flag: false,
	fixed_top_server_name: false,
	disable_index: false,
	show_ip_info: false,
	show_server_detail_summary: false,
	show_online_periods: false,
	show_version_guest: true,
	show_version_auth: true,
	offline_missed_reports: 3,
	offline_after_seconds: 15,
	fetch_interval_ms: 5000,
	font_family: "Inter, system-ui, sans-serif",
	theme_color: "",
	size_unit: "decimal",
	speed_unit: "bits",
	report_http_url: "",
	report_ws_url: "",
	report_tcp_url: "",
	report_channels: [],
	custom_css: "",
	custom_html: "",
	web_listen: "",
	web_tls_cert: "",
	web_tls_key: "",
	http_tls_cert: "",
	http_tls_key: "",
	ws_tls_cert: "",
	ws_tls_key: "",
	tls_reload_interval_seconds: 3600,
	http_listen: "",
	ws_listen: "",
	tcp_listen: "",
};

export const SUPPORTED_LOCALES = [
	"zh-Hans",
	"zh-Hant",
	"en-US",
	"ja-JP",
] as const;

export type SupportedLocale = (typeof SUPPORTED_LOCALES)[number];

export type AdminPageTipKey =
	| "cron"
	| "notification"
	| "alert-rule"
	| "nat"
	| "notification-group"
	| "transfer"
	| "terminal"
	| "settings-frontends"
	| "settings-backup"
	| "settings-database"
	| "settings-user"
	| "settings-online-user"
	| "settings-waf"
	| "settings-api-tokens"
	| "settings-mcp-oauth"
	| "mcp-authorize";
