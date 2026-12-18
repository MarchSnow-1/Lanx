// 按路径模拟 Lanx API 响应并记录请求
//
// Path-based Lanx API response mock that records requests

import { vi } from "vitest";
import {
	createAdminAgentsResponse,
	createAdminCredentials,
	createAgentServiceSeries,
	createOnlineHistoryResponse,
	createPublicAgentDetail,
	createPublicAgentsResponse,
	createPublicConfigResponse,
	createPublicServicesResponse,
	createTrafficResponse,
} from "@/test/fixtures";

// Lanx API 的 fetch 路由 mock：记录每次请求并按 URL/方法返回固定 JSON 响应
// fetch router mock for the Lanx API: records every request and returns fixed JSON responses by URL/method

export interface RecordedRequest {
	url: string;
	method: string;
	body: string | null;
	headers: Record<string, string>;
}

export interface MockResult {
	status?: number;
	body: unknown;
}

export type FetchHandler = (
	request: RecordedRequest,
) => MockResult | Promise<MockResult> | undefined;

function normalizeHeaders(
	headers: HeadersInit | undefined,
): Record<string, string> {
	const result: Record<string, string> = {};
	if (!headers) return result;
	if (typeof Headers !== "undefined" && headers instanceof Headers) {
		headers.forEach((value, key) => {
			result[key.toLowerCase()] = value;
		});
		return result;
	}
	if (Array.isArray(headers)) {
		for (const [key, value] of headers) result[key.toLowerCase()] = value;
		return result;
	}
	for (const [key, value] of Object.entries(headers)) {
		if (value !== undefined) result[key.toLowerCase()] = String(value);
	}
	return result;
}

export function installFetchMock(handler: FetchHandler) {
	const requests: RecordedRequest[] = [];
	const mock = vi.fn(
		async (input: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
			const url =
				typeof input === "string"
					? input
					: input instanceof URL
						? input.toString()
						: input.url;
			const method = (init?.method ?? "GET").toUpperCase();
			const body = typeof init?.body === "string" ? init.body : null;
			const request: RecordedRequest = {
				url,
				method,
				body,
				headers: normalizeHeaders(init?.headers),
			};
			requests.push(request);
			const result = await handler(request);
			if (!result) {
				return {
					ok: false,
					status: 404,
					statusText: "Not Found",
					json: async () => ({ ok: false, error: "not_found" }),
				} as unknown as Response;
			}
			const status = result.status ?? 200;
			return {
				ok: status >= 200 && status < 300,
				status,
				statusText: status === 200 ? "OK" : "Error",
				json: async () => result.body,
			} as unknown as Response;
		},
	);
	vi.stubGlobal("fetch", mock);
	return { requests, mock };
}

export function ok(body: unknown): MockResult {
	return { status: 200, body };
}

export function fail(status: number, code: string): MockResult {
	return { status, body: { ok: false, error: code } };
}

