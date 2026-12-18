// 前台地区名称与地图提示测试，覆盖三语标签、回退和详情地区卡
//
// Dashboard region label and map tooltip tests covering three locales, fallbacks and the detail region card

import { QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useEffect } from "react";
import { BrowserRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import ServerDetailClient from "@/app/(main)/ClientComponents/detail/ServerDetailClient";
import { InteractiveMap } from "@/app/(main)/ClientComponents/main/InteractiveMap";
import MapTooltip from "@/app/(main)/ClientComponents/main/MapTooltip";
import { ServerDataProvider } from "@/app/context/server-data-context";
import {
	TooltipProvider as MapTooltipProvider,
	type TooltipData,
	useTooltip,
} from "@/app/context/tooltip-context";
import i18n from "@/i18n";
import { setAuthStatus } from "@/lib/auth";
import { resetQueryCache } from "@/lib/queryClient";
import { formatRegionName } from "@/lib/region-display";
import { resetPublicConfigForTests } from "@/lib/runtime-config";
import { installFetchMock, lanxRoutes, ok } from "@/test/fetch-mock";
import { createAgent, createAgentsResponse } from "@/test/fixtures";
import { useRealChineseLocale } from "@/test/frontend/test-helpers";
import { createTestQueryClient } from "@/test/utils";

vi.unmock("react-i18next");

const LOCALES = ["zh-Hans", "zh-Hant", "en-US"] as const;
type RegionLocale = (typeof LOCALES)[number];

const LABELS: Record<RegionLocale, Record<string, string>> = {
	"zh-Hans": {
		CN: "中国大陆",
		TW: "中国台湾",
		HK: "中国香港",
		MO: "中国澳门",
	},
	"zh-Hant": {
		CN: "中國大陸",
		TW: "中國台灣",
		HK: "中國香港",
		MO: "中國澳門",
	},
	"en-US": {
		CN: "China Mainland",
		TW: "Taiwan, China",
		HK: "Hong Kong, China",
		MO: "Macao, China",
	},
};

const CODES = ["CN", "TW", "HK", "MO"] as const;
const EMOJI_CODES: Record<(typeof CODES)[number], string> = {
	CN: "🇨🇳",
	TW: "🇹🇼",
	HK: "🇭🇰",
	MO: "🇲🇴",
};
const FALLBACK_NAMES: Record<(typeof CODES)[number], string> = {
	CN: "China",
	TW: "Taiwan",
	HK: "Hong Kong",
	MO: "Macau",
};

async function useLocale(locale: RegionLocale): Promise<void> {
	await useRealChineseLocale();
	if (locale !== "zh-Hans") await i18n.changeLanguage(locale);
}

function TooltipSeeder({ data }: { data: TooltipData }) {
	const { setTooltipData } = useTooltip();
	useEffect(() => {
		setTooltipData(data);
	}, [data, setTooltipData]);
	return null;
}

function renderWithServerData(node: React.ReactNode) {
	window.history.replaceState({}, "", "/server/example-agent-01");
	return render(
		<BrowserRouter>
			<QueryClientProvider client={createTestQueryClient()}>
				<ServerDataProvider>{node}</ServerDataProvider>
			</QueryClientProvider>
		</BrowserRouter>,
	);
}

beforeEach(() => {
	resetPublicConfigForTests();
	resetQueryCache();
});

afterEach(() => {
	cleanup();
});

describe.each(LOCALES)("地区名称映射 %s", (locale) => {
	it("CN/TW/HK/MO 与对应旗帜、旗帜类名及未知回退均正确", async () => {
		await useLocale(locale);
		for (const code of CODES) {
			const expected = LABELS[locale][code];
			expect(formatRegionName(code, { locale })).toBe(expected);
			expect(formatRegionName(` ${code.toLowerCase()} `, { locale })).toBe(
				expected,
			);
			expect(formatRegionName(EMOJI_CODES[code], { locale })).toBe(expected);
			expect(formatRegionName(`flag:${code.toLowerCase()}`, { locale })).toBe(
				expected,
			);
			expect(formatRegionName(`fi-${code.toLowerCase()}`, { locale })).toBe(
				expected,
			);
			expect(
				formatRegionName(code, {
					locale,
					fallback: FALLBACK_NAMES[code],
				}),
			).toBe(expected);
		}

		expect(formatRegionName("US", { locale })).toBe("United States of America");
		expect(
			formatRegionName("US", {
				locale,
				fallback: "United States",
			}),
		).toBe("United States");
		expect(formatRegionName("", { locale })).toBe("");
		expect(formatRegionName("  ", { locale, fallback: "Fallback" })).toBe(
			"Fallback",
		);
		expect(formatRegionName("ZZ", { locale })).toBe("ZZ");
		expect(formatRegionName("ZZ", { locale, fallback: "Fallback" })).toBe(
			"Fallback",
		);
		expect(formatRegionName("🇦🇨", { locale, fallback: "Fallback" })).toBe(
			"Fallback",
		);
		expect(formatRegionName("🇦🇨", { locale })).toBe("🇦🇨");
	});

	it.each(CODES)("地图提示 code=%s 显示当前语言标签", async (code) => {
		await useLocale(locale);
		render(
			<MapTooltipProvider>
				<TooltipSeeder
					data={{
						centroid: [0, 0],
						country: FALLBACK_NAMES[code],
						countryCode: code,
						count: 1,
						servers: [],
					}}
				/>
				<MapTooltip />
			</MapTooltipProvider>,
		);
		expect(await screen.findByText(LABELS[locale][code])).toBeInTheDocument();
		cleanup();
	});

	it("交互地图悬浮 feature 使用 code 映射标签且保留高亮", async () => {
		await useLocale(locale);
		const feature = {
			type: "Feature",
			properties: { iso_a2_eh: "CN", name: "China" },
			geometry: {
				type: "Polygon",
				coordinates: [
					[
						[100, 30],
						[110, 30],
						[110, 40],
						[100, 40],
						[100, 30],
					],
				],
			},
		};
		const { container } = render(
			<BrowserRouter>
				<MapTooltipProvider>
					<InteractiveMap
						countries={["CN"]}
						serverCounts={{ CN: 1 }}
						width={900}
						height={500}
						filteredFeatures={[feature]}
						nezhaServerList={{
							result: [
								{
									id: "example-agent-01",
									name: "Example Edge 01",
									online_status: true,
									host: { CountryCode: "CN" },
								},
							],
						}}
					/>
				</MapTooltipProvider>
			</BrowserRouter>,
		);
		const highlightedPath = container.querySelector("svg path.fill-green-700");
		expect(highlightedPath).not.toBeNull();
		fireEvent.mouseEnter(highlightedPath as Element);
		expect(await screen.findByText(LABELS[locale].CN)).toBeInTheDocument();
		expect(screen.queryByText("China")).toBeNull();
	});

	it("详情地区卡显示当前语言标签", async () => {
		await useLocale(locale);
		for (const code of CODES) {
			cleanup();
			resetQueryCache();
			setAuthStatus("authenticated");
			installFetchMock(
				lanxRoutes({
					authenticated: () => true,
					agents: () =>
						ok(createAgentsResponse([createAgent({ region: code })])),
				}),
			);
			renderWithServerData(<ServerDetailClient server_id="example-agent-01" />);
			expect(await screen.findByText(LABELS[locale][code])).toBeInTheDocument();
			cleanup();
		}
	});
});
