// 管理后台站点设置接口：读取并合并 Lanx 支持的设置键
// Admin site settings endpoints: read and merge the settings keys supported by Lanx

import {
	type AdminLink,
	type AdminSettings,
	DEFAULT_ADMIN_SETTINGS,
	SUPPORTED_LOCALES,
	type SupportedLocale,
} from "@/admin/types/admin";
import { adminRequest, asNumber, asRecord, asString } from "./http";

function parseBooleanLike(value: unknown, fallback: boolean): boolean {
	if (typeof value === "boolean") return value;
	if (typeof value === "string") {
		if (value === "true" || value === "1") return true;
		if (value === "false" || value === "0") return false;
	}
	if (typeof value === "number") return value !== 0;
	return fallback;
}

function parseLinks(value: unknown): AdminLink[] {
	let source = value;
	if (typeof value === "string") {
		try {
			source = JSON.parse(value);
		} catch {
			source = [];
		}
	}
	if (!Array.isArray(source)) return [];
	const links: AdminLink[] = [];
	for (const item of source) {
		const record = asRecord(item);
		if (!record) continue;
		const name = asString(record.name);
		const url = asString(record.url);
		if (name || url) links.push({ name, url });
	}
	return links;
}

function parseLocale(value: unknown, fallback: string): string {
	const locale = asString(value);
	return (SUPPORTED_LOCALES as readonly string[]).includes(locale)
		? locale
		: fallback;
}

export function normalizeSettings(value: unknown): AdminSettings {
	const record = asRecord(value) ?? {};
	return {
		site_title: asString(record.site_title, DEFAULT_ADMIN_SETTINGS.site_title),
		site_description: asString(
			record.site_description,
			DEFAULT_ADMIN_SETTINGS.site_description,
		),
		logo_url: asString(record.logo_url, DEFAULT_ADMIN_SETTINGS.logo_url),
		links: parseLinks(record.links ?? DEFAULT_ADMIN_SETTINGS.links),
		default_locale: parseLocale(
			record.default_locale,
			DEFAULT_ADMIN_SETTINGS.default_locale,
		),
		show_flag: parseBooleanLike(
			record.show_flag,
			DEFAULT_ADMIN_SETTINGS.show_flag,
		),
		disable_cartoon: parseBooleanLike(
			record.disable_cartoon,
			DEFAULT_ADMIN_SETTINGS.disable_cartoon,
		),
		reduce_motion: parseBooleanLike(
			record.reduce_motion,
			DEFAULT_ADMIN_SETTINGS.reduce_motion,
		),
		show_tag: parseBooleanLike(
			record.show_tag,
			DEFAULT_ADMIN_SETTINGS.show_tag,
		),
		show_tag_count: parseBooleanLike(
			record.show_tag_count,
			DEFAULT_ADMIN_SETTINGS.show_tag_count,
		),
		show_net_transfer: parseBooleanLike(
			record.show_net_transfer,
			DEFAULT_ADMIN_SETTINGS.show_net_transfer,
		),
		force_use_svg_flag: parseBooleanLike(
			record.force_use_svg_flag,
			DEFAULT_ADMIN_SETTINGS.force_use_svg_flag,
		),
		fixed_top_server_name: parseBooleanLike(
			record.fixed_top_server_name,
			DEFAULT_ADMIN_SETTINGS.fixed_top_server_name,
		),
		disable_index: parseBooleanLike(
			record.disable_index,
			DEFAULT_ADMIN_SETTINGS.disable_index,
		),
		show_ip_info: parseBooleanLike(
			record.show_ip_info,
			DEFAULT_ADMIN_SETTINGS.show_ip_info,
		),
		show_server_detail_summary: parseBooleanLike(
			record.show_server_detail_summary,
			DEFAULT_ADMIN_SETTINGS.show_server_detail_summary,
		),
		show_online_periods: parseBooleanLike(
			record.show_online_periods,
			DEFAULT_ADMIN_SETTINGS.show_online_periods,
		),
		show_version_guest: parseBooleanLike(
			record.show_version_guest ?? record.show_version,
			DEFAULT_ADMIN_SETTINGS.show_version_guest,
		),
		show_version_auth: parseBooleanLike(
			record.show_version_auth ?? record.show_version,
			DEFAULT_ADMIN_SETTINGS.show_version_auth,
		),
		offline_missed_reports: asNumber(
			record.offline_missed_reports,
			DEFAULT_ADMIN_SETTINGS.offline_missed_reports,
		),
		offline_after_seconds: asNumber(
			record.offline_after_seconds,
			DEFAULT_ADMIN_SETTINGS.offline_after_seconds,
		),
		fetch_interval_ms: asNumber(
			record.fetch_interval_ms,
			DEFAULT_ADMIN_SETTINGS.fetch_interval_ms,
		),
		// 空字体与空主题色表示恢复默认，原样保留供前台回退默认样式
		// Empty font and theme values mean restore-default and are preserved for the frontend fallback
		font_family: asString(
			record.font_family,
			DEFAULT_ADMIN_SETTINGS.font_family,
		),
		theme_color: asString(
			record.theme_color,
			DEFAULT_ADMIN_SETTINGS.theme_color,
		),
		size_unit:
			record.size_unit === "decimal" || record.size_unit === "binary"
				? record.size_unit
				: DEFAULT_ADMIN_SETTINGS.size_unit,
		speed_unit:
			record.speed_unit === "bits" || record.speed_unit === "bytes"
				? record.speed_unit
				: DEFAULT_ADMIN_SETTINGS.speed_unit,
		report_http_url: asString(
			record.report_http_url,
			DEFAULT_ADMIN_SETTINGS.report_http_url,
		),
		report_ws_url: asString(
			record.report_ws_url,
			DEFAULT_ADMIN_SETTINGS.report_ws_url,
		),
		report_tcp_url: asString(
			record.report_tcp_url,
			DEFAULT_ADMIN_SETTINGS.report_tcp_url,
		),
		report_channels: Array.isArray(record.report_channels)
			? record.report_channels
					.filter((item): item is string => typeof item === "string")
					.map((item) => item.trim())
					.filter((item) => item.length > 0)
			: DEFAULT_ADMIN_SETTINGS.report_channels,
		custom_css: asString(record.custom_css, DEFAULT_ADMIN_SETTINGS.custom_css),
		custom_html: asString(
			record.custom_html,
			DEFAULT_ADMIN_SETTINGS.custom_html,
		),
		web_listen: asString(record.web_listen, DEFAULT_ADMIN_SETTINGS.web_listen),
		web_tls_cert: asString(
			record.web_tls_cert,
			DEFAULT_ADMIN_SETTINGS.web_tls_cert,
		),
		web_tls_key: asString(
			record.web_tls_key,
			DEFAULT_ADMIN_SETTINGS.web_tls_key,
		),
		http_tls_cert: asString(
			record.http_tls_cert,
			DEFAULT_ADMIN_SETTINGS.http_tls_cert,
		),
		http_tls_key: asString(
			record.http_tls_key,
			DEFAULT_ADMIN_SETTINGS.http_tls_key,
		),
		ws_tls_cert: asString(
			record.ws_tls_cert,
			DEFAULT_ADMIN_SETTINGS.ws_tls_cert,
		),
		ws_tls_key: asString(record.ws_tls_key, DEFAULT_ADMIN_SETTINGS.ws_tls_key),
		tls_reload_interval_seconds: asNumber(
			record.tls_reload_interval_seconds,
			DEFAULT_ADMIN_SETTINGS.tls_reload_interval_seconds,
		),
		http_listen: asString(
			record.http_listen,
			DEFAULT_ADMIN_SETTINGS.http_listen,
		),
		ws_listen: asString(record.ws_listen, DEFAULT_ADMIN_SETTINGS.ws_listen),
		tcp_listen: asString(record.tcp_listen, DEFAULT_ADMIN_SETTINGS.tcp_listen),
	};
}

