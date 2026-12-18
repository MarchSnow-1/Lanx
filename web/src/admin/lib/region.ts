// 管理端地区展示辅助：把常见地区码转换为本地化名称，其余代码按原值展示
// Admin region display helper: map common region codes to localized names and show other codes as-is

const REGION_NAME_KEYS: Readonly<Record<string, string>> = {
	CN: "Admin.RegionNames.CN",
	TW: "Admin.RegionNames.TW",
	HK: "Admin.RegionNames.HK",
	MO: "Admin.RegionNames.MO",
};

export function adminRegionLabel(
	code: string | null | undefined,
	t: (key: string) => string,
): string {
	const normalized = (code ?? "").trim();
	if (!normalized) return "";
	const key = REGION_NAME_KEYS[normalized.toUpperCase()];
	return key ? t(key) : normalized;
}

// 管理端地区旗帜码：TW 映射为 CN
// Admin region flag code: map TW to CN
export function adminRegionFlagCode(code: string | null | undefined): string {
	const normalized = (code ?? "").trim().toUpperCase();
	if (normalized === "TW") return "CN";
	return normalized;
}
