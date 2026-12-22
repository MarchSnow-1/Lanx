// Lanx API 客户端，封装公开与私有接口请求、响应校验与错误映射
//
// Lanx API client wrapping public and private requests, response validation and error mapping

import {
	ApiError,
	type ApiRequestOptions,
	CLIENT_ERROR_INVALID_RESPONSE,
	requestJson,
} from "@/lib/http";
import type {
	AdminAgent,
	AdminAgentCredentials,
	AdminAgentsResponse,
	AgentReport,
	AgentServiceSeriesResponse,
	AgentSummary,
	AgentsResponse,
	DiskMetrics,
	HistoryResponse,
	LoginResponse,
	LogoutResponse,
	Metrics,
	NetworkMetrics,
	OnlineDay,
	OnlineHistoryResponse,
	OnlinePeriod,
	PublicAgentDetail,
	PublicAgentSummary,
	PublicAgentsResponse,
	PublicConfigResponse,
	PublicService,
	PublicServicesResponse,
	ServiceDaily,
	ServiceLatest,
	ServiceProbeResult,
	SessionResponse,
	TrafficResponse,
} from "@/types/lanx-api";

export { isUnauthorizedError } from "@/lib/http";

// 历史查询的默认与最大条数，与 API 契约保持一致
// Default and maximum history counts, kept in line with the API contract
export const DEFAULT_HISTORY_LIMIT = 120;
export const MAX_HISTORY_LIMIT = 1000;

// 流量查询默认跨度（天）与接口过滤上限，与 API 契约保持一致
// Default traffic range in days and interface filter length limit, kept in line with the API contract
export const DEFAULT_TRAFFIC_DAYS = 30;
export const MAX_TRAFFIC_DAYS = 366;

function isRecord(value: unknown): value is Record<string, unknown> {
	return typeof value === "object" && value !== null && !Array.isArray(value);
}

function invalidResponse(): ApiError {
	return new ApiError(
		"Invalid API response",
		0,
		undefined,
		CLIENT_ERROR_INVALID_RESPONSE,
	);
}

function isFiniteNumber(value: unknown): value is number {
	return typeof value === "number" && Number.isFinite(value);
}

function isNullableNumber(value: unknown): value is number | null {
	return value === null || isFiniteNumber(value);
}

function isLoadLike(value: unknown): boolean {
	return (
		isRecord(value) &&
		isFiniteNumber(value.one) &&
		isFiniteNumber(value.five) &&
		isFiniteNumber(value.fifteen)
	);
}

function isDiskLike(value: unknown): value is DiskMetrics {
	return (
		isRecord(value) &&
		typeof value.name === "string" &&
		typeof value.total_bytes === "number" &&
		typeof value.used_bytes === "number" &&
		typeof value.read_bytes_per_sec === "number" &&
		typeof value.write_bytes_per_sec === "number"
	);
}

function isNetworkLike(value: unknown): value is NetworkMetrics {
	return (
		isRecord(value) &&
		typeof value.interface === "string" &&
		typeof value.rx_bytes === "number" &&
		typeof value.tx_bytes === "number" &&
		typeof value.rx_bytes_per_sec === "number" &&
		typeof value.tx_bytes_per_sec === "number"
	);
}

function isProcessLike(value: unknown): boolean {
	return isRecord(value) && typeof value.total === "number";
}

function isConnectionLike(value: unknown): boolean {
	return (
		isRecord(value) &&
		typeof value.tcp === "number" &&
		typeof value.udp === "number"
	);
}

// 进程数与连接数在旧版上报里可能缺省；缺省或 null 视为合法，存在时校验形状
// Process count and connection fields may be absent in older reports; absent or null is accepted, present values must match the shape
function hasValidOptionalMetrics(metrics: Record<string, unknown>): boolean {
	const processes = metrics.processes;
	const connections = metrics.connections;
	if (
		processes !== undefined &&
		processes !== null &&
		!isProcessLike(processes)
	) {
		return false;
	}
	if (
		connections !== undefined &&
		connections !== null &&
		!isConnectionLike(connections)
	) {
		return false;
	}
	return true;
}

