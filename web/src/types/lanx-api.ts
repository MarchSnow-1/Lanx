// Lanx 后端 HTTP API 的数据结构，字段与 AgentReport 及公开/私有接口响应一致
// Lanx backend HTTP API data shapes matching AgentReport and public/private responses

export interface CpuMetrics {
	usage_percent: number;
	per_core_percent?: number[];
}

export interface MemoryMetrics {
	total_bytes: number;
	used_bytes: number;
	available_bytes: number;
	swap_total_bytes: number;
	swap_used_bytes: number;
}

export interface DiskMetrics {
	name: string;
	mount_point?: string;
	total_bytes: number;
	used_bytes: number;
	available_bytes: number;
	read_bytes?: number;
	write_bytes?: number;
	read_bytes_per_sec: number;
	write_bytes_per_sec: number;
}

export interface NetworkMetrics {
	interface: string;
	rx_bytes: number;
	tx_bytes: number;
	rx_bytes_per_sec: number;
	tx_bytes_per_sec: number;
}

export interface ProcessMetrics {
	total: number;
}

export interface ConnectionMetrics {
	tcp: number;
	udp: number;
}

export interface LoadAvg {
	one: number;
	five: number;
	fifteen: number;
}

export interface ServiceProbeResult {
	service_id: string;
	ok: boolean;
	latency_ms: number | null;
	checked_ms: number;
	message?: string | null;
}

export interface Metrics {
	cpu: CpuMetrics;
	memory: MemoryMetrics;
	disks: DiskMetrics[];
	networks: NetworkMetrics[];
	processes?: ProcessMetrics | null;
	connections?: ConnectionMetrics | null;
	load?: LoadAvg | null;
	uptime_seconds: number;
}

export interface AgentReport {
	schema_version: number;
	agent_id: string;
	hostname: string;
	os: string;
	arch: string;
	agent_version?: string;
	timestamp_ms: number;
	os_name?: string | null;
	os_version?: string | null;
	cpu_model?: string | null;
	region?: string | null;
	public_ip?: string | null;
	service_results?: ServiceProbeResult[];
	metrics: Metrics;
}

export interface AgentSummary {
	agent_id: string;
	hostname: string;
	os: string;
	arch: string;
	agent_version?: string;
	last_seen_ms: number;
	online: boolean;
	latest: AgentReport | null;
	os_name?: string | null;
	os_version?: string | null;
	cpu_model?: string | null;
	region?: string | null;
	public_ip?: string | null;
	display_name?: string | null;
	tags?: string[] | null;
	group_name?: string | null;
	display_index?: number | null;
	hide_for_guest?: boolean | null;
	note?: string | null;
	public_note?: string | null;
}

export interface AgentsResponse {
	ok: true;
	server_time_ms: number;
	offline_after_seconds: number;
	agents: AgentSummary[];
}

export interface HistoryResponse {
	ok: true;
	agent_id: string;
	history: AgentReport[];
}

export interface SessionResponse {
	ok: true;
	authenticated: boolean;
	expires_in_seconds: number | null;
	server_version?: string;
}

export interface LoginResponse {
	ok: true;
	expires_in_seconds: number;
}

export interface LogoutResponse {
	ok: true;
}

// 公开摘要接口只返回摘要与安全元数据；没有上报时数值字段为 null
// Public summary API returns only summary and safe metadata; numeric fields are null when no report exists
export interface PublicAgentSummary {
	agent_id: string;
	hostname: string;
	os: string;
	arch: string;
	agent_version?: string;
	last_seen_ms: number;
	online: boolean;
	uptime_seconds: number | null;
	cpu_percent: number | null;
	memory_total_bytes: number | null;
	memory_used_bytes: number | null;
	swap_total_bytes: number | null;
	swap_used_bytes: number | null;
	disk_total_bytes: number | null;
	disk_used_bytes: number | null;
	net_rx_bytes: number | null;
	net_tx_bytes: number | null;
	net_rx_bytes_per_sec: number | null;
	net_tx_bytes_per_sec: number | null;
	load: LoadAvg | null;
	os_name?: string | null;
	os_version?: string | null;
	cpu_model?: string | null;
	region?: string | null;
	public_ip?: string | null;
	display_name?: string | null;
	tags?: string[] | null;
	group_name?: string | null;
	display_index?: number | null;
	public_note?: string | null;
}

