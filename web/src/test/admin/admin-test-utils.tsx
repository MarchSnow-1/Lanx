// 管理后台测试工具：同源 fetch 路由桩、示例数据与挂载 /admin/* 的渲染辅助
// Admin test utilities: same-origin fetch route stub, example fixtures and a render helper mounting /admin/*

import { render } from "@testing-library/react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { afterEach, vi } from "vitest";
import AdminApp from "@/admin/AdminApp";
import type {
	AdminAgent,
	AdminGroup,
	AdminGroupInput,
	AdminProfile,
	AdminProfileUpdate,
	AdminService,
	AdminSettings,
	AgentMetadataInput,
	DdnsProfile,
	DdnsProfileInput,
	ServiceInput,
} from "@/admin/types/admin";
import { DEFAULT_ADMIN_SETTINGS } from "@/admin/types/admin";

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

export type AdminFetchHandler = (
	request: RecordedRequest,
) => MockResult | Promise<MockResult> | undefined;

export function ok(body: unknown): MockResult {
	return { status: 200, body };
}

export function fail(status: number, code: string): MockResult {
	return { status, body: { ok: false, error: code } };
}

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

export function installAdminFetchMock(handler: AdminFetchHandler) {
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
					text: async () => JSON.stringify({ ok: false, error: "not_found" }),
					json: async () => ({ ok: false, error: "not_found" }),
				} as unknown as Response;
			}
			const status = result.status ?? 200;
			const serialized = JSON.stringify(result.body);
			return {
				ok: status >= 200 && status < 300,
				status,
				statusText: status === 200 ? "OK" : "Error",
				text: async () => serialized,
				json: async () => result.body,
			} as unknown as Response;
		},
	);
	vi.stubGlobal("fetch", mock);
	return { requests, mock };
}

export function makeAgent(overrides: Partial<AdminAgent> = {}): AdminAgent {
	return {
		agent_id: "example-agent-01",
		source: "webui",
		online: true,
		last_seen_ms: 1_700_000_000_000,
		hostname: "example-host",
		os: "linux",
		arch: "x86_64",
		agent_version: "0.1.0",
		created_at_ms: 1_699_999_000_000,
		region: "US",
		os_name: "ExampleOS",
		os_version: "1.0",
		cpu_model: "Example CPU",
		public_ip: "192.0.2.10",
		display_name: "Example Server",
		tags: ["example"],
		group_name: "example-group",
		display_index: 0,
		hide_for_guest: false,
		note: "example note",
		public_note: "example public note",
		enable_ddns: false,
		ddns_profiles: [],
		...overrides,
	};
}

export function makeDdnsProfile(
	overrides: Partial<DdnsProfile> = {},
): DdnsProfile {
	return {
		id: "ddns-example-000001",
		ipv4_source: "egress",
		ipv4_interface: "",
		ipv4_match: "",
		ipv6_source: "egress",
		ipv6_interface: "",
		ipv6_match: "",
		notify_success_group_id: "",
		notify_failure_group_id: "",
		name: "Example DDNS",
		provider: "cloudflare",
		enable_ipv4: true,
		enable_ipv6: false,
		max_retries: 3,
		domains: ["home.example.com"],
		access_id: "",
		access_secret: "",
		webhook_url: "",
		webhook_method: 1,
		webhook_request_type: 1,
		webhook_request_body: "",
		webhook_headers: "",
		...overrides,
	};
}

export function makeService(
	overrides: Partial<AdminService> = {},
): AdminService {
	return {
		id: "svc-example-000001",
		name: "Example HTTP Monitor",
		kind: "https",
		target: "https://example.com",
		interval_seconds: 60,
		timeout_ms: 3000,
		enabled: true,
		groups: [],
		agents: [],
		...overrides,
	};
}

export function makeGroup(overrides: Partial<AdminGroup> = {}): AdminGroup {
	const agents = overrides.agents ?? [];
	return {
		name: "example-group",
		agents,
		count: agents.length,
		...overrides,
	};
}

export function makeSettings(
	overrides: Partial<AdminSettings> = {},
): AdminSettings {
	return { ...DEFAULT_ADMIN_SETTINGS, ...overrides };
}

export function parseJsonBody<T>(request: RecordedRequest): T {
	return JSON.parse(request.body ?? "null") as T;
}

