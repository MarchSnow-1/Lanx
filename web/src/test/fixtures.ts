// 提供公开与私有 API 的通用测试夹具
//
// Shared fixtures for public and private API responses

import type {
	AdminAgent,
	AdminAgentCredentials,
	AdminAgentsResponse,
	AgentReport,
	AgentServiceSeriesItem,
	AgentServiceSeriesResponse,
	AgentSummary,
	AgentsResponse,
	ConnectionMetrics,
	CpuMetrics,
	HistoryResponse,
	MemoryMetrics,
	Metrics,
	OnlineDay,
	OnlineHistoryResponse,
	OnlinePeriod,
	ProcessMetrics,
	PublicAgentDetail,
	PublicAgentSummary,
	PublicAgentsResponse,
	PublicConfigResponse,
	PublicService,
	PublicServicesResponse,
	SessionResponse,
	TrafficDay,
	TrafficResponse,
} from "@/types/lanx-api";

// Lanx 测试夹具：字段与 API 契约及监控扩展一致，使用 example 占位命名与文档示例地址
// Lanx test fixtures follow the API contract and monitoring extensions, using example placeholder names and documentation example addresses

const KiB = 1024;
const MiB = 1024 * KiB;
const GiB = 1024 * MiB;

export const BASE_TIMESTAMP_MS = 1_700_000_000_000;
export const EXAMPLE_REGION = "US";
export const EXAMPLE_PUBLIC_IP = "192.0.2.10";

export function createProcessMetrics(
	overrides: Partial<ProcessMetrics> = {},
): ProcessMetrics {
	return { total: 120, ...overrides };
}

export function createConnections(
	overrides: Partial<ConnectionMetrics> = {},
): ConnectionMetrics {
	return { tcp: 42, udp: 7, ...overrides };
}

export interface ReportOverrides extends Omit<Partial<AgentReport>, "metrics"> {
	metrics?: Partial<Omit<Metrics, "cpu" | "memory">> & {
		cpu?: Partial<CpuMetrics>;
		memory?: Partial<MemoryMetrics>;
	};
}

export function createReport(overrides: ReportOverrides = {}): AgentReport {
	const { metrics: metricsOverrides, ...rest } = overrides;
	const baseMetrics: Metrics = {
		cpu: { usage_percent: 12, per_core_percent: [10, 14] },
		memory: {
			total_bytes: 8 * GiB,
			used_bytes: 4 * GiB,
			available_bytes: 4 * GiB,
			swap_total_bytes: 2 * GiB,
			swap_used_bytes: 512 * MiB,
		},
		disks: [
			{
				name: "example-disk",
				mount_point: "/",
				total_bytes: 100 * GiB,
				used_bytes: 40 * GiB,
				available_bytes: 60 * GiB,
				read_bytes: 1 * GiB,
				write_bytes: 2 * GiB,
				read_bytes_per_sec: 1 * MiB,
				write_bytes_per_sec: 2 * MiB,
			},
		],
		networks: [
			{
				interface: "example0",
				rx_bytes: 2 * GiB,
				tx_bytes: 1 * GiB,
				rx_bytes_per_sec: 1 * MiB,
				tx_bytes_per_sec: 2 * MiB,
			},
		],
		processes: createProcessMetrics(),
		connections: createConnections(),
		load: { one: 0.12, five: 0.45, fifteen: 0.78 },
		uptime_seconds: 86_400,
	};

	const mergedMetrics: Metrics = {
		...baseMetrics,
		...metricsOverrides,
		cpu: { ...baseMetrics.cpu, ...(metricsOverrides?.cpu ?? {}) },
		memory: { ...baseMetrics.memory, ...(metricsOverrides?.memory ?? {}) },
	};

	return {
		schema_version: 1,
		agent_id: "example-agent-01",
		hostname: "example-edge-01",
		os: "linux",
		arch: "x86_64",
		agent_version: "0.1.0",
		os_name: "Example Linux",
		os_version: "24.04",
		cpu_model: "Example CPU 8-Core",
		region: EXAMPLE_REGION,
		public_ip: EXAMPLE_PUBLIC_IP,
		service_results: [],
		timestamp_ms: BASE_TIMESTAMP_MS,
		...rest,
		metrics: mergedMetrics,
	};
}

export interface AgentOverrides extends Omit<Partial<AgentSummary>, "latest"> {
	latest?: AgentReport | null;
}

