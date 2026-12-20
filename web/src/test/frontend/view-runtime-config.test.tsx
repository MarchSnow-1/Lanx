// 覆盖视图映射、运行时配置与失败回退
//
// Tests covering view mapping, runtime settings and failure fallbacks

import { QueryClientProvider } from "@tanstack/react-query";
import { renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { describe, expect, it } from "vitest";
import { useServerHistory } from "@/app/(main)/ClientComponents/detail/use-server-history";
import getEnv from "@/lib/env-entry";
import {
	getRuntimeConfig,
	loadPublicConfig,
	resetPublicConfigForTests,
	setServerVersion,
	syncCustomAssetsForRoute,
	useRuntimeConfig,
} from "@/lib/runtime-config";
import {
	buildServerApi,
	dashboardServerFromAgent,
	dashboardServerFromPublic,
	dashboardServerFromPublicDetail,
	historyFromReports,
} from "@/lib/server-view";
import { formatBytes, formatNezhaInfo } from "@/lib/utils";
import { fail, installFetchMock, lanxRoutes, ok } from "@/test/fetch-mock";
import { createAgent, createPublicAgent, createReport } from "@/test/fixtures";
import { createTestQueryClient } from "@/test/utils";

// 数据视图映射与运行时配置测试：字段不丢、设置生效、未提供功能的字段不会暴露
// Data view mapping and runtime config tests: fields survive, settings apply, and fields for unsupported features are not exposed

describe("Lanx 视图映射", () => {
	it("私有 agent 快照映射主机、系统、负载、连接与进程", () => {
		const agent = createAgent({
			display_name: "Example Edge 01",
			tags: ["example", "edge"],
			group_name: "edge",
			display_index: 5,
			hide_for_guest: true,
		});
		const view = dashboardServerFromAgent(agent);
		expect(view.id).toBe("example-agent-01");
		expect(view.name).toBe("Example Edge 01");
		expect(view.tags).toEqual(["edge", "example"]);
		expect(view.tag).toBe("edge");
		expect(view.hide_for_guest).toBe(true);
		expect(view.host.Platform).toBe("Example Linux");
		expect(view.host.PlatformVersion).toBe("24.04");
		expect(view.host.CPU).toEqual(["Example CPU 8-Core"]);
		expect(view.host.CountryCode).toBe("US");
		expect(view.status.Load1).toBe(0.12);
		expect(view.status.TcpConnCount).toBe(42);
		expect(view.status.UdpConnCount).toBe(7);
		expect(view.status.ProcessCount).toBe(120);
		expect(view.status.CPU).toBe(12);
		expect(view.status.MemUsed).toBe(4 * 1024 ** 3);
		expect(view.status.DiskUsed).toBe(40 * 1024 ** 3);
		expect(view.online_status).toBe(true);

		const info = formatNezhaInfo(view);
		expect(info.load_1).toBe("0.12");
		expect(info.load_5).toBe("0.45");
		expect(info.mem).toBe(50);
		expect(info.uptime).toBe(86_400);
		expect("gpu_info" in info).toBe(false);
		expect("processes" in info).toBe(false);
	});

	it("公开摘要用扁平字段映射，并在详情中补齐最新上报指标", () => {
		const summary = createPublicAgent({
			display_name: "Example Edge 01",
			tags: ["edge"],
			display_index: 3,
		});
		const view = dashboardServerFromPublic(summary);
		expect(view.name).toBe("Example Edge 01");
		expect(view.host.Platform).toBe("Example Linux");
		expect(view.status.CPU).toBe(12);
		expect(view.status.NetOutTransfer).toBe(1024 ** 3);
		expect(view.status.NetInTransfer).toBe(2 * 1024 ** 3);
		expect(view.status.ProcessCount).toBe(0);

		const report = createReport({
			metrics: {
				cpu: { usage_percent: 33 },
				processes: { total: 132 },
				connections: { tcp: 51, udp: 7 },
			},
		});
		const detail = dashboardServerFromPublicDetail({
			ok: true,
			server_time_ms: 1_700_000_001_000,
			offline_after_seconds: 30,
			agent: {
				...summary,
				latest: {
					timestamp_ms: report.timestamp_ms,
					metrics: report.metrics,
				},
			},
		});
		expect(detail.status.CPU).toBe(33);
		expect(detail.status.ProcessCount).toBe(132);
		expect(detail.status.TcpConnCount).toBe(51);
		expect(detail.status.UdpConnCount).toBe(7);
	});

	it("元数据清空为 null 时回退主机名与空值且不丢字段", () => {
		const cleared = dashboardServerFromAgent(
			createAgent({
				display_name: null,
				tags: null,
				group_name: null,
				region: null,
				os_name: null,
				os_version: null,
				cpu_model: null,
				public_ip: null,
			}),
		);
		expect(cleared.name).toBe("example-edge-01");
		expect(cleared.tags).toEqual([]);
		expect(cleared.tag).toBe("");
		expect(cleared.group_name).toBeNull();
		expect(cleared.host.Platform).toBe("linux");
		expect(cleared.host.PlatformVersion).toBe("");
		expect(cleared.host.CPU).toEqual([]);
		expect(cleared.host.CountryCode).toBe("");
		expect(cleared.public_ip).toBeNull();

		const publicCleared = dashboardServerFromPublic(
			createPublicAgent({
				display_name: null,
				tags: null,
				group_name: null,
				region: null,
				public_ip: null,
			}),
		);
		expect(publicCleared.name).toBe("example-edge-01");
		expect(publicCleared.tags).toEqual([]);
		expect(publicCleared.host.CountryCode).toBe("");
	});

	it("聚合在线主机数量与带宽并生成历史快照", () => {
		const online = dashboardServerFromAgent(createAgent());
		const offline = dashboardServerFromAgent(
			createAgent({
				agent_id: "example-agent-02",
				hostname: "example-edge-02",
				online: false,
				latest: null,
			}),
		);
		const data = buildServerApi([online, offline]);
		expect(data.live_servers).toBe(1);
		expect(data.offline_servers).toBe(1);
		expect(data.total_out_bandwidth).toBe(online.status.NetOutTransfer);
		expect(data.total_in_bandwidth).toBe(online.status.NetInTransfer);
		expect(data.total_out_speed).toBe(online.status.NetOutSpeed);
		expect(data.total_in_speed).toBe(online.status.NetInSpeed);

		const newer = createReport({
			timestamp_ms: 1_700_000_005_000,
			metrics: { cpu: { usage_percent: 20 } },
		});
		const older = createReport({
			timestamp_ms: 1_700_000_000_000,
			metrics: { cpu: { usage_percent: 10 } },
		});
		const history = historyFromReports(online, [newer, older]);
		expect(history.map((item) => item.timestamp)).toEqual([
			1_700_000_005_000, 1_700_000_000_000,
		]);
		expect(history[0].data.result[0].status.CPU).toBe(20);
		expect(history[1].data.result[0].status.CPU).toBe(10);
	});

	it("格式化工具保持字节与无数据负载的边界", () => {
		expect(formatBytes(0)).toBe("0 Bytes");
		expect(formatBytes(1024)).toBe("1.02 KB");
		const view = dashboardServerFromAgent(
			createAgent({
				latest: createReport({ metrics: { load: null } }),
			}),
		);
		const info = formatNezhaInfo(view);
		expect(info.load_1).toBeNull();
		expect(info.load_5).toBeNull();
		expect(info.load_15).toBeNull();
	});
});

describe("运行时配置与环境映射", () => {
	it("从公开配置合并站点设置并把开关映射为兼容环境变量", async () => {
		resetPublicConfigForTests();
		installFetchMock(
			lanxRoutes({
				publicConfig: () =>
					ok({
						ok: true,
						config: {
							site_title: "Example Dashboard",
							site_description: "Example description",
							logo_url: "https://example.com/logo.png",
							links: [{ name: "Docs", url: "https://example.com/docs" }],
							default_locale: "en-US",
							show_flag: true,
							disable_cartoon: true,
							show_tag: true,
							show_tag_count: true,
							show_net_transfer: true,
							force_use_svg_flag: true,
							fixed_top_server_name: true,
							disable_index: true,
							show_ip_info: true,
							show_server_detail_summary: true,
							server_version: "1.2.3",
							fetch_interval_ms: 8000,
							font_family: "Example Sans",
							theme_color: "#ff0000",
						},
					}),
			}),
		);
		const config = await loadPublicConfig();
		expect(config.site_title).toBe("Example Dashboard");
		expect(config.links).toEqual([
			{ name: "Docs", url: "https://example.com/docs" },
		]);
		expect(config.default_locale).toBe("en-US");
		expect(config.server_version).toBe("1.2.3");
		expect(getRuntimeConfig().fetch_interval_ms).toBe(8000);
		expect(document.title).toBe("Example Dashboard");
		expect(getEnv("NEXT_PUBLIC_ShowFlag")).toBe("true");
		expect(getEnv("NEXT_PUBLIC_ShowTag")).toBe("true");
		expect(getEnv("NEXT_PUBLIC_ShowTagCount")).toBe("true");
		expect(getEnv("NEXT_PUBLIC_ShowNetTransfer")).toBe("true");
		expect(getEnv("NEXT_PUBLIC_ForceUseSvgFlag")).toBe("true");
		expect(getEnv("NEXT_PUBLIC_FixedTopServerName")).toBe("true");
		expect(getEnv("NEXT_PUBLIC_DisableCartoon")).toBe("true");
		expect(getEnv("NEXT_PUBLIC_ShowIpInfo")).toBe("true");
		expect(getEnv("NEXT_PUBLIC_ShowServerDetailSummary")).toBe("true");
		expect(getEnv("NEXT_PUBLIC_NezhaFetchInterval")).toBe("8000");
		expect(getEnv("NEXT_PUBLIC_CustomTitle")).toBe("Example Dashboard");
		expect(getEnv("NEXT_PUBLIC_CustomDescription")).toBe("Example description");
		expect(getEnv("NEXT_PUBLIC_CustomLogo")).toBe(
			"https://example.com/logo.png",
		);
		expect(getEnv("NEXT_PUBLIC_Links")).toBe(
			JSON.stringify([{ name: "Docs", url: "https://example.com/docs" }]),
		);
		expect(getEnv("NEXT_PUBLIC_Komari")).toBe("false");
		expect(
			document.querySelector('meta[name="robots"]')?.getAttribute("content"),
		).toBe("noindex, nofollow");
		expect(document.documentElement.style.getPropertyValue("--font-sans")).toBe(
			"Example Sans",
		);
		expect(document.body.style.fontFamily).toContain("Example Sans");
		expect(document.documentElement.style.getPropertyValue("--primary")).toBe(
			"0.0 100.0% 50.0%",
		);

		const { result } = renderHook(() => useRuntimeConfig());
		expect(result.current.show_flag).toBe(true);
	});

	it("忽略越界间隔与非法值并在无设置时回退默认值", async () => {
		resetPublicConfigForTests();
		installFetchMock(
			lanxRoutes({
				publicConfig: () =>
					ok({
						ok: true,
						config: {
							show_tag: "yes",
							fetch_interval_ms: 500,
							theme_color: "not-a-color",
							links: "not-json",
						},
					}),
			}),
		);
		const config = await loadPublicConfig();
		expect(config.show_tag).toBe(false);
		expect(config.fetch_interval_ms).toBe(5000);
		expect(config.theme_color).toBe("");
		expect(config.server_version).toBe("");
		expect(config.links).toEqual([]);
		expect(getEnv("NEXT_PUBLIC_ShowTag")).toBe("false");
		expect(getEnv("NEXT_PUBLIC_Unknown")).toBeUndefined();
		expect(document.querySelector('meta[name="robots"]')).toBeNull();
	});

	it("公开配置请求失败时静默保留默认值", async () => {
		resetPublicConfigForTests();
		installFetchMock(() => ({ status: 500, body: { ok: false } }));
		const config = await loadPublicConfig();
		expect(config.site_title).toBe("");
		expect(config.fetch_interval_ms).toBe(5000);
		resetPublicConfigForTests();
	});

	it("会话下发的版本号写入运行时配置并在不下发时清空", () => {
		resetPublicConfigForTests();
		setServerVersion("1.2.3");
		expect(getRuntimeConfig().server_version).toBe("1.2.3");
		setServerVersion(undefined);
		expect(getRuntimeConfig().server_version).toBe("");
	});

	it("路由进入 /admin 时移除自定义 CSS 与 HTML，返回前台时恢复", async () => {
		resetPublicConfigForTests();
		installFetchMock(
			lanxRoutes({
				publicConfig: () =>
					ok({
						ok: true,
						config: {
							custom_css: ".example-glass { opacity: 0.8; }",
							custom_html: '<div class="example-footer">Example</div>',
						},
					}),
			}),
		);
		await loadPublicConfig();
		syncCustomAssetsForRoute("/");
		expect(
			document.querySelector('style[data-injected="custom-css"]')?.textContent,
		).toContain(".example-glass");
		expect(
			document.querySelector('div[data-injected="custom-html"]')?.textContent,
		).toBe("Example");

		syncCustomAssetsForRoute("/admin/frontend");
		expect(
			document.querySelector('style[data-injected="custom-css"]'),
		).toBeNull();
		expect(
			document.querySelector('div[data-injected="custom-html"]'),
		).toBeNull();

		syncCustomAssetsForRoute("/");
		expect(
			document.querySelector('style[data-injected="custom-css"]'),
		).not.toBeNull();
		expect(
			document.querySelector('div[data-injected="custom-html"]'),
		).not.toBeNull();
		resetPublicConfigForTests();
	});

	it("历史请求返回 413 时图表历史回退为空且不抛出", async () => {
		installFetchMock(
			lanxRoutes({
				authenticated: () => false,
				publicHistory: () => fail(413, "payload_too_large"),
			}),
		);
		const queryClient = createTestQueryClient();
		const base = dashboardServerFromPublic(createPublicAgent());
		const wrapper = ({ children }: { children: ReactNode }) => (
			<QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
		);
		const { result } = renderHook(
			() => useServerHistory("example-agent-01", base),
			{ wrapper },
		);
		await waitFor(() => {
			expect(
				queryClient.getQueryState(["server-history", "example-agent-01", false])
					?.status,
			).toBe("error");
		});
		expect(result.current).toEqual([]);
	});
});
