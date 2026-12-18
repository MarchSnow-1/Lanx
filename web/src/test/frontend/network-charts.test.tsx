// 网络延迟图表测试：服务器选择、按服务器切换延迟序列与首页服务入口可见性
//
// Network latency chart tests: server selection, per-server latency series switching and homepage service entry visibility

import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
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
	createAgent,
	createAgentServiceSeries,
	createAgentsResponse,
	createPublicAgent,
	createPublicAgentsResponse,
	createPublicService,
	createPublicServicesResponse,
} from "@/test/fixtures";
import { translate, useRealChineseLocale } from "@/test/frontend/test-helpers";

vi.unmock("react-i18next");

const PUBLIC_CONFIG = {
	site_title: "Lanx",
	site_description: "",
	logo_url: "",
	links: [],
	default_locale: "zh-Hans",
	show_flag: true,
	disable_cartoon: false,
	show_tag: false,
	show_tag_count: false,
	show_net_transfer: true,
	force_use_svg_flag: false,
	fixed_top_server_name: false,
	disable_index: false,
	show_ip_info: false,
	show_server_detail_summary: false,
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

describe("网络延迟图表", () => {
	beforeEach(async () => {
		resetPublicConfigForTests();
		resetQueryCache();
		await useRealChineseLocale();
	});

	it("展示服务器选择并按所选服务器切换服务延迟", async () => {
		const first = createPublicAgent({
			agent_id: "example-agent-01",
			hostname: "example-edge-01",
			display_name: "Example Edge 01",
			group_name: "edge",
			tags: [],
		});
		const second = createPublicAgent({
			agent_id: "example-agent-02",
			hostname: "example-edge-02",
			display_name: "Example Edge 02",
			group_name: "edge",
			tags: [],
		});
		installFetchMock(
			lanxRoutes({
				authenticated: () => false,
				publicConfig: () => ok({ ok: true, config: PUBLIC_CONFIG }),
				publicAgents: () => ok(createPublicAgentsResponse([first, second])),
				publicServiceSeries: (agentId) => {
					const latency = agentId === "example-agent-01" ? 42 : 84;
					return ok(
						createAgentServiceSeries(agentId, [
							{
								id: "service-example-01",
								name: "Example HTTPS",
								kind: "https",
								points: [
									{
										created_at: BASE_TIMESTAMP_MS - 120_000,
										avg_delay: latency - 2,
										failure_rate: 0,
									},
									{
										created_at: BASE_TIMESTAMP_MS - 60_000,
										avg_delay: latency,
										failure_rate: 0,
									},
								],
							},
						]),
					);
				},
			}),
		);
		const user = userEvent.setup();
		renderApp("/network");

		expect(
			await screen.findByText(
				translate("AggregatedNetworkCharts.server_selection"),
			),
		).toBeInTheDocument();
		expect(
			screen.getByRole("link", { name: translate("Common.networkCharts") }),
		).toHaveAttribute("href", "/network");
		expect(await screen.findByText("42.00ms")).toBeInTheDocument();

		await user.click(screen.getByRole("radio", { name: "Example Edge 02" }));
		await waitFor(() => {
			expect(screen.getByText("84.00ms")).toBeInTheDocument();
		});
		expect(
			screen.getByText(translate("NetworkChart.peak_cut")),
		).toBeInTheDocument();
	});

	it("登录后读取对游客隐藏服务器的私有服务时序", async () => {
		const hidden = createAgent({
			agent_id: "example-agent-01",
			hostname: "example-edge-01",
			display_name: "Example Edge 01",
			hide_for_guest: true,
		});
		const { requests } = installFetchMock(
			lanxRoutes({
				authenticated: () => true,
				publicConfig: () => ok({ ok: true, config: PUBLIC_CONFIG }),
				agents: () => ok(createAgentsResponse([hidden])),
				publicServiceSeries: () => fail(404, "not_found"),
				serviceSeries: (agentId) =>
					ok(
						createAgentServiceSeries(agentId, [
							{
								id: "service-example-01",
								name: "Example HTTPS",
								kind: "https",
								points: [
									{
										created_at: BASE_TIMESTAMP_MS - 60_000,
										avg_delay: 55,
										failure_rate: 0,
									},
								],
							},
						]),
					),
			}),
		);
		renderApp("/network");

		expect(await screen.findByText("55.00ms")).toBeInTheDocument();
		expect(
			requests.some(
				(request) =>
					request.url === "/api/v1/agents/example-agent-01/service-series",
			),
		).toBe(true);
		expect(
			requests.some((request) =>
				request.url.includes(
					"/api/v1/public/agents/example-agent-01/service-series",
				),
			),
		).toBe(false);
	});

	it("在服务器工具条中显示服务入口并切换服务面板", async () => {
		const first = createPublicAgent({
			agent_id: "example-agent-01",
			hostname: "example-edge-01",
			display_name: "Example Edge 01",
		});
		const service = createPublicService();
		installFetchMock(
			lanxRoutes({
				authenticated: () => false,
				publicConfig: () => ok({ ok: true, config: PUBLIC_CONFIG }),
				publicAgents: () => ok(createPublicAgentsResponse([first])),
				publicServices: () => ok(createPublicServicesResponse([service])),
			}),
		);
		const user = userEvent.setup();
		renderApp("/");

		const serviceButton = await screen.findByRole("button", {
			name: translate("Common.services"),
		});
		expect(screen.queryByText("Example HTTPS")).not.toBeInTheDocument();
		await user.click(serviceButton);
		expect(await screen.findByText("Example HTTPS")).toBeInTheDocument();
		expect(localStorage.getItem("showServices")).toBe("1");
		await user.click(serviceButton);
		await waitFor(() => {
			expect(screen.queryByText("Example HTTPS")).not.toBeInTheDocument();
		});
		expect(localStorage.getItem("showServices")).toBe("0");
	});

	it("没有已配置服务时隐藏服务器工具条中的服务入口", async () => {
		const first = createPublicAgent({
			agent_id: "example-agent-01",
			hostname: "example-edge-01",
			display_name: "Example Edge 01",
		});
		const { requests } = installFetchMock(
			lanxRoutes({
				authenticated: () => false,
				publicConfig: () => ok({ ok: true, config: PUBLIC_CONFIG }),
				publicAgents: () => ok(createPublicAgentsResponse([first])),
				publicServices: () => ok(createPublicServicesResponse([])),
			}),
		);
		renderApp("/");
		expect(
			await screen.findByRole("link", { name: /Example Edge 01/ }),
		).toBeInTheDocument();
		await waitFor(() => {
			expect(
				requests.some((request) => request.url === "/api/v1/public/services"),
			).toBe(true);
		});
		expect(
			screen.queryByRole("button", { name: translate("Common.services") }),
		).not.toBeInTheDocument();
	});
});