export async function fetchAdminSettings(
	signal?: AbortSignal,
): Promise<AdminSettings> {
	const data = await adminRequest<Record<string, unknown>>(
		"/api/v1/admin/settings",
		{ signal },
	);
	const record = asRecord(data) ?? {};
	return normalizeSettings(record.settings ?? record);
}

export async function saveAdminSettings(
	settings: AdminSettings,
): Promise<AdminSettings> {
	const payload: AdminSettings = {
		...settings,
		links: settings.links.map((link) => ({
			name: link.name.trim(),
			url: link.url.trim(),
		})),
	};
	// 空字体与空主题色表示恢复默认，原样提交以便服务端清除自定义值
	// Empty font and theme values mean restore-default and are submitted as-is so the server clears customization
	const data = await adminRequest<Record<string, unknown>>(
		"/api/v1/admin/settings",
		{ method: "POST", body: { settings: payload } },
	);
	const record = asRecord(data) ?? {};
	return normalizeSettings(record.settings ?? payload);
}

// 仅提交部分设置键，避免修改监听地址时误覆盖其他未保存字段
// Submit only a subset of settings keys so saving listen addresses does not overwrite other unsaved fields
export async function saveAdminSettingsPatch(
	patch: Partial<AdminSettings>,
	fallback: AdminSettings,
): Promise<AdminSettings> {
	const data = await adminRequest<Record<string, unknown>>(
		"/api/v1/admin/settings",
		{ method: "POST", body: { settings: patch } },
	);
	const record = asRecord(data) ?? {};
	return normalizeSettings(record.settings ?? { ...fallback, ...patch });
}

export async function restartServer(): Promise<void> {
	await adminRequest("/api/v1/admin/server/restart", { method: "POST" });
}

export function isSupportedLocale(value: string): value is SupportedLocale {
	return (SUPPORTED_LOCALES as readonly string[]).includes(value);
}