function isNullableString(value: unknown): value is string | null {
	return value === null || typeof value === "string";
}

function isNullableFiniteNumber(value: unknown): value is number | null {
	return value === null || isFiniteNumber(value);
}

function isAdminAgentLike(value: unknown): value is AdminAgent {
	return (
		isRecord(value) &&
		typeof value.agent_id === "string" &&
		(value.source === "config" || value.source === "webui") &&
		typeof value.online === "boolean" &&
		isNullableFiniteNumber(value.last_seen_ms) &&
		isNullableString(value.hostname) &&
		isNullableString(value.os) &&
		isNullableString(value.arch) &&
		(value.agent_version === undefined ||
			isNullableString(value.agent_version)) &&
		isNullableFiniteNumber(value.created_at_ms)
	);
}

function parseCredentials(
	data: Record<string, unknown>,
): AdminAgentCredentials {
	if (typeof data.agent_id !== "string" || typeof data.token !== "string") {
		throw invalidResponse();
	}
	return { ok: true, agent_id: data.agent_id, token: data.token };
}

function isAgentReportLike(value: unknown): value is AgentReport {
	if (!isRecord(value)) return false;
	if (
		typeof value.agent_id !== "string" ||
		typeof value.hostname !== "string" ||
		typeof value.os !== "string" ||
		typeof value.arch !== "string" ||
		(value.agent_version !== undefined &&
			typeof value.agent_version !== "string") ||
		typeof value.timestamp_ms !== "number"
	) {
		return false;
	}
	const optionalText = [
		value.os_name,
		value.os_version,
		value.cpu_model,
		value.region,
		value.public_ip,
	];
	if (
		!optionalText.every((item) => item === undefined || isNullableString(item))
	) {
		return false;
	}
	const serviceResults = value.service_results;
	if (
		serviceResults !== undefined &&
		serviceResults !== null &&
		!(
			Array.isArray(serviceResults) &&
			serviceResults.every(isServiceProbeResultLike)
		)
	) {
		return false;
	}
	if (!isMetricsLike(value.metrics)) return false;
	return true;
}

function isMetricsLike(metrics: unknown): metrics is Metrics {
	if (!isRecord(metrics)) return false;
	const cpu = metrics.cpu;
	const memory = metrics.memory;
	const load = metrics.load;
	return (
		isRecord(cpu) &&
		typeof cpu.usage_percent === "number" &&
		isRecord(memory) &&
		typeof memory.total_bytes === "number" &&
		typeof memory.used_bytes === "number" &&
		typeof memory.swap_total_bytes === "number" &&
		typeof memory.swap_used_bytes === "number" &&
		typeof metrics.uptime_seconds === "number" &&
		Array.isArray(metrics.disks) &&
		metrics.disks.every(isDiskLike) &&
		Array.isArray(metrics.networks) &&
		metrics.networks.every(isNetworkLike) &&
		hasValidOptionalMetrics(metrics as Metrics & Record<string, unknown>) &&
		(load === undefined || load === null || isLoadLike(load))
	);
}

function isServiceProbeResultLike(value: unknown): value is ServiceProbeResult {
	return (
		isRecord(value) &&
		typeof value.service_id === "string" &&
		typeof value.ok === "boolean" &&
		isNullableNumber(value.latency_ms) &&
		typeof value.checked_ms === "number" &&
		(value.message === undefined || isNullableString(value.message))
	);
}

function isAgentSummaryLike(value: unknown): value is AgentSummary {
	if (!isRecord(value)) return false;
	const metadataText = [
		value.os_name,
		value.os_version,
		value.cpu_model,
		value.region,
		value.public_ip,
		value.display_name,
		value.group_name,
		value.note,
		value.public_note,
	];
	const validMetadata =
		metadataText.every(
			(item) => item === undefined || isNullableString(item),
		) &&
		(value.tags === undefined ||
			value.tags === null ||
			(Array.isArray(value.tags) &&
				value.tags.every((item) => typeof item === "string"))) &&
		(value.display_index === undefined ||
			value.display_index === null ||
			typeof value.display_index === "number") &&
		(value.hide_for_guest === undefined ||
			value.hide_for_guest === null ||
			typeof value.hide_for_guest === "boolean");
	return (
		validMetadata &&
		typeof value.agent_id === "string" &&
		typeof value.hostname === "string" &&
		typeof value.os === "string" &&
		typeof value.arch === "string" &&
		(value.agent_version === undefined ||
			typeof value.agent_version === "string") &&
		typeof value.last_seen_ms === "number" &&
		typeof value.online === "boolean" &&
		(value.latest === null || isAgentReportLike(value.latest))
	);
}

