// 管理端地区展示辅助：把地区码转换为大写展示形式
// Admin region display helper: convert region codes into uppercase display form
export function adminRegionLabel(code: string | null | undefined): string {
	return (code ?? "").trim().toUpperCase();
}

// 管理端地区旗帜码：返回旗帜展示使用的地区码
// Admin region flag code: return the region code used for flag display
export function adminRegionFlagCode(code: string | null | undefined): string {
	const normalized = (code ?? "").trim().toUpperCase();
	if (normalized === "TW") return "CN";
	return normalized;
}
