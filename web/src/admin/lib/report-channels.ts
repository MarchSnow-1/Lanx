// 上报渠道列表工具：统一处理协议识别、合法性校验与旧版三字段兼容回填
// Report channel helpers: unify scheme badges, URL validation, and fallback migration from legacy fields

import type { AdminSettings } from "@/admin/types/admin";

export const MAX_REPORT_CHANNELS = 16;

const REPORT_SCHEMES = ["http:", "https:", "ws:", "wss:", "tcp:"] as const;

export function detectChannelBadge(url: string): string {
	const trimmed = url.trim().toLowerCase();
	if (trimmed.startsWith("https://")) return "HTTPS";
	if (trimmed.startsWith("http://")) return "HTTP";
	if (trimmed.startsWith("wss://")) return "WSS";
	if (trimmed.startsWith("ws://")) return "WS";
	if (trimmed.startsWith("tcp://")) return "TCP";
	return "URL";
}

export function isValidReportChannelUrl(value: string): boolean {
	const trimmed = value.trim();
	if (!trimmed || trimmed.length > 256) return false;
	for (let i = 0; i < trimmed.length; i++) {
		const code = trimmed.charCodeAt(i);
		if (code < 0x20 || code === 0x7f) return false;
	}
	try {
		const parsed = new URL(trimmed);
		if (
			!(REPORT_SCHEMES as readonly string[]).includes(parsed.protocol) ||
			!parsed.hostname ||
			parsed.username ||
			parsed.password
		) {
			return false;
		}
		return true;
	} catch {
		return false;
	}
}

// 优先使用新的有序列表；若尚未保存过则按顺序兼容回填旧版三个字段
// Prefer the ordered list and fall back to legacy per-protocol fields when unset
export function resolveReportChannels(
	settings: Pick<
		AdminSettings,
		"report_channels" | "report_http_url" | "report_ws_url" | "report_tcp_url"
	>,
): string[] {
	const configured = settings.report_channels
		.map((item) => item.trim())
		.filter((item) => item.length > 0);
	if (configured.length > 0) return configured;
	const legacy: string[] = [];
	for (const candidate of [
		settings.report_http_url,
		settings.report_ws_url,
		settings.report_tcp_url,
	]) {
		const trimmed = candidate.trim();
		if (trimmed) legacy.push(trimmed);
	}
	return legacy;
}