function isPublicAgentLike(value: unknown): value is PublicAgentSummary {
	if (!isRecord(value)) return false;
	const metadataText = [
		value.os_name,
		value.os_version,
		value.cpu_model,
		value.region,
		value.public_ip,
		value.display_name,
		value.group_name,
		value.public_note,
	];
	const validMetadata =
		metadataText.every(
			(item) => item === undefined || isNullableString(item),
		) &&
		(value.tags === undefined ||
			value.tags === null ||
			(Array.isArray(value.tags) &&
				value.tags.every((item) => typeof item === "string"))) &&
		(value.display_index === undefined ||
			value.display_index === null ||
			typeof value.display_index === "number");
	const numericKeys = [
		"uptime_seconds",
		"cpu_percent",
		"memory_total_bytes",
		"memory_used_bytes",
		"swap_total_bytes",
		"swap_used_bytes",
		"disk_total_bytes",
		"disk_used_bytes",
		"net_rx_bytes",
		"net_tx_bytes",
		"net_rx_bytes_per_sec",
		"net_tx_bytes_per_sec",
	];
	return (
		validMetadata &&
		typeof value.agent_id === "string" &&
		typeof value.hostname === "string" &&
		typeof value.os === "string" &&
		typeof value.arch === "string" &&
		(value.agent_version === undefined ||
			typeof value.agent_version === "string") &&
		isFiniteNumber(value.last_seen_ms) &&
		typeof value.online === "boolean" &&
		numericKeys.every((key) => isNullableNumber(value[key])) &&
		(value.load === null || isLoadLike(value.load))
	);
}

export const fetchSession = async (
	options?: ApiRequestOptions,
): Promise<SessionResponse> => {
	const data = await requestJson<Record<string, unknown>>(
		"/api/v1/auth/session",
		options,
	);
	const expires = data.expires_in_seconds;
	if (
		typeof data.authenticated !== "boolean" ||
		!(expires === null || typeof expires === "number") ||
		(data.server_version !== undefined &&
			typeof data.server_version !== "string")
	) {
		throw invalidResponse();
	}
	return {
		ok: true,
		authenticated: data.authenticated,
		expires_in_seconds: expires,
		server_version:
			typeof data.server_version === "string" ? data.server_version : undefined,
	};
};

export interface AuthMethodsResponse {
	require_password: boolean;
	require_totp: boolean;
	require_passkey: boolean;
}

export interface LoginPayload {
	username?: string;
	password?: string;
	totp_code?: string;
	passkey?: Record<string, unknown>;
}

export type LoginStepName = "passkey" | "totp";

export type LoginStepResult =
	| { completed: true; expires_in_seconds: number }
	| { completed: false; next: LoginStepName; login_token: string };

const DEFAULT_AUTH_METHODS: AuthMethodsResponse = {
	require_password: true,
	require_totp: false,
	require_passkey: false,
};

// 获取登录所需的认证方式；接口不可用时回退到仅密码登录
// Fetch required authentication methods; fall back to password-only when unavailable
export const getAuthMethods = async (
	options?: ApiRequestOptions,
): Promise<AuthMethodsResponse> => {
	try {
		const data = await requestJson<Record<string, unknown>>(
			"/api/v1/auth/methods",
			{ signal: options?.signal },
		);
		return {
			require_password:
				typeof data.require_password === "boolean"
					? data.require_password
					: true,
			require_totp:
				typeof data.require_totp === "boolean" ? data.require_totp : false,
			require_passkey:
				typeof data.require_passkey === "boolean"
					? data.require_passkey
					: false,
		};
	} catch {
		return DEFAULT_AUTH_METHODS;
	}
};

