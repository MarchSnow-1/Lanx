// 校验三语资源一致性、未提供功能的文案残留与繁中本地化
//
// Locale resource tests covering key parity, leftover copy for unsupported features and Traditional Chinese localization

import { describe, expect, it } from "vitest";
import { resolveSupportedLanguage, SUPPORTED_LANGUAGES } from "@/i18n";
import enUS from "@/locales/en-US/translation.json";
import jaJP from "@/locales/ja-JP/translation.json";
import zhHans from "@/locales/zh-Hans/translation.json";
import zhHant from "@/locales/zh-Hant/translation.json";

// 语言资源一致性测试：三种语言键集合一致、未提供功能的文案不残留、旧语言代码映射正确
// Locale resource consistency tests: identical key sets across three languages, no leftover copy for unsupported features and legacy codes resolve correctly

function flattenKeys(value: unknown, prefix = ""): string[] {
	if (typeof value !== "object" || value === null || Array.isArray(value)) {
		return [prefix];
	}
	return Object.entries(value as Record<string, unknown>).flatMap(
		([key, item]) => {
			const next = prefix ? `${prefix}.${key}` : key;
			return typeof item === "object" && item !== null && !Array.isArray(item)
				? flattenKeys(item, next)
				: [next];
		},
	);
}

function flattenValues(value: unknown): string[] {
	if (typeof value === "string") return [value];
	if (typeof value !== "object" || value === null) return [];
	return Object.values(value as Record<string, unknown>).flatMap(flattenValues);
}

describe("多语言资源", () => {
	it("简中、繁中与英文拥有一致的键集合和必要命名空间", () => {
		const zhHansKeys = flattenKeys(zhHans).sort();
		const zhHantKeys = flattenKeys(zhHant).sort();
		const enUSKeys = flattenKeys(enUS).sort();
		const jaJPKeys = flattenKeys(jaJP).sort();
		expect(zhHansKeys).toEqual(enUSKeys);
		expect(zhHansKeys).toEqual(zhHantKeys);
		expect(zhHansKeys).toEqual(jaJPKeys);
		for (const key of [
			"DashCommand.Home",
			"Global.Loading",
			"Header.p_1079-1199_Simpleandbeautifuldashbo",
			"NetworkPage.title",
			"Overview.p_2277-2331_Overview",
			"ServerCard.System",
			"ServerDetailChartClient.Process",
			"ServerDetailClient.Region",
			"ServerListClient.defaultTag",
			"ServerOverviewClient.network",
			"TabSwitch.Detail",
			"TabSwitch.Network",
			"TabSwitch.Online",
			"ThemeSwitcher.System",
			"NotFoundPage.h1_490-590_404NotFound",
			"IPInfo.unavailable",
			"Footer.p_146-598_Findthecodeon",
			"Common.close",
			"Common.changeLanguage",
			"Common.toggleTheme",
			"Common.serverUsageBar",
			"lanx.login.title",
			"lanx.trafficTitle",
			"serviceTracker.uptime",
			"serverOnlineHistory.days30",
			"ServerDetailClient.Unknown",
		]) {
			expect(zhHansKeys).toContain(key);
		}
	});

	it("不含未提供功能的文案残留", () => {
		const forbiddenKey = /temperature|gpu|processTop|firstSeen|hostMonitoring/i;
		const forbiddenValue = new RegExp(
			[
				["Host", "monitoring"].join("\\s+"),
				["主机", "监控"].join(""),
				["主機", "監控"].join(""),
				["Tem", "perature"].join(""),
				["温", "度"].join(""),
				["溫", "度"].join(""),
				["G", "P", "U"].join(""),
				["First", "seen"].join("\\s+"),
				["首次", "出现"].join(""),
				["首次", "出現"].join(""),
			].join("|"),
			"i",
		);
		for (const locale of [zhHans, zhHant, enUS, jaJP]) {
			const keys = flattenKeys(locale);
			expect(keys.filter((key) => forbiddenKey.test(key))).toEqual([]);
			expect(
				flattenValues(locale).filter((value) => forbiddenValue.test(value)),
			).toEqual([]);
		}
	});

	it("语言代码提供四套资源并兼容旧存储代码", () => {
		expect(SUPPORTED_LANGUAGES).toEqual([
			"zh-Hans",
			"zh-Hant",
			"en-US",
			"ja-JP",
		]);
		expect(resolveSupportedLanguage("zh-CN")).toBe("zh-Hans");
		expect(resolveSupportedLanguage("zh-TW")).toBe("zh-Hant");
		expect(resolveSupportedLanguage("en")).toBe("en-US");
		expect(resolveSupportedLanguage("ja")).toBe("ja-JP");
		expect(resolveSupportedLanguage("ja-JP")).toBe("ja-JP");
		expect(resolveSupportedLanguage("zh-Hans")).toBe("zh-Hans");
		expect(resolveSupportedLanguage("fr")).toBeNull();
		expect(resolveSupportedLanguage("")).toBeNull();
	});

	it("繁中资源使用繁体并修正在线记录残留英文", () => {
		expect(zhHant.serverOnlineHistory.offlinePeriods).toBe("離線時段");
		expect(zhHant.serverOnlineHistory.expandMore).toBe("展開更多");
		expect(zhHant.serverOnlineHistory.today).toBe("今天");

		const allowedBrands = new Set(["Mage Microsoft Windows"]);
		const englishSentence = /[A-Za-z]{2,}(?:\s+[A-Za-z]{2,})+/;
		const simplifiedOnly =
			/[这个为时线历记录离开关页务网络载显数据处设备标签组览总统进运长状态让请选择图错误试证码语简体]/;
		const values = flattenValues(zhHant);
		expect(
			values.filter(
				(value) => englishSentence.test(value) && !allowedBrands.has(value),
			),
		).toEqual([]);
		expect(values.filter((value) => simplifiedOnly.test(value))).toEqual([]);
	});
});
