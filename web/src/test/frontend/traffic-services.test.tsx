// 覆盖流量面板与服务监控的数据展示及限流回退
//
// Tests covering traffic panel and service monitoring display with rate limit fallbacks

import { fireEvent, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import ServiceMonitoring from "@/components/ServiceMonitoring";
import TrafficPanel, {
	buildFullDayAxis,
	buildTrafficChartData,
} from "@/features/server-detail/TrafficPanel";
import { fail, installFetchMock, lanxRoutes, ok } from "@/test/fetch-mock";
import {
	BASE_TIMESTAMP_MS,
	createPublicService,
	createPublicServicesResponse,
	createTrafficResponse,
} from "@/test/fixtures";
import {
	renderWithQuery,
	translate,
	useRealChineseLocale,
} from "@/test/frontend/test-helpers";

vi.unmock("react-i18next");

// 流量完整日期轴与服务监控测试：缺数据日期补零、天数切换、服务结果与空态
// Traffic full date axis and service monitoring tests: zero-filled missing days, day switching, service results and empty states

describe("流量日期轴", () => {
	it("7 天和 30 天区间都输出完整日期并为零数据补零", () => {
		const seven = buildFullDayAxis("2024-01-01", "2024-01-07");
		expect(seven).toHaveLength(7);
		expect(seven[0]).toBe("2024-01-01");
		expect(seven[6]).toBe("2024-01-07");

		const thirty = buildFullDayAxis("2024-01-01", "2024-01-30");
		expect(thirty).toHaveLength(30);

		const chartData = buildTrafficChartData("2024-01-01", "2024-01-07", [
			{ day: "2024-01-02", rx_bytes: 1024, tx_bytes: 512 },
		]);
		expect(chartData).toHaveLength(7);
		expect(chartData[1]).toEqual({ day: "2024-01-02", rx: 1024, tx: 512 });
		expect(chartData[0]).toEqual({ day: "2024-01-01", rx: 0, tx: 0 });
		expect(chartData[6]).toEqual({ day: "2024-01-07", rx: 0, tx: 0 });
	});
});

describe("流量面板", () => {
	beforeEach(async () => {
		await useRealChineseLocale();
	});

	it("请求 30 天区间并支持切换为 7 天，合计值来自接口", async () => {
		const { requests } = installFetchMock(
			lanxRoutes({
				authenticated: () => false,
				publicTraffic: (agentId, params) =>
					ok(
						createTrafficResponse(
							agentId,
							[
								{
									day: params.get("from") ?? "2024-01-01",
									rx_bytes: 2 * 1024 ** 3,
									tx_bytes: 1024 ** 3,
								},
							],
							{
								from: params.get("from") ?? "2024-01-01",
								to: params.get("to") ?? "2024-01-30",
							},
						),
					),
			}),
		);
		renderWithQuery(<TrafficPanel agentId="example-agent-01" />);

		expect(
			await screen.findByText(translate("lanx.trafficTitle")),
		).toBeInTheDocument();
		await waitFor(() => {
			expect(requests).toHaveLength(1);
		});
		const firstUrl = new URL(requests[0].url, "https://localhost");
		expect(firstUrl.pathname).toBe(
			"/api/v1/public/agents/example-agent-01/traffic",
		);
		const from = Date.parse(`${firstUrl.searchParams.get("from")}T00:00:00Z`);
		const to = Date.parse(`${firstUrl.searchParams.get("to")}T00:00:00Z`);
		expect(Math.round((to - from) / 86_400_000) + 1).toBe(30);
		expect(screen.getAllByText("2.15 GB").length).toBeGreaterThan(0);

		fireEvent.click(
			screen.getByRole("button", { name: translate("lanx.trafficDays7") }),
		);
		await waitFor(() => {
			expect(requests.length).toBeGreaterThanOrEqual(2);
		});
		const secondUrl = new URL(requests[1].url, "https://localhost");
		const from7 = Date.parse(`${secondUrl.searchParams.get("from")}T00:00:00Z`);
		const to7 = Date.parse(`${secondUrl.searchParams.get("to")}T00:00:00Z`);
		expect(Math.round((to7 - from7) / 86_400_000) + 1).toBe(7);
	});

	it("流量接口失败时展示固定错误提示", async () => {
		installFetchMock(
			lanxRoutes({
				authenticated: () => false,
				publicTraffic: () => fail(429, "rate_limited"),
			}),
		);
		renderWithQuery(<TrafficPanel agentId="example-agent-01" />);
		expect(
			await screen.findByText(translate("lanx.trafficError")),
		).toBeInTheDocument();
	});
});

describe("服务监控", () => {
	beforeEach(async () => {
		await useRealChineseLocale();
	});

	it("展示服务名称、目标、延迟、可用率与 30 天格子", async () => {
		installFetchMock(
			lanxRoutes({
				publicServices: () =>
					ok(
						createPublicServicesResponse([
							createPublicService({ uptime_percent_30d: 98.7 }),
							createPublicService({
								id: "example-service-02",
								name: "Example TCP",
								kind: "tcp",
								uptime_percent_30d: 0,
								latest: [
									{
										agent_id: "example-agent-01",
										ok: false,
										latency_ms: null,
										checked_ms: BASE_TIMESTAMP_MS,
									},
								],
							}),
						]),
					),
			}),
		);
		const { container } = renderWithQuery(<ServiceMonitoring />);
		expect(await screen.findByText("Example HTTPS")).toBeInTheDocument();
		expect(screen.getByText("Example TCP")).toBeInTheDocument();
		expect(screen.queryByText(/https:\/\/example\.com/)).toBeNull();
		expect(screen.queryByText(/example\.com:443/)).toBeNull();
		expect(document.body.textContent).toContain("98.7%");
		expect(document.body.textContent).toContain("42ms");
		expect(screen.getAllByText(/30/).length).toBeGreaterThan(0);
		expect(container.querySelectorAll(".h-7.flex-1")).toHaveLength(60);
	});

	it("无服务数据或接口失败时显示空态", async () => {
		installFetchMock(
			lanxRoutes({
				publicServices: () => ok(createPublicServicesResponse([])),
			}),
		);
		const { unmount } = renderWithQuery(<ServiceMonitoring />);
		expect(
			await screen.findByText(translate("serviceTracker.noService")),
		).toBeInTheDocument();
		unmount();

		installFetchMock(
			lanxRoutes({
				publicServices: () => fail(429, "rate_limited"),
			}),
		);
		renderWithQuery(<ServiceMonitoring />);
		expect(
			await screen.findByText(translate("serviceTracker.noService")),
		).toBeInTheDocument();
	});
});