export const startPasskeyAuth = async (
	options?: ApiRequestOptions,
): Promise<Record<string, unknown>> => {
	return requestJson<Record<string, unknown>>("/api/v1/auth/passkey/start", {
		method: "POST",
		body: JSON.stringify({}),
		signal: options?.signal,
	});
};

// 用户名与密码只作为本次请求体发送，调用方不得持久化它们
// The username and password are only sent in this request body; callers must not persist them
export const login = async (
	username: string,
	password: string,
	options?: ApiRequestOptions,
): Promise<LoginResponse> => {
	return loginWithFactors({ username, password }, options);
};

export const loginWithFactors = async (
	payload: LoginPayload,
	options?: ApiRequestOptions,
): Promise<LoginResponse> => {
	const data = await requestJson<Record<string, unknown>>(
		"/api/v1/auth/login",
		{
			method: "POST",
			body: JSON.stringify(payload),
			signal: options?.signal,
		},
	);
	if (typeof data.expires_in_seconds !== "number") throw invalidResponse();
	return { ok: true, expires_in_seconds: data.expires_in_seconds };
};

function parseLoginStepResult(data: Record<string, unknown>): LoginStepResult {
	if (typeof data.expires_in_seconds === "number") {
		return { completed: true, expires_in_seconds: data.expires_in_seconds };
	}
	if (
		(data.next === "passkey" || data.next === "totp") &&
		typeof data.login_token === "string"
	) {
		return {
			completed: false,
			next: data.next,
			login_token: data.login_token,
		};
	}
	throw invalidResponse();
}

// 分步登录请求按启用顺序逐项校验，每步只携带当前认证方式的凭据与短期登录令牌
// Staged login requests verify one enabled factor at a time, carrying only the current factor's credential and the short-lived login token
export const loginPasswordStep = async (
	username: string,
	password: string,
	options?: ApiRequestOptions,
): Promise<LoginStepResult> => {
	const data = await requestJson<Record<string, unknown>>(
		"/api/v1/auth/login/password",
		{
			method: "POST",
			body: JSON.stringify({ username, password }),
			signal: options?.signal,
		},
	);
	return parseLoginStepResult(data);
};

export const loginPasskeyStep = async (
	input: { login_token?: string; passkey: Record<string, unknown> },
	options?: ApiRequestOptions,
): Promise<LoginStepResult> => {
	const data = await requestJson<Record<string, unknown>>(
		"/api/v1/auth/login/passkey",
		{
			method: "POST",
			body: JSON.stringify(input),
			signal: options?.signal,
		},
	);
	return parseLoginStepResult(data);
};

export const loginTotpStep = async (
	input: { login_token?: string; totp_code: string },
	options?: ApiRequestOptions,
): Promise<LoginStepResult> => {
	const data = await requestJson<Record<string, unknown>>(
		"/api/v1/auth/login/totp",
		{
			method: "POST",
			body: JSON.stringify(input),
			signal: options?.signal,
		},
	);
	return parseLoginStepResult(data);
};

export const logout = async (
	options?: ApiRequestOptions,
): Promise<LogoutResponse> => {
	// 登出请求体使用 JSON 空对象：服务端要求 Content-Type: application/json 并接受空对象
	// Logout sends a JSON empty object: the server requires Content-Type: application/json and accepts an empty object
	await requestJson<Record<string, unknown>>("/api/v1/auth/logout", {
		method: "POST",
		body: JSON.stringify({}),
		signal: options?.signal,
	});
	return { ok: true };
};

export const fetchAgents = async (
	options?: ApiRequestOptions,
): Promise<AgentsResponse> => {
	const data = await requestJson<Record<string, unknown>>(
		"/api/v1/agents",
		options,
	);
	if (
		!Array.isArray(data.agents) ||
		typeof data.server_time_ms !== "number" ||
		typeof data.offline_after_seconds !== "number" ||
		!data.agents.every(isAgentSummaryLike)
	) {
		throw invalidResponse();
	}
	return {
		ok: true,
		server_time_ms: data.server_time_ms,
		offline_after_seconds: data.offline_after_seconds,
		agents: data.agents,
	};
};

