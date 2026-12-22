// 覆盖在线历史组件、时间范围切换与无数据回退
//
// Tests covering the online history component, range switches and empty fallbacks

import { fireEvent, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import ServerDetailOnlineHistory from "@/components/ServerDetailOnlineHistory";
import { setAuthStatus } from "@/lib/auth";
import { resetPublicConfigForTests } from "@/lib/runtime-config";
import { fail, installFetchMock, lanxRoutes, ok } from "@/test/fetch-mock";
import {
	BASE_TIMESTAMP_MS,
	createOnlineHistoryResponse,
} from "@/test/fixtures";
import {
	renderWithQuery,
	translate,
	useRealChineseLocale,
} from "@/test/frontend/test-helpers";

vi.unmock("react-i18next");

// 在线历史界面测试：区间 SLA、在线/离线时段、每日时长、天数切换与错误态
// Online history UI tests: interval SLA, online/offline periods, daily durations, day switching and error states

describe("在线历史面板", () => {
	beforeEach(async () => {
		await useRealChineseLocale();
		setAuthStatus("anonymous");
		resetPublicConfigForTests({ show_online_periods: false });
	});

	it("默认隐藏详细时间段，展示 SLA 与每日时长并请求所选天数", async () => {
		const windowStart = BASE_TIMESTAMP_MS - 7 * 86_400_000;
		const customHistory = createOnlineHistoryResponse("example-agent-01", {
			window_start_ms: windowStart,
			window_end_ms: BASE_TIMESTAMP_MS,
			total_online_ms: 5 * 86_400_000,
			sla_percent: 63.2,
			periods: [
				{
					start_ms: windowStart,
					end_ms: windowStart + 3_600_000,
					ongoing: false,
				},
				{
					start_ms: windowStart + 7_200_000,
					end_ms: BASE_TIMESTAMP_MS,
					ongoing: true,
				},
			],
			daily: [
				{ day: "2023-11-08", online_ms: 43_200_000 },
				{ day: "2023-11-14", online_ms: 21_600_000 },
			],
		});
		const { requests } = installFetchMock(
			lanxRoutes({
				authenticated: () => false,
				publicOnlineHistory: (agentId, params) =>
					ok(
						createOnlineHistoryResponse(agentId, {
							...customHistory,
							days: Number(params.get("days") ?? "7"),
							sla_percent:
								params.get("days") === "30" ? 42.5 : customHistory.sla_percent,
						}),
					),
			}),
		);

		renderWithQuery(<ServerDetailOnlineHistory agent_id="example-agent-01" />);

		expect(await screen.findByText("63.2%")).toBeInTheDocument();
		expect(screen.getByText("SLA")).toBeInTheDocument();
		expect(
			screen.getAllByText(translate("serverOnlineHistory.dailyOnline")).length,
		).toBeGreaterThan(0);
		expect(
			screen.queryByText(translate("serverOnlineHistory.offlinePeriods")),
		).toBeNull();
		expect(
			screen.queryByText(translate("serverOnlineHistory.periods")),
		).toBeNull();
		expect(screen.getByText("2023-11-08")).toBeInTheDocument();
		expect(screen.getByText("2023-11-10")).toBeInTheDocument();
		expect(screen.getByText("2023-11-14")).toBeInTheDocument();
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
		expect(
			requests.some((request) =>
				request.url.includes(
					"/api/v1/public/agents/example-agent-01/online-history?days=30",
				),
			),
		).toBe(true);
	});

	it("登录后仅在显式开启时展示详细在线与离线时间段，并按秒显示短时长", async () => {
		setAuthStatus("authenticated");
		resetPublicConfigForTests({ show_online_periods: true });
		const windowStart = BASE_TIMESTAMP_MS - 7 * 86_400_000;
		const observedStart = BASE_TIMESTAMP_MS - 3_600_000;
		installFetchMock(
			lanxRoutes({
				authenticated: () => true,
				onlineHistory: () =>
					ok(
						createOnlineHistoryResponse("example-agent-01", {
							window_start_ms: windowStart,
							window_end_ms: BASE_TIMESTAMP_MS,
							observed_start_ms: observedStart,
							total_online_ms: 3_565_000,
							total_offline_ms: 35_000,
							sla_percent: 99.0,
							periods_visible: true,
							periods: [
								{
									start_ms: observedStart,
									end_ms: observedStart + 1_000_000,
									ongoing: false,
								},
								{
									start_ms: observedStart + 1_035_000,
									end_ms: BASE_TIMESTAMP_MS,
									ongoing: true,
								},
							],
							daily: [{ day: "2023-11-14", online_ms: 3_565_000 }],
						}),
					),
			}),
		);
		renderWithQuery(<ServerDetailOnlineHistory agent_id="example-agent-01" />);
		expect(await screen.findByText("99.0%")).toBeInTheDocument();
		expect(screen.getAllByText("35s").length).toBeGreaterThan(0);
		expect(
			screen.getAllByText(translate("serverOnlineHistory.notYetRecorded"))
				.length,
		).toBeGreaterThan(0);
		expect(
			screen.getAllByText(new RegExp(translate("serverOnlineHistory.ongoing")))
				.length,
		).toBeGreaterThan(0);
		expect(
			screen.getByText(translate("serverOnlineHistory.offlinePeriods")),
		).toBeInTheDocument();
	});

	it("无上报数据时 SLA 显示占位符而不显示 0%", async () => {
		installFetchMock(
			lanxRoutes({
				authenticated: () => false,
				publicOnlineHistory: () =>
					ok(
						createOnlineHistoryResponse("example-agent-01", {
							observed_start_ms: null,
							total_online_ms: 0,
							total_offline_ms: 0,
							sla_percent: null,
							currently_online: false,
							periods_visible: false,
							periods: [],
							daily: [],
						}),
					),
			}),
		);
		renderWithQuery(<ServerDetailOnlineHistory agent_id="example-agent-01" />);
		expect(await screen.findByText("—")).toBeInTheDocument();
		expect(screen.queryByText("0.0%")).toBeNull();
	});

	it("私有会话下改走私有在线历史端点", async () => {
		setAuthStatus("authenticated");
		const { requests } = installFetchMock(
			lanxRoutes({
				authenticated: () => true,
				onlineHistory: () => ok(createOnlineHistoryResponse()),
			}),
		);
		renderWithQuery(<ServerDetailOnlineHistory agent_id="example-agent-01" />);
		expect(await screen.findByText("100.0%")).toBeInTheDocument();
		expect(
			requests.some((request) =>
				request.url.includes(
					"/api/v1/agents/example-agent-01/online-history?days=7",
				),
			),
		).toBe(true);
		expect(
			requests.some((request) => request.url.startsWith("/api/v1/public/")),
		).toBe(false);
	});

	it("请求失败时展示无数据提示", async () => {
		installFetchMock(
			lanxRoutes({
				authenticated: () => false,
				publicOnlineHistory: () => fail(429, "rate_limited"),
			}),
		);
		renderWithQuery(<ServerDetailOnlineHistory agent_id="example-agent-01" />);
		await waitFor(() => {
			expect(
				screen.getByText(translate("serverOnlineHistory.noData")),
			).toBeInTheDocument();
		});
	});

	it("展示服务端停机无数据时段且不计入离线时长", async () => {
		setAuthStatus("authenticated");
		resetPublicConfigForTests({ show_online_periods: true });
		const start = Date.parse("2026-04-01T00:00:00.000Z");
		installFetchMock(
			lanxRoutes({
				authenticated: () => true,
				onlineHistory: () =>
					ok(
						createOnlineHistoryResponse("example-agent-01", {
							window_start_ms: start,
							window_end_ms: start + 3_600_000,
							observed_start_ms: start,
							total_online_ms: 3_000_000,
							total_offline_ms: 0,
							total_no_data_ms: 600_000,
							sla_percent: 100,
							currently_online: true,
							periods_visible: true,
							periods: [
								{
									start_ms: start,
									end_ms: start + 1_200_000,
									ongoing: false,
								},
								{
									start_ms: start + 1_800_000,
									end_ms: start + 3_600_000,
									ongoing: true,
								},
							],
							no_data_periods: [
								{
									start_ms: start + 1_200_000,
									end_ms: start + 1_800_000,
									ongoing: false,
								},
							],
							daily: [],
						}),
					),
			}),
		);
		renderWithQuery(<ServerDetailOnlineHistory agent_id="example-agent-01" />);
		expect(await screen.findByText("100.0%")).toBeInTheDocument();
		expect(
			screen.getByText(translate("serverOnlineHistory.noDataPeriods")),
		).toBeInTheDocument();
		expect(screen.getByText(/无数据 10m|No data 10m/)).toBeInTheDocument();
	});
});
