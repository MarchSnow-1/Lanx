// 校验前台 API 客户端契约、错误映射与公开服务字段过滤
//
// Dashboard API contract tests covering the client, error mapping and public service filtering

import { describe, expect, it } from "vitest";
import { ApiError } from "@/lib/http";
import {
	fetchAgentServiceSeries,
	fetchAgents,
	fetchHistory,
	fetchOnlineHistory,
	fetchPublicAgent,
	fetchPublicAgentServiceSeries,
	fetchPublicAgents,
	fetchPublicConfig,
	fetchPublicHistory,
	fetchPublicOnlineHistory,
	fetchPublicServices,
	fetchPublicTraffic,
	fetchServices,
	fetchTraffic,
	login,
	logout,
} from "@/lib/lanx-api";
import { fail, installFetchMock, lanxRoutes, ok } from "@/test/fetch-mock";
import {
	createAgent,
	createAgentServiceSeries,
	createAgentsResponse,
	createPublicAgentDetail,
	createPublicAgentsResponse,
	createPublicConfigResponse,
	createPublicService,
	createPublicServicesResponse,
	createReport,
} from "@/test/fixtures";

// 前端 API 客户端契约测试：公开数据、元数据字段、在线历史、服务监控与登录请求
// Contract tests for the API client: public data, metadata fields, online history, service monitoring and login requests