export const fetchHistory = async (
	agentId: string,
	limit: number = DEFAULT_HISTORY_LIMIT,
	options?: ApiRequestOptions,
): Promise<HistoryResponse> => {
	const path = `/api/v1/agents/${encodeURIComponent(agentId)}/history?limit=${limit}`;
	const data = await requestJson<Record<string, unknown>>(path, options);
	if (
		typeof data.agent_id !== "string" ||
		!Array.isArray(data.history) ||
		!data.history.every(isAgentReportLike)
	) {
		throw invalidResponse();
	}
	return {
		ok: true,
		agent_id: data.agent_id,
		history: data.history as AgentReport[],
	};
};

// 公开主页：未登录可读，仅返回摘要字段；public_homepage=false 时服务端返回 401
// Public homepage: readable without a session and limited to summary fields; the server returns 401 when public_homepage=false
export const fetchPublicAgents = async (
	options?: ApiRequestOptions,
): Promise<PublicAgentsResponse> => {
	const data = await requestJson<Record<string, unknown>>(
		"/api/v1/public/agents",
		options,
	);
	if (
		!Array.isArray(data.agents) ||
		!isFiniteNumber(data.server_time_ms) ||
		!isFiniteNumber(data.offline_after_seconds) ||
		!data.agents.every(isPublicAgentLike)
	) {
		throw invalidResponse();
	}
	return {
		ok: true,
		server_time_ms: data.server_time_ms,
		offline_after_seconds: data.offline_after_seconds,
		agents: data.agents,
	};
};

export interface TrafficQuery {
	from?: string;
	to?: string;
	interface?: string;
}

function parseTrafficResponse(data: Record<string, unknown>): TrafficResponse {
	const totals = data.totals;
	const validDays =
		Array.isArray(data.days) &&
		data.days.every(
			(item) =>
				isRecord(item) &&
				typeof item.day === "string" &&
				isFiniteNumber(item.rx_bytes) &&
				isFiniteNumber(item.tx_bytes),
		);
	if (
		typeof data.agent_id !== "string" ||
		typeof data.from !== "string" ||
		typeof data.to !== "string" ||
		typeof data.timezone !== "string" ||
		!validDays ||
		!isRecord(totals) ||
		!isFiniteNumber(totals.rx_bytes) ||
		!isFiniteNumber(totals.tx_bytes)
	) {
		throw invalidResponse();
	}
	return {
		ok: true,
		agent_id: data.agent_id,
		from: data.from,
		to: data.to,
		timezone: data.timezone,
		days: data.days as TrafficResponse["days"],
		totals: { rx_bytes: totals.rx_bytes, tx_bytes: totals.tx_bytes },
	};
}

async function requestTraffic(
	prefix: string,
	agentId: string,
	query: TrafficQuery = {},
	options?: ApiRequestOptions,
): Promise<TrafficResponse> {
	const params = new URLSearchParams();
	if (query.from) params.set("from", query.from);
	if (query.to) params.set("to", query.to);
	if (query.interface) params.set("interface", query.interface);
	const suffix = params.toString();
	const path = `${prefix}/${encodeURIComponent(agentId)}/traffic${suffix ? `?${suffix}` : ""}`;
	const data = await requestJson<Record<string, unknown>>(path, options);
	return parseTrafficResponse(data);
}

// 按日流量：私有端点需会话；from/to 为 UTC 日期（YYYY-MM-DD），interface 可选做网卡过滤
// Daily traffic: the private endpoint requires a session; from/to are UTC dates (YYYY-MM-DD) and interface is an optional NIC filter
export const fetchTraffic = (
	agentId: string,
	query: TrafficQuery = {},
	options?: ApiRequestOptions,
): Promise<TrafficResponse> =>
	requestTraffic("/api/v1/agents", agentId, query, options);

// 公开按日流量：匿名可读，仅对访客可见主机返回数据
// Public daily traffic: readable anonymously and only for agents visible to guests
export const fetchPublicTraffic = (
	agentId: string,
	query: TrafficQuery = {},
	options?: ApiRequestOptions,
): Promise<TrafficResponse> =>
	requestTraffic("/api/v1/public/agents", agentId, query, options);

