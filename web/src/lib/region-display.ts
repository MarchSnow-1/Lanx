// 前台地区名称映射：CN、TW、HK、MO 使用约定的三语显示名，其他地区使用现有英文国家名或地图数据名称
//
// Dashboard region display mapping: CN, TW, HK and MO use the agreed labels per locale while other regions use the existing English country names or map data names

import countries from "i18n-iso-countries";
import enLocale from "i18n-iso-countries/langs/en.json";
import { convertEmojiToCountryCode, isEmojiFlag } from "@/lib/utils";

countries.registerLocale(enLocale);

type RegionLocale = "zh-Hans" | "zh-Hant" | "en-US";

export interface RegionNameOptions {
	locale?: string | null;
	fallback?: string | null;
}

const REGION_LABELS: Record<RegionLocale, Record<string, string>> = {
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

function normalizeLocale(locale: string | null | undefined): RegionLocale {
	const value = (locale ?? "").toLowerCase();
	if (
		value.startsWith("zh-hant") ||
		value.startsWith("zh-tw") ||
		value.startsWith("zh-hk") ||
		value.startsWith("zh-mo")
	) {
		return "zh-Hant";
	}
	if (value.startsWith("en")) return "en-US";
	return "zh-Hans";
}

function toRegionCode(region: string): string | null {
	const trimmed = region.trim();
	if (!trimmed) return null;
	if (isEmojiFlag(trimmed)) {
		return convertEmojiToCountryCode(trimmed)?.toUpperCase() ?? null;
	}
	if (/^[a-z]{2}$/i.test(trimmed)) return trimmed.toUpperCase();
	const prefixed =
		/^flag:([a-z]{2})$/i.exec(trimmed) ?? /^fi-([a-z]{2})$/i.exec(trimmed);
	if (prefixed) return prefixed[1].toUpperCase();
	return null;
}

export function formatRegionName(
	region: string | null | undefined,
	options: RegionNameOptions = {},
): string {
	const locale = normalizeLocale(options.locale);
	const fallback = (options.fallback ?? "").trim();
	const trimmed = (region ?? "").trim();
	if (!trimmed) return fallback;

	const code = toRegionCode(trimmed);
	if (code) {
		const specialLabel = REGION_LABELS[locale][code];
		if (specialLabel) return specialLabel;
		if (fallback) return fallback;
		return countries.getName(code, "en") || trimmed;
	}

	if (fallback) return fallback;
	return trimmed;
}
