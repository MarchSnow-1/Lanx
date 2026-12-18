// 前台错误映射与错误态测试，校验汉繁界面不渲染原始英文错误与服务端代号
//
// Dashboard error mapping and error state tests verifying raw English errors and server codes stay out of Chinese UIs

import { QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import { useEffect } from "react";
import { BrowserRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import App from "@/App";
import ServerDetailChartClient from "@/app/(main)/ClientComponents/detail/ServerDetailChartClient";
import ServerDetailClient from "@/app/(main)/ClientComponents/detail/ServerDetailClient";
import ServerGlobal from "@/app/(main)/ClientComponents/main/Global";
import MapTooltip from "@/app/(main)/ClientComponents/main/MapTooltip";
import { ServerDataProvider } from "@/app/context/server-data-context";
import {
	TooltipProvider as MapTooltipProvider,
	useTooltip,
} from "@/app/context/tooltip-context";
import { ThemeProvider } from "@/components/ThemeProvider";
import { TooltipProvider } from "@/components/ui/tooltip";
import i18n from "@/i18n";
import { describeFrontendError } from "@/lib/errors";
import {
	ApiError,
	CLIENT_ERROR_INVALID_RESPONSE,
	CLIENT_ERROR_NETWORK,
} from "@/lib/http";
import { queryClient, resetQueryCache } from "@/lib/queryClient";
import { resetPublicConfigForTests } from "@/lib/runtime-config";
import { fail, installFetchMock, lanxRoutes, ok } from "@/test/fetch-mock";
import { createPublicConfigResponse } from "@/test/fixtures";
import { translate, useRealChineseLocale } from "@/test/frontend/test-helpers";

vi.unmock("react-i18next");

const RAW_ERROR = "raw_server_error_text";
const LOCALES = ["zh-Hans", "zh-Hant"] as const;
type TestLocale = (typeof LOCALES)[number];

async function useLocale(locale: TestLocale): Promise<void> {
	await useRealChineseLocale();
	if (locale !== "zh-Hans") await i18n.changeLanguage(locale);
}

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

function renderWithServerData(node: React.ReactNode) {
	window.history.replaceState({}, "", "/server/example-agent-01");
	return render(
		<BrowserRouter>
			<QueryClientProvider client={queryClient}>
				<ServerDataProvider>{node}</ServerDataProvider>
			</QueryClientProvider>
		</BrowserRouter>,
	);
}

function tooltipData(country: string, countryCode: string) {
	return {
		centroid: [0, 0] as [number, number],
		country,
		countryCode,
		count: 2,
		servers: [],
	};
}

const seedTooltipData = tooltipData("China", "CN");

function TooltipSeeder() {
	const { setTooltipData } = useTooltip();
	useEffect(() => {
		setTooltipData(seedTooltipData);
	}, [setTooltipData]);
	return null;
}

beforeEach(() => {
	resetPublicConfigForTests();
	resetQueryCache();
});

afterEach(() => {
	cleanup();
});

describe.each(LOCALES)("错误态本地化 %s", (locale) => {
	it("错误映射只返回本地化提示，不包含原始英文或服务端代号", async () => {
		await useLocale(locale);
		const cases: Array<[unknown, string]> = [
			[new ApiError(RAW_ERROR, 0, undefined, CLIENT_ERROR_NETWORK), "network"],
			[new ApiError(RAW_ERROR, 429, undefined, "rate_limited"), "rateLimited"],
			[new ApiError(RAW_ERROR, 401, undefined, "unauthorized"), "unauthorized"],
			[new ApiError(RAW_ERROR, 404, undefined, "not_found"), "notFound"],
			[
				new ApiError(RAW_ERROR, 413, undefined, "payload_too_large"),
				"payloadTooLarge",
			],
			[
				new ApiError(RAW_ERROR, 500, undefined, "internal_error"),
				"unavailable",
			],
			[
				new ApiError(RAW_ERROR, 200, undefined, CLIENT_ERROR_INVALID_RESPONSE),
				"invalidResponse",
			],
			[new Error(RAW_ERROR), "generic"],
		];
		for (const [error, key] of cases) {
			const message = describeFrontendError(error, (name) =>
				translate(`errors.${name}`),
			);
			expect(message).toBe(translate(`errors.${key}`));
			expect(message).not.toContain(RAW_ERROR);
			expect(message).not.toMatch(/[A-Za-z]{3,}/);
		}
	});

	it("首页与详情页错误态显示本地化提示且不泄露原始错误", async () => {
		await useLocale(locale);
		installFetchMock(
			lanxRoutes({
				authenticated: () => false,
				publicConfig: () => ok(createPublicConfigResponse()),
				publicAgents: () => fail(429, RAW_ERROR),
			}),
		);
		renderApp("/");
		expect(
			(await screen.findAllByText(translate("errors.rateLimited"))).length,
		).toBeGreaterThan(0);
		expect(document.body.textContent).not.toContain(RAW_ERROR);
		expect(document.body.textContent).not.toContain("Error status");
		expect(document.body.textContent).not.toContain("HTTP 429");
		cleanup();
		resetQueryCache();

		installFetchMock(
			lanxRoutes({
				authenticated: () => false,
				publicConfig: () => ok(createPublicConfigResponse()),
				publicAgents: () => fail(500, RAW_ERROR),
			}),
		);
		renderApp("/server/example-agent-01");
		expect(
			(await screen.findAllByText(translate("errors.unavailable"))).length,
		).toBeGreaterThan(0);
		expect(
			screen.getAllByText(
				translate("ServerDetailClient.detail_fetch_error_message"),
			).length,
		).toBeGreaterThan(0);
		expect(document.body.textContent).not.toContain(RAW_ERROR);
		expect(document.body.textContent).not.toContain("Error status");
	});

	it("详情组件与地图错误分支显示本地化提示", async () => {
		await useLocale(locale);
		const cases: Array<{
			renderNode: () => React.ReactElement;
			messageKey: string;
		}> = [
			{
				renderNode: () => <ServerDetailClient server_id="example-agent-01" />,
				messageKey: "ServerDetailClient.detail_fetch_error_message",
			},
			{
				renderNode: () => (
					<ServerDetailChartClient server_id="example-agent-01" />
				),
				messageKey: "ServerDetailChartClient.chart_fetch_error_message",
			},
			{
				renderNode: () => <ServerGlobal />,
				messageKey: "",
			},
		];
		for (const item of cases) {
			installFetchMock(
				lanxRoutes({
					authenticated: () => false,
					publicAgents: () => fail(500, RAW_ERROR),
				}),
			);
			resetQueryCache();
			const { unmount } = renderWithServerData(item.renderNode());
			expect(
				(await screen.findAllByText(translate("errors.unavailable"))).length,
			).toBeGreaterThan(0);
			if (item.messageKey) {
				expect(
					screen.getByText(translate(item.messageKey)),
				).toBeInTheDocument();
			}
			expect(document.body.textContent).not.toContain(RAW_ERROR);
			unmount();
		}
	});

	it("地图提示直接显示国家名称", async () => {
		await useLocale(locale);
		render(
			<MapTooltipProvider>
				<TooltipSeeder />
				<MapTooltip />
			</MapTooltipProvider>,
		);
		expect(
			await screen.findByText(locale === "zh-Hans" ? "中国大陆" : "中國大陸"),
		).toBeInTheDocument();
	});
});