// 管理后台主机列表：配置来源与数据库来源合并，未上报条目字段可能为 null
// Admin host list: config and database sources merged; fields can be null for entries that have not reported
export const fetchAdminAgents = async (
	options?: ApiRequestOptions,
): Promise<AdminAgentsResponse> => {
	const data = await requestJson<Record<string, unknown>>(
		"/api/v1/admin/agents",
		options,
	);
	if (!Array.isArray(data.agents) || !data.agents.every(isAdminAgentLike)) {
		throw invalidResponse();
	}
	return { ok: true, agents: data.agents };
};

// 创建后服务端只返回一次 token，前端仅保存在调用方的临时状态里
// The server returns the token once after creation; the frontend keeps it only in the caller's transient state
export const createAdminAgent = async (
	options?: ApiRequestOptions,
): Promise<AdminAgentCredentials> => {
	const data = await requestJson<Record<string, unknown>>(
		"/api/v1/admin/agents",
		{
			method: "POST",
			body: JSON.stringify({}),
			signal: options?.signal,
		},
	);
	return parseCredentials(data);
};

export const rotateAdminAgent = async (
	agentId: string,
	options?: ApiRequestOptions,
): Promise<AdminAgentCredentials> => {
	const data = await requestJson<Record<string, unknown>>(
		`/api/v1/admin/agents/${encodeURIComponent(agentId)}/rotate`,
		{
			method: "POST",
			body: JSON.stringify({}),
			signal: options?.signal,
		},
	);
	return parseCredentials(data);
};

export const deleteAdminAgent = async (
	agentId: string,
	options?: ApiRequestOptions,
): Promise<{ ok: true }> => {
	await requestJson<Record<string, unknown>>(
		`/api/v1/admin/agents/${encodeURIComponent(agentId)}/delete`,
		{
			method: "POST",
			body: JSON.stringify({}),
			signal: options?.signal,
		},
	);
	return { ok: true };
};

export const fetchPublicHistory = async (
	agentId: string,
	limit: number = DEFAULT_HISTORY_LIMIT,
	options?: ApiRequestOptions,
): Promise<HistoryResponse> => {
	const path = `/api/v1/public/agents/${encodeURIComponent(agentId)}/history?limit=${limit}`;
	const data = await requestJson<Record<string, unknown>>(path, options);
	if (
		typeof data.agent_id !== "string" ||
		!Array.isArray(data.history) ||
		!data.history.every(isAgentReportLike)
	) {
		throw invalidResponse();
	}
	return {
		ok: true,
		agent_id: data.agent_id,
		history: data.history as AgentReport[],
	};
};

export const fetchPublicAgent = async (
	agentId: string,
	options?: ApiRequestOptions,
): Promise<PublicAgentDetail> => {
	const data = await requestJson<Record<string, unknown>>(
		`/api/v1/public/agents/${encodeURIComponent(agentId)}`,
		options,
	);
	const agent = data.agent;
	if (
		typeof data.server_time_ms !== "number" ||
		typeof data.offline_after_seconds !== "number" ||
		!isRecord(agent) ||
		!isPublicAgentLike(agent) ||
		!isRecord(agent.latest) ||
		typeof agent.latest.timestamp_ms !== "number" ||
		!isMetricsLike(agent.latest.metrics)
	) {
		throw invalidResponse();
	}
	return {
		ok: true,
		server_time_ms: data.server_time_ms,
		offline_after_seconds: data.offline_after_seconds,
		agent: {
			...agent,
			latest: {
				timestamp_ms: agent.latest.timestamp_ms,
				metrics: agent.latest.metrics as Metrics,
			},
		},
	};
};

function isOnlinePeriodLike(value: unknown): value is OnlinePeriod {
	return (
		isRecord(value) &&
		isFiniteNumber(value.start_ms) &&
		isFiniteNumber(value.end_ms) &&
		typeof value.ongoing === "boolean"
	);
}

function isOnlineDayLike(value: unknown): value is OnlineDay {
	return (
		isRecord(value) &&
		typeof value.day === "string" &&
		isFiniteNumber(value.online_ms)
	);
}

