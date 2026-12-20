// 前台地区名称映射：把地区码或旗帜转换为显示名称
// Dashboard region display mapping: convert region codes or flags into display names

import countries from "i18n-iso-countries";
import enLocale from "i18n-iso-countries/langs/en.json";
import { convertEmojiToCountryCode, isEmojiFlag } from "@/lib/utils";

countries.registerLocale(enLocale);

export interface RegionNameOptions {
	locale?: string | null;
	fallback?: string | null;
}

// 地区码对应的显示名称
// Display names for region codes
const REGION_LABELS: Record<string, string> = {
	CN: "China Mainland",
	TW: "Taiwan, China",
	HK: "Hong Kong, China",
	MO: "Macao, China",
};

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
	const fallback = (options.fallback ?? "").trim();
	const trimmed = (region ?? "").trim();
	if (!trimmed) return fallback;

	const code = toRegionCode(trimmed);
	if (code) {
		const specialLabel = REGION_LABELS[code];
		if (specialLabel) return specialLabel;
		if (fallback) return fallback;
		return countries.getName(code, "en") || trimmed;
	}

	if (fallback) return fallback;
	return trimmed;
}