export function createAgent(overrides: AgentOverrides = {}): AgentSummary {
	return {
		agent_id: "example-agent-01",
		hostname: "example-edge-01",
		os: "linux",
		arch: "x86_64",
		agent_version: "0.1.0",
		last_seen_ms: BASE_TIMESTAMP_MS,
		online: true,
		latest: createReport(),
		os_name: "Example Linux",
		os_version: "24.04",
		cpu_model: "Example CPU 8-Core",
		region: EXAMPLE_REGION,
		public_ip: EXAMPLE_PUBLIC_IP,
		display_name: null,
		tags: [],
		group_name: null,
		display_index: 0,
		hide_for_guest: false,
		note: null,
		...overrides,
	};
}

export function createAgentsResponse(
	agents: AgentSummary[] = [createAgent()],
	overrides: Partial<Omit<AgentsResponse, "ok" | "agents">> = {},
): AgentsResponse {
	return {
		ok: true,
		server_time_ms: BASE_TIMESTAMP_MS + 1000,
		offline_after_seconds: 30,
		agents,
		...overrides,
	};
}

export function createPublicAgent(
	overrides: Partial<PublicAgentSummary> = {},
): PublicAgentSummary {
	return {
		agent_id: "example-agent-01",
		hostname: "example-edge-01",
		os: "linux",
		arch: "x86_64",
		agent_version: "0.1.0",
		last_seen_ms: BASE_TIMESTAMP_MS,
		online: true,
		uptime_seconds: 86_400,
		cpu_percent: 12,
		memory_total_bytes: 8 * GiB,
		memory_used_bytes: 4 * GiB,
		swap_total_bytes: 2 * GiB,
		swap_used_bytes: 512 * MiB,
		disk_total_bytes: 100 * GiB,
		disk_used_bytes: 40 * GiB,
		net_rx_bytes: 2 * GiB,
		net_tx_bytes: 1 * GiB,
		net_rx_bytes_per_sec: 1 * MiB,
		net_tx_bytes_per_sec: 2 * MiB,
		load: { one: 0.12, five: 0.45, fifteen: 0.78 },
		os_name: "Example Linux",
		os_version: "24.04",
		cpu_model: "Example CPU 8-Core",
		region: EXAMPLE_REGION,
		public_ip: EXAMPLE_PUBLIC_IP,
		display_name: null,
		tags: [],
		group_name: null,
		display_index: 0,
		...overrides,
	};
}

export function createPublicAgentsResponse(
	agents: PublicAgentSummary[] = [createPublicAgent()],
	overrides: Partial<Omit<PublicAgentsResponse, "ok" | "agents">> = {},
): PublicAgentsResponse {
	return {
		ok: true,
		server_time_ms: BASE_TIMESTAMP_MS + 1000,
		offline_after_seconds: 30,
		agents,
		...overrides,
	};
}

export function createPublicAgentDetail(
	agent: PublicAgentSummary = createPublicAgent(),
	report: AgentReport = createReport(),
): PublicAgentDetail {
	return {
		ok: true,
		server_time_ms: BASE_TIMESTAMP_MS + 1000,
		offline_after_seconds: 30,
		agent: {
			...agent,
			latest: { timestamp_ms: report.timestamp_ms, metrics: report.metrics },
		},
	};
}

export function createTrafficDay(
	day: string,
	rxBytes = 2 * GiB,
	txBytes = GiB,
): TrafficDay {
	return { day, rx_bytes: rxBytes, tx_bytes: txBytes };
}

export function createTrafficResponse(
	agentId = "example-agent-01",
	days: TrafficDay[] = [],
	overrides: Partial<Omit<TrafficResponse, "ok" | "agent_id" | "days">> = {},
): TrafficResponse {
	const totals = {
		rx_bytes: days.reduce((sum, day) => sum + day.rx_bytes, 0),
		tx_bytes: days.reduce((sum, day) => sum + day.tx_bytes, 0),
	};
	return {
		ok: true,
		agent_id: agentId,
		from: days[0]?.day ?? "2024-01-01",
		to: days[days.length - 1]?.day ?? "2024-01-30",
		timezone: "UTC",
		days,
		totals,
		...overrides,
	};
}

export function createHistoryResponse(
	agentId: string,
	history: AgentReport[],
): HistoryResponse {
	return { ok: true, agent_id: agentId, history };
}

export function createSessionResponse(
	authenticated: boolean,
	expiresInSeconds: number | null = authenticated ? 43_200 : null,
): SessionResponse {
	return { ok: true, authenticated, expires_in_seconds: expiresInSeconds };
}

export function createOnlinePeriod(
	overrides: Partial<OnlinePeriod> = {},
): OnlinePeriod {
	return {
		start_ms: BASE_TIMESTAMP_MS - 3_600_000,
		end_ms: BASE_TIMESTAMP_MS,
		ongoing: false,
		...overrides,
	};
}