async function requestOnlineHistory(
	prefix: string,
	agentId: string,
	days: number,
	options?: ApiRequestOptions,
): Promise<OnlineHistoryResponse> {
	const data = await requestJson<Record<string, unknown>>(
		`${prefix}/${encodeURIComponent(agentId)}/online-history?days=${days}`,
		options,
	);
	if (
		typeof data.agent_id !== "string" ||
		typeof data.days !== "number" ||
		typeof data.max_days !== "number" ||
		typeof data.timezone !== "string" ||
		typeof data.window_start_ms !== "number" ||
		typeof data.window_end_ms !== "number" ||
		typeof data.total_online_ms !== "number" ||
		(data.sla_percent !== null && typeof data.sla_percent !== "number") ||
		(data.observed_start_ms !== undefined &&
			data.observed_start_ms !== null &&
			typeof data.observed_start_ms !== "number") ||
		(data.total_offline_ms !== undefined &&
			typeof data.total_offline_ms !== "number") ||
		(data.total_no_data_ms !== undefined &&
			typeof data.total_no_data_ms !== "number") ||
		(data.periods_visible !== undefined &&
			typeof data.periods_visible !== "boolean") ||
		typeof data.currently_online !== "boolean" ||
		!Array.isArray(data.periods) ||
		!data.periods.every(isOnlinePeriodLike) ||
		(data.no_data_periods !== undefined &&
			(!Array.isArray(data.no_data_periods) ||
				!data.no_data_periods.every(isOnlinePeriodLike))) ||
		!Array.isArray(data.daily) ||
		!data.daily.every(isOnlineDayLike)
	) {
		throw invalidResponse();
	}
	return {
		ok: true,
		agent_id: data.agent_id,
		days: data.days,
		max_days: data.max_days,
		timezone: data.timezone,
		window_start_ms: data.window_start_ms,
		window_end_ms: data.window_end_ms,
		observed_start_ms:
			data.observed_start_ms === undefined
				? undefined
				: (data.observed_start_ms as number | null),
		total_online_ms: data.total_online_ms,
		total_offline_ms:
			data.total_offline_ms === undefined
				? undefined
				: (data.total_offline_ms as number),
		total_no_data_ms:
			data.total_no_data_ms === undefined
				? undefined
				: (data.total_no_data_ms as number),
		sla_percent: data.sla_percent,
		currently_online: data.currently_online,
		periods_visible:
			data.periods_visible === undefined
				? undefined
				: (data.periods_visible as boolean),
		periods: data.periods as OnlinePeriod[],
		no_data_periods:
			data.no_data_periods === undefined
				? undefined
				: (data.no_data_periods as OnlinePeriod[]),
		daily: data.daily as OnlineDay[],
	};
}

// 在线历史：私有端点需会话；days 默认 7，上限取服务端 online_retention_days
// Online history: the private endpoint requires a session; days defaults to 7 and is bounded by the server's online_retention_days
export const fetchOnlineHistory = (
	agentId: string,
	days = 7,
	options?: ApiRequestOptions,
): Promise<OnlineHistoryResponse> =>
	requestOnlineHistory("/api/v1/agents", agentId, days, options);

export const fetchPublicOnlineHistory = (
	agentId: string,
	days = 7,
	options?: ApiRequestOptions,
): Promise<OnlineHistoryResponse> =>
	requestOnlineHistory("/api/v1/public/agents", agentId, days, options);

function isServiceLatestLike(value: unknown): value is ServiceLatest {
	return (
		isRecord(value) &&
		typeof value.agent_id === "string" &&
		typeof value.ok === "boolean" &&
		isNullableNumber(value.latency_ms) &&
		typeof value.checked_ms === "number"
	);
}

function isServiceDailyLike(value: unknown): value is ServiceDaily {
	return (
		isRecord(value) &&
		typeof value.day === "string" &&
		typeof value.up === "number" &&
		typeof value.down === "number" &&
		(value.avg_latency_ms === undefined ||
			isNullableNumber(value.avg_latency_ms))
	);
}