// 常用路由表：会话、公开/私有 agents、历史、流量、管理后台、登录与退出
// Common route table: session, public/private agents, history, traffic, admin console, login and logout
export function lanxRoutes(options: {
	authenticated?: () => boolean;
	agents?: () => MockResult;
	publicAgents?: () => MockResult;
	publicAgent?: (agentId: string) => MockResult;
	publicHistory?: (agentId: string, params: URLSearchParams) => MockResult;
	publicOnlineHistory?: (
		agentId: string,
		params: URLSearchParams,
	) => MockResult;
	publicTraffic?: (agentId: string, params: URLSearchParams) => MockResult;
	publicServices?: () => MockResult;
	publicServiceSeries?: (agentId: string) => MockResult;
	services?: () => MockResult;
	serviceSeries?: (agentId: string) => MockResult;
	publicConfig?: () => MockResult;
	history?: (agentId: string) => MockResult;
	onlineHistory?: (agentId: string, params: URLSearchParams) => MockResult;
	traffic?: (agentId: string, params: URLSearchParams) => MockResult;
	login?: (
		credentials: { username: string; password: string } | null,
	) => MockResult;
	logout?: () => MockResult;
	adminAgents?: () => MockResult;
	adminCreate?: (request: RecordedRequest) => MockResult;
	adminRotate?: (agentId: string) => MockResult;
	adminDelete?: (agentId: string) => MockResult;
}): FetchHandler {
	return (request) => {
		const [pathname, rawQuery = ""] = request.url.split("?");
		const params = new URLSearchParams(rawQuery);
		const authenticated = options.authenticated?.() ?? true;
		if (pathname === "/api/v1/auth/session") {
			return ok({
				ok: true,
				authenticated,
				expires_in_seconds: authenticated ? 43_200 : null,
			});
		}
		if (pathname === "/api/v1/auth/login") {
			let credentials: { username: string; password: string } | null = null;
			try {
				const parsed = JSON.parse(request.body ?? "null") as {
					username?: unknown;
					password?: unknown;
				} | null;
				if (
					parsed &&
					typeof parsed.username === "string" &&
					typeof parsed.password === "string"
				) {
					credentials = {
						username: parsed.username,
						password: parsed.password,
					};
				}
			} catch {
				credentials = null;
			}
			return (
				options.login?.(credentials) ??
				ok({ ok: true, expires_in_seconds: 43_200 })
			);
		}
		if (pathname === "/api/v1/auth/logout") {
			return options.logout?.() ?? ok({ ok: true });
		}
		if (pathname === "/api/v1/public/config") {
			return options.publicConfig?.() ?? ok(createPublicConfigResponse());
		}
		if (pathname === "/api/v1/public/services") {
			return options.publicServices?.() ?? ok(createPublicServicesResponse());
		}
		if (pathname === "/api/v1/services") {
			if (!authenticated) return fail(401, "unauthorized");
			return (
				options.services?.() ??
				options.publicServices?.() ??
				ok(createPublicServicesResponse())
			);
		}
		if (pathname === "/api/v1/public/agents") {
			if (options.publicAgents) return options.publicAgents();
			return ok(createPublicAgentsResponse([]));
		}
		const publicHistoryMatch =
			/^\/api\/v1\/public\/agents\/([^/]+)\/history$/.exec(pathname);
		if (publicHistoryMatch) {
			const agentId = decodeURIComponent(publicHistoryMatch[1]);
			return options.publicHistory?.(agentId, params) ?? fail(404, "not_found");
		}
		const publicOnlineMatch =
			/^\/api\/v1\/public\/agents\/([^/]+)\/online-history$/.exec(pathname);
		if (publicOnlineMatch) {
			const agentId = decodeURIComponent(publicOnlineMatch[1]);
			return (
				options.publicOnlineHistory?.(agentId, params) ??
				ok(
					createOnlineHistoryResponse(agentId, {
						days: Number(params.get("days") ?? "7"),
					}),
				)
			);
		}
		const publicTrafficMatch =
			/^\/api\/v1\/public\/agents\/([^/]+)\/traffic$/.exec(pathname);
		if (publicTrafficMatch) {
			const agentId = decodeURIComponent(publicTrafficMatch[1]);
			return (
				options.publicTraffic?.(agentId, params) ??
				ok(
					createTrafficResponse(agentId, [], {
						from: params.get("from") ?? "2024-01-01",
						to: params.get("to") ?? "2024-01-30",
					}),
				)
			);
		}
		const publicAgentMatch = /^\/api\/v1\/public\/agents\/([^/]+)$/.exec(
			pathname,
		);
		if (publicAgentMatch) {
			const agentId = decodeURIComponent(publicAgentMatch[1]);
			return options.publicAgent?.(agentId) ?? ok(createPublicAgentDetail());
		}
		const publicServiceSeriesMatch =
			/^\/api\/v1\/public\/agents\/([^/]+)\/service-series$/.exec(pathname);
		if (publicServiceSeriesMatch) {
			const agentId = decodeURIComponent(publicServiceSeriesMatch[1]);
			return (
				options.publicServiceSeries?.(agentId) ??
				ok(createAgentServiceSeries(agentId))
			);
		}
		const isJson =
			request.headers["content-type"]
				?.toLowerCase()
				.startsWith("application/json") ?? false;
		if (pathname === "/api/v1/admin/agents" && request.method === "GET") {
			if (!authenticated) return fail(401, "unauthorized");
			return options.adminAgents?.() ?? ok(createAdminAgentsResponse([]));
		}
		if (pathname === "/api/v1/admin/agents" && request.method === "POST") {
			if (!authenticated) return fail(401, "unauthorized");
			if (!isJson) return fail(400, "bad_request");
			return options.adminCreate?.(request) ?? ok(createAdminCredentials());
		}
		const adminActionMatch =
			/^\/api\/v1\/admin\/agents\/([^/]+)\/(rotate|delete)$/.exec(pathname);
		if (adminActionMatch) {
			if (request.method !== "POST") return fail(405, "method_not_allowed");
			if (!authenticated) return fail(401, "unauthorized");
			if (!isJson) return fail(400, "bad_request");
			const agentId = decodeURIComponent(adminActionMatch[1]);
			if (adminActionMatch[2] === "rotate") {
				return (
					options.adminRotate?.(agentId) ??
					ok(createAdminCredentials({ agent_id: agentId }))
				);
			}
			return options.adminDelete?.(agentId) ?? ok({ ok: true });
		}
		if (pathname === "/api/v1/agents") {
			if (!authenticated) return fail(401, "unauthorized");
			return (
				options.agents?.() ??
				ok({
					ok: true,
					server_time_ms: 1_700_000_001_000,
					offline_after_seconds: 30,
					agents: [],
				})
			);
		}
		const onlineMatch = /^\/api\/v1\/agents\/([^/]+)\/online-history$/.exec(
			pathname,
		);
		if (onlineMatch) {
			if (!authenticated) return fail(401, "unauthorized");
			const agentId = decodeURIComponent(onlineMatch[1]);
			return (
				options.onlineHistory?.(agentId, params) ??
				ok(
					createOnlineHistoryResponse(agentId, {
						days: Number(params.get("days") ?? "7"),
					}),
				)
			);
		}
		const historyMatch = /^\/api\/v1\/agents\/([^/]+)\/history$/.exec(pathname);
		if (historyMatch) {
			if (!authenticated) return fail(401, "unauthorized");
			const agentId = decodeURIComponent(historyMatch[1]);
			return options.history?.(agentId) ?? fail(404, "not_found");
		}
		const trafficMatch = /^\/api\/v1\/agents\/([^/]+)\/traffic$/.exec(pathname);
		if (trafficMatch) {
			if (!authenticated) return fail(401, "unauthorized");
			const agentId = decodeURIComponent(trafficMatch[1]);
			return (
				options.traffic?.(agentId, params) ??
				ok(
					createTrafficResponse(agentId, [], {
						from: params.get("from") ?? "2024-01-01",
						to: params.get("to") ?? "2024-01-30",
					}),
				)
			);
		}
		const serviceSeriesMatch =
			/^\/api\/v1\/agents\/([^/]+)\/service-series$/.exec(pathname);
		if (serviceSeriesMatch) {
			if (!authenticated) return fail(401, "unauthorized");
			const agentId = decodeURIComponent(serviceSeriesMatch[1]);
			return (
				options.serviceSeries?.(agentId) ??
				ok(createAgentServiceSeries(agentId))
			);
		}
		return undefined;
	};
}