export function createOnlineDay(
	day = "2024-01-01",
	onlineMs = 86_400_000,
): OnlineDay {
	return { day, online_ms: onlineMs };
}

export function createOnlineHistoryResponse(
	agentId = "example-agent-01",
	overrides: Partial<OnlineHistoryResponse> = {},
): OnlineHistoryResponse {
	const windowEnd = BASE_TIMESTAMP_MS;
	const windowStart = windowEnd - 7 * 86_400_000;
	return {
		ok: true,
		agent_id: agentId,
		days: 7,
		max_days: 30,
		timezone: "UTC",
		window_start_ms: windowStart,
		window_end_ms: windowEnd,
		total_online_ms: 7 * 86_400_000,
		sla_percent: 100,
		currently_online: true,
		periods: [
			createOnlinePeriod({
				start_ms: windowStart,
				end_ms: windowEnd,
				ongoing: true,
			}),
		],
		daily: [
			createOnlineDay("2024-01-01"),
			createOnlineDay("2024-01-02", 43_200_000),
		],
		...overrides,
	};
}

export function createPublicService(
	overrides: Partial<PublicService> = {},
): PublicService {
	return {
		id: "service-example-01",
		name: "Example HTTPS",
		kind: "https",
		enabled: true,
		latest: [
			{
				agent_id: "example-agent-01",
				ok: true,
				latency_ms: 42,
				checked_ms: BASE_TIMESTAMP_MS,
			},
		],
		daily: [
			{
				day: "2024-01-01",
				up: 1440,
				down: 0,
				avg_latency_ms: 42,
			},
		],
		uptime_percent_30d: 100,
		...overrides,
	};
}

export function createPublicServicesResponse(
	services: PublicService[] = [createPublicService()],
	overrides: Partial<Omit<PublicServicesResponse, "ok" | "services">> = {},
): PublicServicesResponse {
	return {
		ok: true,
		server_time_ms: BASE_TIMESTAMP_MS,
		revision: 1,
		services,
		...overrides,
	};
}

export function createAgentServiceSeries(
	agentId = "example-agent-01",
	services: AgentServiceSeriesItem[] = [
		{
			id: "service-example-01",
			name: "Example HTTPS",
			kind: "https",
			points: [
				{
					created_at: BASE_TIMESTAMP_MS - 120_000,
					avg_delay: 40,
					failure_rate: 0,
				},
				{
					created_at: BASE_TIMESTAMP_MS - 60_000,
					avg_delay: 42,
					failure_rate: 0,
				},
			],
		},
	],
): AgentServiceSeriesResponse {
	return {
		ok: true,
		server_time_ms: BASE_TIMESTAMP_MS,
		agent_id: agentId,
		bucket_ms: 60_000,
		range_ms: 86_400_000,
		services,
	};
}

export function createPublicConfigResponse(
	config: Record<string, unknown> = {},
): PublicConfigResponse {
	return { ok: true, config };
}

export function createAdminAgent(
	overrides: Partial<AdminAgent> = {},
): AdminAgent {
	return {
		agent_id: "agent-example-01",
		source: "config",
		online: true,
		last_seen_ms: BASE_TIMESTAMP_MS,
		hostname: "example-edge-01",
		os: "linux",
		arch: "x86_64",
		agent_version: "0.1.0",
		created_at_ms: null,
		...overrides,
	};
}

export function createAdminAgentsResponse(
	agents: AdminAgent[] = [createAdminAgent()],
): AdminAgentsResponse {
	return { ok: true, agents };
}

export function createAdminCredentials(
	overrides: Partial<Omit<AdminAgentCredentials, "ok">> = {},
): AdminAgentCredentials {
	return {
		ok: true,
		agent_id: "agent-example-01",
		token: "example-token-0123456789abcdef0123456789abcdef",
		...overrides,
	};
}

export function createAgentReportSeries(
	agentId: string,
	count: number,
	options: { stepMs?: number; startMs?: number; hostname?: string } = {},
): AgentReport[] {
	const stepMs = options.stepMs ?? 5000;
	const startMs = options.startMs ?? BASE_TIMESTAMP_MS;
	return Array.from({ length: count }, (_, index) =>
		createReport({
			agent_id: agentId,
			hostname: options.hostname ?? `${agentId}-host`,
			timestamp_ms: startMs + index * stepMs,
			metrics: {
				cpu: { usage_percent: index * 2 },
			},
		}),
	);
}