export interface AdminRoutesOptions {
	authenticated?: () => boolean;
	agents?: () => AdminAgent[];
	services?: () => AdminService[];
	groups?: () => AdminGroup[];
	profile?: () => AdminProfile;
	settings?: () => AdminSettings;
	onCreateAgent?: (request: RecordedRequest) => MockResult;
	onRotateAgent?: (agentId: string) => MockResult;
	onDeleteAgent?: (agentId: string) => MockResult;
	onUpdateMetadata?: (agentId: string, input: AgentMetadataInput) => MockResult;
	onSaveService?: (input: ServiceInput) => MockResult;
	onDeleteService?: (serviceId: string) => MockResult;
	onInstallAgent?: (agentId: string) => MockResult;
	onSaveGroup?: (input: AdminGroupInput) => MockResult;
	onDeleteGroup?: (name: string) => MockResult;
	onUpdateProfile?: (input: AdminProfileUpdate) => MockResult;
	onSaveSettings?: (settings: AdminSettings) => MockResult;
	ddnsProfiles?: () => DdnsProfile[];
	ddnsProviders?: () => string[];
	onSaveDdnsProfile?: (input: DdnsProfileInput) => MockResult;
	onDeleteDdnsProfiles?: (ids: string[]) => MockResult;
}

export function adminRoutes(
	options: AdminRoutesOptions = {},
): AdminFetchHandler {
	return (request) => {
		const [pathname] = request.url.split("?");
		const authenticated = options.authenticated?.() ?? true;
		if (pathname === "/api/v1/auth/session") {
			return ok({
				ok: true,
				authenticated,
				expires_in_seconds: authenticated ? 43_200 : null,
			});
		}
		if (pathname === "/api/v1/auth/logout") {
			return ok({ ok: true });
		}
		if (pathname.startsWith("/api/v1/admin/") && !authenticated) {
			return fail(401, "unauthorized");
		}
		const metadataMatch = /^\/api\/v1\/admin\/agents\/([^/]+)\/metadata$/.exec(
			pathname,
		);
		if (metadataMatch && request.method === "POST") {
			const agentId = decodeURIComponent(metadataMatch[1]);
			const input = parseJsonBody<AgentMetadataInput>(request);
			return (
				options.onUpdateMetadata?.(agentId, input) ??
				ok({
					ok: true,
					agent_id: agentId,
					metadata: { ...input, updated_ms: 1_700_000_001_000 },
				})
			);
		}
		const agentActionMatch =
			/^\/api\/v1\/admin\/agents\/([^/]+)\/(rotate|delete)$/.exec(pathname);
		if (agentActionMatch && request.method === "POST") {
			const agentId = decodeURIComponent(agentActionMatch[1]);
			if (agentActionMatch[2] === "rotate") {
				return (
					options.onRotateAgent?.(agentId) ??
					ok({
						ok: true,
						agent_id: agentId,
						token: "example-rotated-token-0123456789",
					})
				);
			}
			return options.onDeleteAgent?.(agentId) ?? ok({ ok: true });
		}
		const installMatch = /^\/api\/v1\/admin\/agents\/([^/]+)\/install$/.exec(
			pathname,
		);
		if (installMatch && request.method === "GET") {
			const agentId = decodeURIComponent(installMatch[1]);
			return (
				options.onInstallAgent?.(agentId) ??
				ok({
					ok: true,
					agent_id: agentId,
					token: "example-install-token-0123456789",
				})
			);
		}
		if (pathname === "/api/v1/admin/profile") {
			if (request.method === "GET") {
				return ok({
					ok: true,
					profile: options.profile?.() ?? { username: "example" },
				});
			}
			if (request.method === "POST") {
				const input = parseJsonBody<AdminProfileUpdate>(request);
				return (
					options.onUpdateProfile?.(input) ??
					ok({
						ok: true,
						profile: {
							username:
								input.new_username || options.profile?.().username || "example",
						},
					})
				);
			}
		}
		if (pathname === "/api/v1/admin/groups") {
			if (request.method === "GET") {
				return ok({ ok: true, groups: options.groups?.() ?? [] });
			}
			if (request.method === "POST") {
				const input = parseJsonBody<AdminGroupInput>(request);
				return (
					options.onSaveGroup?.(input) ??
					ok({
						ok: true,
						groups: [
							...(options.groups?.() ?? []).filter(
								(group) => group.name !== input.name,
							),
							{
								name: input.name,
								agents: input.agents,
								count: input.agents.length,
							},
						],
					})
				);
			}
		}
		if (
			pathname === "/api/v1/admin/groups/delete" &&
			request.method === "POST"
		) {
			const input = parseJsonBody<{ name: string }>(request);
			return (
				options.onDeleteGroup?.(input.name) ??
				ok({
					ok: true,
					groups: (options.groups?.() ?? []).filter(
						(group) => group.name !== input.name,
					),
				})
			);
		}
		if (pathname === "/api/v1/admin/agents") {
			if (request.method === "GET") {
				return ok({ ok: true, agents: options.agents?.() ?? [] });
			}
			if (request.method === "POST") {
				return (
					options.onCreateAgent?.(request) ??
					ok({
						ok: true,
						agent_id: "example-agent-created-01",
						token: "example-created-token-0123456789",
					})
				);
			}
		}
		const serviceDeleteMatch =
			/^\/api\/v1\/admin\/services\/([^/]+)\/delete$/.exec(pathname);
		if (serviceDeleteMatch && request.method === "POST") {
			const serviceId = decodeURIComponent(serviceDeleteMatch[1]);
			return (
				options.onDeleteService?.(serviceId) ?? ok({ ok: true, revision: 1 })
			);
		}
		if (pathname === "/api/v1/admin/services") {
			if (request.method === "GET") {
				return ok({
					ok: true,
					revision: 1,
					services: options.services?.() ?? [],
				});
			}
			if (request.method === "POST") {
				const input = parseJsonBody<ServiceInput>(request);
				return (
					options.onSaveService?.(input) ??
					ok({
						ok: true,
						revision: 1,
						service: { ...input, id: input.id ?? "svc-example-new001" },
					})
				);
			}
		}
		if (pathname === "/api/v1/admin/settings") {
			if (request.method === "GET") {
				return ok({
					ok: true,
					settings: options.settings?.() ?? {},
				});
			}
			if (request.method === "POST") {
				const body = parseJsonBody<{ settings: AdminSettings }>(request);
				return (
					options.onSaveSettings?.(body.settings) ??
					ok({ ok: true, settings: body.settings })
				);
			}
		}
		if (pathname === "/api/v1/admin/ddns/providers") {
			if (request.method === "GET") {
				return ok({
					ok: true,
					providers: options.ddnsProviders?.() ?? [
						"webhook",
						"cloudflare",
						"tencentcloud",
						"he",
					],
				});
			}
		}
		if (pathname === "/api/v1/admin/ddns") {
			if (request.method === "GET") {
				return ok({
					ok: true,
					profiles: options.ddnsProfiles?.() ?? [],
				});
			}
			if (request.method === "POST") {
				const input = parseJsonBody<DdnsProfileInput>(request);
				return (
					options.onSaveDdnsProfile?.(input) ??
					ok({
						ok: true,
						profile: {
							...input,
							id: input.id ?? "ddns-example-new001",
							access_secret: "",
							webhook_url: "",
							webhook_request_body: "",
							webhook_headers: "",
						},
					})
				);
			}
		}
		if (
			pathname === "/api/v1/admin/ddns/batch-delete" &&
			request.method === "POST"
		) {
			const input = parseJsonBody<{ ids: string[] }>(request);
			return (
				options.onDeleteDdnsProfiles?.(input.ids) ??
				ok({ ok: true, deleted: input.ids.length })
			);
		}
		return undefined;
	};
}

function LoginProbe() {
	const location = useLocation();
	const next = new URLSearchParams(location.search).get("next") ?? "";
	return <div data-testid="login-probe">{`${location.pathname}|${next}`}</div>;
}

// Radix 模态在 jsdom 中卸载后可能残留滚动锁，测试结束统一清理
// Radix modals can leave a scroll lock in jsdom after unmount; clear it after each test
afterEach(() => {
	document.body.removeAttribute("data-scroll-locked");
	document.body.style.pointerEvents = "";
});

export function renderAdmin(initialPath = "/admin") {
	return render(
		<MemoryRouter initialEntries={[initialPath]}>
			<Routes>
				<Route path="/admin/*" element={<AdminApp />} />
				<Route path="/login" element={<LoginProbe />} />
			</Routes>
		</MemoryRouter>,
	);
}