export interface PublicAgentsResponse {
	ok: true;
	server_time_ms: number;
	offline_after_seconds: number;
	agents: PublicAgentSummary[];
}

export interface PublicAgentDetail {
	ok: true;
	server_time_ms: number;
	offline_after_seconds: number;
	agent: PublicAgentSummary & {
		latest: {
			timestamp_ms: number;
			metrics: Metrics;
		};
	};
}

export interface OnlinePeriod {
	start_ms: number;
	end_ms: number;
	ongoing: boolean;
}

export interface OnlineDay {
	day: string;
	online_ms: number;
}

export interface OnlineHistoryResponse {
	ok: true;
	agent_id: string;
	days: number;
	max_days: number;
	timezone: string;
	window_start_ms: number;
	window_end_ms: number;
	observed_start_ms?: number | null;
	total_online_ms: number;
	total_offline_ms?: number;
	total_no_data_ms?: number;
	sla_percent: number | null;
	currently_online: boolean;
	periods_visible?: boolean;
	periods: OnlinePeriod[];
	no_data_periods?: OnlinePeriod[];
	daily: OnlineDay[];
}

export interface TrafficDay {
	day: string;
	rx_bytes: number;
	tx_bytes: number;
}

export interface TrafficResponse {
	ok: true;
	agent_id: string;
	from: string;
	to: string;
	timezone: string;
	days: TrafficDay[];
	totals: {
		rx_bytes: number;
		tx_bytes: number;
	};
}

export interface ServiceLatest {
	agent_id: string;
	ok: boolean;
	latency_ms: number | null;
	checked_ms: number;
}

export interface ServiceDaily {
	day: string;
	up: number;
	down: number;
	avg_latency_ms?: number | null;
}

export interface PublicService {
	id: string;
	name: string;
	kind: string;
	enabled: boolean;
	latest: ServiceLatest[];
	daily: ServiceDaily[];
	uptime_percent_30d: number;
}

export interface PublicServicesResponse {
	ok: true;
	server_time_ms: number;
	revision: number;
	services: PublicService[];
}

// 单个服务器上的服务延迟分钟级时序点
// Per-minute service latency point on one server
export interface AgentServiceSeriesPoint {
	created_at: number;
	avg_delay: number | null;
	failure_rate: number | null;
}

export interface AgentServiceSeriesItem {
	id: string;
	name: string;
	kind: string;
	points: AgentServiceSeriesPoint[];
}

// 按服务器返回的服务延迟时序，服务仅包含对该服务器生效且窗口内有结果的条目
// Per-server service latency series; services only include entries that apply to the server and have results in the window
export interface AgentServiceSeriesResponse {
	ok: true;
	server_time_ms: number;
	agent_id: string;
	bucket_ms: number;
	range_ms: number;
	services: AgentServiceSeriesItem[];
}

export interface PublicConfigResponse {
	ok: true;
	config: Record<string, unknown>;
}

// 管理后台主机条目：数据库管理的 agent 尚未上报时主机与上报字段为 null
// Admin host entry: host and report fields are null while a database-managed agent has not reported yet
export type AdminAgentSource = "config" | "webui";

export interface AdminAgent {
	agent_id: string;
	source: AdminAgentSource;
	online: boolean;
	last_seen_ms: number | null;
	hostname: string | null;
	os: string | null;
	arch: string | null;
	agent_version: string | null;
	created_at_ms: number | null;
}

export interface AdminAgentsResponse {
	ok: true;
	agents: AdminAgent[];
}

// 创建与轮换只返回一次 token，调用方不得写入浏览器存储
// Create and rotate return the token once; callers must not write it to browser storage
export interface AdminAgentCredentials {
	ok: true;
	agent_id: string;
	token: string;
}