describe("Lanx API 契约客户端", () => {
	it("公开 agents 返回元数据且不依赖登录", async () => {
		const publicAgent = createPublicAgentsResponse().agents[0];
		const { requests } = installFetchMock(
			lanxRoutes({
				authenticated: () => false,
				publicAgents: () =>
					ok(
						createPublicAgentsResponse([
							{
								...publicAgent,
								display_name: "Example Edge 01",
								tags: ["edge", "example"],
								group_name: "edge",
								display_index: 5,
							},
						]),
					),
			}),
		);
		const response = await fetchPublicAgents();
		expect(response.agents[0].tags).toEqual(["edge", "example"]);
		expect(response.agents[0].display_name).toBe("Example Edge 01");
		expect(response.agents[0].region).toBe("US");
		expect("first_seen_ms" in (response.agents[0] as object)).toBe(false);
		expect(requests[0].url).toBe("/api/v1/public/agents");
	});

	it("公开与私有 agents 接受 metadata 清空后的 null 字段", async () => {
		const clearedPublic = createPublicAgentsResponse().agents[0];
		installFetchMock(
			lanxRoutes({
				authenticated: () => false,
				publicAgents: () =>
					ok(
						createPublicAgentsResponse([
							{
								...clearedPublic,
								display_name: null,
								tags: null,
								group_name: null,
								region: null,
								os_name: null,
								os_version: null,
								cpu_model: null,
								public_ip: null,
								display_index: null,
							},
						]),
					),
			}),
		);
		const publicResponse = await fetchPublicAgents();
		expect(publicResponse.agents[0].display_name).toBeNull();
		expect(publicResponse.agents[0].tags).toBeNull();
		expect(publicResponse.agents[0].group_name).toBeNull();

		installFetchMock(
			lanxRoutes({
				agents: () =>
					ok(
						createAgentsResponse([
							createAgent({
								display_name: null,
								tags: null,
								group_name: null,
								region: null,
								display_index: null,
								hide_for_guest: null,
							}),
						]),
					),
			}),
		);
		const privateResponse = await fetchAgents();
		expect(privateResponse.agents[0].tags).toBeNull();
		expect(privateResponse.agents[0].group_name).toBeNull();
	});

	it("私有 agents 接受缺省新增字段并校验基础字段", async () => {
		installFetchMock(
			lanxRoutes({
				agents: () => {
					const base = createAgentsResponse();
					const agent = base.agents[0];
					delete agent.tags;
					delete agent.group_name;
					delete agent.display_index;
					return ok({ ...base, agents: [agent] });
				},
			}),
		);
		const response = await fetchAgents();
		expect(response.agents).toHaveLength(1);
		expect(response.agents[0].latest?.metrics.processes).toEqual({
			total: 120,
		});
		expect(response.agents[0]).not.toHaveProperty("first_seen_ms");

		installFetchMock(
			lanxRoutes({
				agents: () =>
					ok({
						ok: true,
						server_time_ms: 1,
						offline_after_seconds: 30,
						agents: [{ agent_id: "example-agent-01" }],
					}),
			}),
		);
		await expect(fetchAgents()).rejects.toMatchObject({
			code: "invalid_response",
		});
	});

	it("公开详情、历史与流量端点路径和参数正确", async () => {
		const { requests } = installFetchMock(
			lanxRoutes({
				authenticated: () => false,
				publicAgent: () => ok(createPublicAgentDetail()),
				publicHistory: (agentId) =>
					ok({
						ok: true,
						agent_id: agentId,
						history: [createReport()],
					}),
				publicOnlineHistory: (agentId, params) =>
					ok({
						ok: true,
						agent_id: agentId,
						days: Number(params.get("days")),
						max_days: 30,
						timezone: "UTC",
						window_start_ms: 1_699_000_000_000,
						window_end_ms: 1_700_000_000_000,
						total_online_ms: 1_000,
						sla_percent: 50,
						currently_online: true,
						periods: [],
						daily: [],
					}),
				publicTraffic: (agentId, params) =>
					ok({
						ok: true,
						agent_id: agentId,
						from: params.get("from") ?? "2024-01-01",
						to: params.get("to") ?? "2024-01-07",
						timezone: "UTC",
						days: [],
						totals: { rx_bytes: 0, tx_bytes: 0 },
					}),
				publicServices: () => ok(createPublicServicesResponse()),
				publicConfig: () =>
					ok(createPublicConfigResponse({ site_title: "Lanx" })),
			}),
		);
		const detail = await fetchPublicAgent("example-agent-01");
		expect(detail.agent.latest.metrics.cpu.usage_percent).toBe(12);
		expect(detail.agent.latest.timestamp_ms).toBe(1_700_000_000_000);

		const history = await fetchPublicHistory("example-agent-01", 30);
		expect(history.history).toHaveLength(1);

		const online = await fetchPublicOnlineHistory("example-agent-01", 7);
		expect(online.days).toBe(7);
		const traffic = await fetchPublicTraffic("example-agent-01", {
			from: "2024-01-01",
			to: "2024-01-07",
		});
		expect(traffic.from).toBe("2024-01-01");
		const services = await fetchPublicServices();
		expect(services.services[0].name).toBe("Example HTTPS");
		expect("target" in services.services[0]).toBe(false);
		const config = await fetchPublicConfig();
		expect(config.config.site_title).toBe("Lanx");

		expect(requests.map((request) => request.url)).toEqual([
			"/api/v1/public/agents/example-agent-01",
			"/api/v1/public/agents/example-agent-01/history?limit=30",
			"/api/v1/public/agents/example-agent-01/online-history?days=7",
			"/api/v1/public/agents/example-agent-01/traffic?from=2024-01-01&to=2024-01-07",
			"/api/v1/public/services",
			"/api/v1/public/config",
		]);
	});

	it("私有历史、在线历史与流量按会话返回并校验响应", async () => {
		const { requests } = installFetchMock(
			lanxRoutes({
				authenticated: () => true,
				history: (agentId) => ok({ ok: true, agent_id: agentId, history: [] }),
				onlineHistory: (agentId) =>
					ok({
						ok: true,
						agent_id: agentId,
						days: 1,
						max_days: 30,
						timezone: "UTC",
						window_start_ms: 0,
						window_end_ms: 86_400_000,
						total_online_ms: 86_400_000,
						sla_percent: 100,
						currently_online: false,
						periods: [],
						daily: [],
					}),
				traffic: (agentId) => ok(createTrafficResponseStub(agentId)),
			}),
		);
		await fetchHistory("example-agent-01", 10);
		await fetchOnlineHistory("example-agent-01", 1);
		await fetchTraffic("example-agent-01", { interface: "example0" });
		expect(requests.map((request) => request.url)).toEqual([
			"/api/v1/agents/example-agent-01/history?limit=10",
			"/api/v1/agents/example-agent-01/online-history?days=1",
			"/api/v1/agents/example-agent-01/traffic?interface=example0",
		]);
	});

	it("服务监控与在线历史响应缺失关键字段时抛出 invalid_response", async () => {
		installFetchMock(
			lanxRoutes({
				publicServices: () =>
					ok({
						...createPublicServicesResponse([
							{
								...createPublicService(),
								latest: [{ agent_id: "example-agent-01" }] as never,
							},
						]),
					}),
			}),
		);
		await expect(fetchPublicServices()).rejects.toBeInstanceOf(ApiError);

		installFetchMock(
			lanxRoutes({
				authenticated: () => false,
				publicOnlineHistory: () =>
					ok({ ok: true, agent_id: "example-agent-01", days: 7 }),
			}),
		);
		await expect(
			fetchPublicOnlineHistory("example-agent-01", 7),
		).rejects.toMatchObject({ code: "invalid_response" });
	});

	it("私有服务列表与服务延迟时序使用对应接口并按契约解析", async () => {
		const { requests } = installFetchMock(
			lanxRoutes({
				authenticated: () => true,
				services: () =>
					ok(
						createPublicServicesResponse([
							createPublicService({
								latest: [
									{
										agent_id: "example-agent-01",
										ok: true,
										latency_ms: 42,
										checked_ms: 1_700_000_000_000,
									},
								],
							}),
						]),
					),
				serviceSeries: (agentId) => ok(createAgentServiceSeries(agentId)),
			}),
		);
		const services = await fetchServices();
		expect(services.services[0].latest[0].agent_id).toBe("example-agent-01");
		const series = await fetchAgentServiceSeries("example-agent-01");
		expect(series.bucket_ms).toBe(60_000);
		expect(series.services[0].points[0].avg_delay).toBe(40);
		expect(requests.map((request) => request.url)).toEqual([
			"/api/v1/services",
			"/api/v1/agents/example-agent-01/service-series",
		]);

		const publicMock = installFetchMock(
			lanxRoutes({
				authenticated: () => false,
				publicServiceSeries: (agentId) => ok(createAgentServiceSeries(agentId)),
			}),
		);
		const publicSeries =
			await fetchPublicAgentServiceSeries("example-agent-01");
		expect(publicSeries.agent_id).toBe("example-agent-01");
		expect(publicMock.requests[0].url).toBe(
			"/api/v1/public/agents/example-agent-01/service-series",
		);
	});

	it("公开服务缺少 target 仍可解析并剔除额外字段", async () => {
		const serviceWithTarget = {
			...createPublicService(),
			target: "https://example.com",
		};
		installFetchMock(
			lanxRoutes({
				publicServices: () =>
					ok(createPublicServicesResponse([serviceWithTarget])),
			}),
		);
		const response = await fetchPublicServices();
		expect(response.services[0].name).toBe("Example HTTPS");
		expect("target" in response.services[0]).toBe(false);
		expect(
			JSON.stringify(response.services).includes("https://example.com"),
		).toBe(false);
	});

	it("429 限流保留状态与代号供界面显示固定回退", async () => {
		installFetchMock(
			lanxRoutes({
				authenticated: () => false,
				publicAgents: () => fail(429, "rate_limited"),
				publicServices: () => fail(429, "rate_limited"),
			}),
		);
		await expect(fetchPublicAgents()).rejects.toMatchObject({
			status: 429,
			code: "rate_limited",
		});
		await expect(fetchPublicServices()).rejects.toMatchObject({
			status: 429,
			code: "rate_limited",
		});
	});

	it("登录以 JSON 发送用户名密码并校验登出 JSON 空对象", async () => {
		const { requests } = installFetchMock(
			lanxRoutes({
				login: (credentials) =>
					credentials &&
					credentials.username === "example" &&
					credentials.password === "example-password"
						? ok({ ok: true, expires_in_seconds: 43_200 })
						: fail(401, "invalid_credentials"),
			}),
		);
		const response = await login("example", "example-password");
		expect(response.expires_in_seconds).toBe(43_200);
		await logout();
		expect(requests[0].method).toBe("POST");
		expect(requests[0].body).toBe(
			JSON.stringify({ username: "example", password: "example-password" }),
		);
		expect(requests[0].headers["content-type"]).toContain("application/json");
		expect(requests[1].url).toBe("/api/v1/auth/logout");
		expect(requests[1].body).toBe("{}");
	});
});

function createTrafficResponseStub(agentId: string) {
	return {
		ok: true as const,
		agent_id: agentId,
		from: "2024-01-01",
		to: "2024-01-07",
		timezone: "UTC",
		days: [],
		totals: { rx_bytes: 0, tx_bytes: 0 },
	};
}
