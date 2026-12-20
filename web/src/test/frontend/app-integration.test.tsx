// 覆盖公开页面、登录守卫、运行时配置与限流回退的集成测试
//
// Integration tests covering public pages, login guard, runtime settings and rate limit fallbacks

import { QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import App from "@/App";
import { ThemeProvider } from "@/components/ThemeProvider";
import { TooltipProvider } from "@/components/ui/tooltip";
import { queryClient, resetQueryCache } from "@/lib/queryClient";
import { resetPublicConfigForTests } from "@/lib/runtime-config";
import { fail, installFetchMock, lanxRoutes, ok } from "@/test/fetch-mock";
import {
	BASE_TIMESTAMP_MS,
	createAgentReportSeries,
	createOnlineHistoryResponse,
	createPublicAgent,
	createPublicAgentDetail,
	createPublicAgentsResponse,
	createPublicService,
	createPublicServicesResponse,
	createReport,
	createTrafficResponse,
} from "@/test/fixtures";
import { translate, useRealChineseLocale } from "@/test/frontend/test-helpers";

vi.unmock("react-i18next");

// 前台公开访问集成测试：首页概览与卡片、页头页脚、详情三标签及公开接口数据
// Public dashboard integration test: home overview and cards, header/footer, three detail tabs and public API data

const PUBLIC_CONFIG = {
	site_title: "Lanx",
	site_description: "",
	logo_url: "",
	links: [{ name: "Docs", url: "https://example.com/docs" }],
	default_locale: "zh-Hans",
	show_flag: true,
	disable_cartoon: false,
	show_tag: true,
	show_tag_count: true,
	show_net_transfer: true,
	force_use_svg_flag: false,
	fixed_top_server_name: false,
	disable_index: false,
	show_ip_info: true,
	show_server_detail_summary: true,
	fetch_interval_ms: 60_000,
	font_family: "",
	theme_color: "",
};

function renderApp(route: string) {
	window.history.replaceState({}, "", route);
	return render(
		<ThemeProvider storageKey="vite-ui-theme">
			<QueryClientProvider client={queryClient}>
				<TooltipProvider>
					<App />
				</TooltipProvider>
			</QueryClientProvider>
		</ThemeProvider>,
	);
}

describe("前台公开访问", () => {
	beforeEach(async () => {
		resetPublicConfigForTests();
		resetQueryCache();
		await useRealChineseLocale();
	});

	it("匿名首页与详情页使用公开接口并展示布局与指标", async () => {
		const summary = createPublicAgent({
			display_name: "Example Edge 01",
			tags: ["example", "edge"],
			group_name: "edge",
			display_index: 5,
			public_note: "Example public note",
		});
		const offlineSummary = createPublicAgent({
			agent_id: "example-agent-02",
			hostname: "example-edge-02",
			display_name: "Example Edge 02",
			online: false,
			region: "SG",
			tags: ["edge"],
			group_name: "edge",
			display_index: 3,
			last_seen_ms: BASE_TIMESTAMP_MS - 2_400_000,
		});
		const report = createReport({
			timestamp_ms: BASE_TIMESTAMP_MS,
			metrics: {
				cpu: { usage_percent: 36 },
				processes: { total: 132 },
				connections: { tcp: 51, udp: 7 },
			},
		});
		const history = createAgentReportSeries("example-agent-01", 8).reverse();
		const onlineHistory = createOnlineHistoryResponse("example-agent-01", {
			window_start_ms: BASE_TIMESTAMP_MS - 7 * 86_400_000,
			window_end_ms: BASE_TIMESTAMP_MS,
			total_online_ms: 5 * 86_400_000,
			sla_percent: 63.2,
			periods: [
				{
					start_ms: BASE_TIMESTAMP_MS - 7 * 86_400_000,
					end_ms: BASE_TIMESTAMP_MS - 2 * 86_400_000,
					ongoing: false,
				},
				{
					start_ms: BASE_TIMESTAMP_MS - 86_400_000,
					end_ms: BASE_TIMESTAMP_MS,
					ongoing: true,
				},
			],
			daily: [{ day: "2023-11-13", online_ms: 43_200_000 }],
		});

		const { requests } = installFetchMock(
			lanxRoutes({
				authenticated: () => false,
				publicConfig: () => ok({ ok: true, config: PUBLIC_CONFIG }),
				publicAgents: () =>
					ok(createPublicAgentsResponse([summary, offlineSummary])),
				publicAgent: () => ok(createPublicAgentDetail(summary, report)),
				publicHistory: (agentId) =>
					ok({ ok: true, agent_id: agentId, history }),
				publicOnlineHistory: (agentId, params) =>
					ok({
						...onlineHistory,
						agent_id: agentId,
						days: Number(params.get("days") ?? "7"),
						sla_percent:
							params.get("days") === "30" ? 42.5 : onlineHistory.sla_percent,
					}),
				publicTraffic: (agentId, params) =>
					ok(
						createTrafficResponse(
							agentId,
							[
								{
									day: params.get("from") ?? "2023-11-14",
									rx_bytes: 2 * 1024 ** 3,
									tx_bytes: 1024 ** 3,
								},
							],
							{
								from: params.get("from") ?? "2023-11-08",
								to: params.get("to") ?? "2023-11-14",
							},
						),
					),
				publicServices: () =>
					ok(
						createPublicServicesResponse([
							createPublicService(),
							createPublicService({
								id: "example-service-02",
								name: "Example TCP",
								kind: "tcp",
								uptime_percent_30d: 0,
							}),
						]),
					),
			}),
		);
		const user = userEvent.setup();
		renderApp("/");

		const cardLink = await screen.findByRole("link", {
			name: /Example Edge 01/,
		});
		expect(screen.getByText("概览")).toBeInTheDocument();
		expect(screen.getByText("当前时间")).toBeInTheDocument();
		expect(screen.queryByText(/Host\s+monitoring/i)).toBeNull();
		expect((await screen.findAllByText("Docs")).length).toBeGreaterThan(0);
		expect(document.querySelector('img[alt="site-logo"]')).toBeNull();
		expect(screen.getByText("Lanx -")).toBeInTheDocument();
		expect(screen.queryByText(/Lanx v\d+\.\d+\.\d+/)).toBeNull();
		expect(screen.getByRole("link", { name: "GitHub" })).toHaveAttribute(
			"href",
			"https://github.com/MarchSnow-1/Lanx",
		);
		expect(screen.getByText("Ctrl K")).toBeInTheDocument();
		expect(document.body.textContent).not.toContain(
			["Hamster", "1963"].join(""),
		);
		expect(document.body.textContent).not.toMatch(/Host\s+monitoring/i);

		const links = Array.from(
			document.querySelectorAll<HTMLAnchorElement>('a[href^="/server/"]'),
		);
		expect(links.map((link) => link.getAttribute("href"))).toEqual([
			"/server/example-agent-01",
			"/server/example-agent-02",
		]);
		expect(screen.getAllByText("edge").length).toBeGreaterThan(0);

		await user.click(cardLink);
		expect(
			await screen.findByText(/Example Linux - 24\.04/),
		).toBeInTheDocument();
		expect(window.location.pathname).toBe("/server/example-agent-01");
		expect(
			screen.getAllByText("United States of America").length,
		).toBeGreaterThan(0);
		expect(screen.getByText("Example CPU 8-Core")).toBeInTheDocument();
		expect(await screen.findByText("Example public note")).toBeInTheDocument();
		expect(
			screen.getByText(translate("ServerDetailClient.Note")),
		).toBeInTheDocument();
		expect(
			screen.queryByText(translate("ServerDetailClient.PrivateNote")),
		).toBeNull();
		expect(document.body.textContent).toMatch(
			/0\.12\s*\/\s*0\.45\s*\/\s*0\.78/,
		);
		expect(screen.queryByText(/First\s+seen/i)).toBeNull();
		expect(screen.queryByText(/G\s*P\s*U/)).toBeNull();
		expect(document.body.textContent).not.toMatch(
			new RegExp(["first", "seen"].join("[_ ]")),
		);
		expect(
			requests.some(
				(request) => request.url === "/api/v1/public/agents/example-agent-01",
			),
		).toBe(true);
		expect((await screen.findAllByText("132")).length).toBeGreaterThan(0);
		expect(screen.getAllByText("51").length).toBeGreaterThan(0);
		expect(screen.getAllByText("7").length).toBeGreaterThan(0);
		expect(await screen.findByText("36%")).toBeInTheDocument();

		const tabNav = screen.getByRole("navigation");
		expect(
			within(tabNav).getByText(translate("TabSwitch.Detail")),
		).toBeInTheDocument();

		await user.click(within(tabNav).getByText(translate("TabSwitch.Online")));
		expect(await screen.findByText("63.2%")).toBeInTheDocument();
		expect(
			screen.getAllByText(translate("serverOnlineHistory.dailyOnline")).length,
		).toBeGreaterThan(0);
		expect(
			screen.queryByText(translate("serverOnlineHistory.offlinePeriods")),
		).toBeNull();
		expect(
			requests.some((request) =>
				request.url.includes(
					"/api/v1/public/agents/example-agent-01/online-history?days=7",
				),
			),
		).toBe(true);
		fireEvent.click(
			screen.getByRole("button", {
				name: translate("serverOnlineHistory.days30"),
			}),
		);
		expect(await screen.findByText("42.5%")).toBeInTheDocument();

		await user.click(within(tabNav).getByText(translate("TabSwitch.Services")));
		expect(await screen.findByText("Example HTTPS")).toBeInTheDocument();
		expect(screen.getByText("Example TCP")).toBeInTheDocument();
		expect(
			screen.getByText(translate("IPInfo.unavailable")),
		).toBeInTheDocument();
		expect(
			requests.some((request) => request.url === "/api/v1/public/services"),
		).toBe(true);

		await user.click(within(tabNav).getByText(translate("TabSwitch.Detail")));
		expect(
			await screen.findByText(translate("lanx.trafficTitle")),
		).toBeInTheDocument();
		expect(
			requests.some((request) =>
				request.url.includes("/api/v1/public/agents/example-agent-01/traffic?"),
			),
		).toBe(true);
		expect(
			requests.filter((request) => request.url.startsWith("/api/v1/agents")),
		).toHaveLength(0);
	});

	it("访客未保存语言时采用公开配置中的默认语言", async () => {
		installFetchMock(
			lanxRoutes({
				authenticated: () => false,
				publicConfig: () =>
					ok({
						ok: true,
						config: { ...PUBLIC_CONFIG, default_locale: "en-US" },
					}),
			}),
		);
		renderApp("/");
		expect(await screen.findByText("Overview")).toBeInTheDocument();
		expect(screen.queryByText("Simple and beautiful dashboard")).toBeNull();
		expect(screen.getByText("Lanx -")).toBeInTheDocument();
		expect(screen.queryByText(/Lanx v\d+\.\d+\.\d+/)).toBeNull();
		expect(localStorage.getItem("language")).toBeNull();
	});

	it("公开 agents 返回 429 时限流提示固定展示且页面不崩溃", async () => {
		installFetchMock(
			lanxRoutes({
				authenticated: () => false,
				publicConfig: () => ok({ ok: true, config: PUBLIC_CONFIG }),
				publicAgents: () => fail(429, "rate_limited"),
			}),
		);
		renderApp("/");
		expect(
			(await screen.findAllByText(translate("ServerListClient.error_message")))
				.length,
		).toBeGreaterThan(0);
		expect(screen.getByText("概览")).toBeInTheDocument();
		expect(screen.getByText("Lanx -")).toBeInTheDocument();
		expect(screen.queryByText(/Lanx v\d+\.\d+\.\d+/)).toBeNull();
		expect(window.location.pathname).toBe("/");
		expect(screen.queryByText(translate("lanx.login.title"))).toBeNull();
	});
});