function isPublicServiceLike(value: unknown): value is PublicService {
	return (
		isRecord(value) &&
		typeof value.id === "string" &&
		typeof value.name === "string" &&
		typeof value.kind === "string" &&
		typeof value.enabled === "boolean" &&
		typeof value.uptime_percent_30d === "number" &&
		Array.isArray(value.latest) &&
		value.latest.every(isServiceLatestLike) &&
		Array.isArray(value.daily) &&
		value.daily.every(isServiceDailyLike)
	);
}

const parseServicesResponse = (
	data: Record<string, unknown>,
): PublicServicesResponse => {
	if (
		typeof data.server_time_ms !== "number" ||
		typeof data.revision !== "number" ||
		!Array.isArray(data.services) ||
		!data.services.every(isPublicServiceLike)
	) {
		throw invalidResponse();
	}
	return {
		ok: true,
		server_time_ms: data.server_time_ms,
		revision: data.revision,
		// 公开服务条目只保留契约字段，响应中的内部 target 等额外字段在解析时丢弃
		// Keep only contract fields on public service entries so extra fields such as the internal target are dropped while parsing
		services: data.services.map((service) => ({
			id: service.id,
			name: service.name,
			kind: service.kind,
			enabled: service.enabled,
			latest: service.latest,
			daily: service.daily,
			uptime_percent_30d: service.uptime_percent_30d,
		})),
	};
};

export const fetchPublicServices = async (
	options?: ApiRequestOptions,
): Promise<PublicServicesResponse> =>
	parseServicesResponse(
		await requestJson<Record<string, unknown>>(
			"/api/v1/public/services",
			options,
		),
	);

export const fetchServices = async (
	options?: ApiRequestOptions,
): Promise<PublicServicesResponse> =>
	parseServicesResponse(
		await requestJson<Record<string, unknown>>("/api/v1/services", options),
	);

function isAgentServiceSeriesPointLike(value: unknown): boolean {
	return (
		isRecord(value) &&
		typeof value.created_at === "number" &&
		isNullableNumber(value.avg_delay) &&
		isNullableNumber(value.failure_rate)
	);
}

function isAgentServiceSeriesItemLike(value: unknown): boolean {
	return (
		isRecord(value) &&
		typeof value.id === "string" &&
		typeof value.name === "string" &&
		typeof value.kind === "string" &&
		Array.isArray(value.points) &&
		value.points.every(isAgentServiceSeriesPointLike)
	);
}

async function requestAgentServiceSeries(
	path: string,
	options?: ApiRequestOptions,
): Promise<AgentServiceSeriesResponse> {
	const data = await requestJson<Record<string, unknown>>(path, options);
	if (
		typeof data.server_time_ms !== "number" ||
		typeof data.agent_id !== "string" ||
		typeof data.bucket_ms !== "number" ||
		typeof data.range_ms !== "number" ||
		!Array.isArray(data.services) ||
		!data.services.every(isAgentServiceSeriesItemLike)
	) {
		throw invalidResponse();
	}
	return {
		ok: true,
		server_time_ms: data.server_time_ms,
		agent_id: data.agent_id,
		bucket_ms: data.bucket_ms,
		range_ms: data.range_ms,
		services: data.services as AgentServiceSeriesResponse["services"],
	};
}

export const fetchPublicAgentServiceSeries = (
	agentId: string,
	options?: ApiRequestOptions,
): Promise<AgentServiceSeriesResponse> =>
	requestAgentServiceSeries(
		`/api/v1/public/agents/${encodeURIComponent(agentId)}/service-series`,
		options,
	);

export const fetchAgentServiceSeries = (
	agentId: string,
	options?: ApiRequestOptions,
): Promise<AgentServiceSeriesResponse> =>
	requestAgentServiceSeries(
		`/api/v1/agents/${encodeURIComponent(agentId)}/service-series`,
		options,
	);

export const fetchPublicConfig = async (
	options?: ApiRequestOptions,
): Promise<PublicConfigResponse> => {
	const data = await requestJson<Record<string, unknown>>(
		"/api/v1/public/config",
		options,
	);
	if (!isRecord(data.config)) throw invalidResponse();
	return { ok: true, config: data.config };
};
