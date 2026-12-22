// 前台运行时配置模块，加载公开配置并应用到标题、主题与页面元信息
//
// Dashboard runtime config module loading public settings into title, theme and page metadata

import { useSyncExternalStore } from "react";
import { fetchPublicConfig } from "@/lib/lanx-api";

// 前台运行时配置：默认值与 Vite 环境变量可覆盖，随后由 /api/v1/public/config 的站点设置覆盖
// Dashboard runtime configuration: defaults can be overridden by Vite build-time variables, then by site settings from /api/v1/public/config

export interface PublicLink {
	name: string;
	url: string;
}

export type SizeUnit = "binary" | "decimal";
export type SpeedUnit = "bytes" | "bits";

export interface PublicConfig {
	site_title: string;
	site_description: string;
	logo_url: string;
	links: PublicLink[];
	default_locale: string;
	show_flag: boolean;
	disable_cartoon: boolean;
	reduce_motion: boolean;
	show_tag: boolean;
	show_tag_count: boolean;
	show_net_transfer: boolean;
	force_use_svg_flag: boolean;
	fixed_top_server_name: boolean;
	disable_index: boolean;
	show_ip_info: boolean;
	show_server_detail_summary: boolean;
	show_online_periods: boolean;
	fetch_interval_ms: number;
	font_family: string;
	theme_color: string;
	size_unit: SizeUnit;
	speed_unit: SpeedUnit;
	custom_css: string;
	custom_html: string;
	server_version: string;
}

const DEFAULT_FETCH_INTERVAL_MS = 5000;

function viteEnv(name: string): string | undefined {
	const env = import.meta.env as Record<string, unknown>;
	const value = env[`VITE_${name}`];
	return typeof value === "string" && value.length > 0 ? value : undefined;
}

function parseBooleanFlag(value: unknown, fallback: boolean): boolean {
	if (typeof value === "boolean") return value;
	if (typeof value !== "string") return fallback;
	const normalized = value.trim().toLowerCase();
	if (normalized === "true" || normalized === "1") return true;
	if (normalized === "false" || normalized === "0") return false;
	return fallback;
}

function parseIntervalMs(value: unknown): number | undefined {
	const parsed =
		typeof value === "number"
			? value
			: Number.parseInt(String(value ?? ""), 10);
	if (!Number.isFinite(parsed) || parsed < 1000 || parsed > 60000)
		return undefined;
	return Math.round(parsed);
}

function parseLinks(value: unknown): PublicLink[] | undefined {
	if (Array.isArray(value)) {
		return value.flatMap((item) => {
			if (
				typeof item === "object" &&
				item !== null &&
				"name" in item &&
				"url" in item &&
				typeof item.name === "string" &&
				typeof item.url === "string"
			) {
				return [{ name: item.name, url: item.url }];
			}
			return [];
		});
	}
	if (typeof value === "string" && value.trim().length > 0) {
		try {
			return parseLinks(JSON.parse(value));
		} catch {
			return [];
		}
	}
	return undefined;
}

function buildEnvDefaults(): PublicConfig {
	return {
		site_title: viteEnv("SITE_TITLE") ?? "",
		site_description: viteEnv("SITE_DESCRIPTION") ?? "",
		logo_url: viteEnv("LOGO_URL") ?? "",
		links: parseLinks(viteEnv("LINKS")) ?? [],
		default_locale: viteEnv("DEFAULT_LOCALE") ?? "",
		show_flag: parseBooleanFlag(viteEnv("SHOW_FLAG"), false),
		disable_cartoon: parseBooleanFlag(viteEnv("DISABLE_CARTOON"), true),
		reduce_motion: parseBooleanFlag(viteEnv("REDUCE_MOTION"), false),
		show_tag: parseBooleanFlag(viteEnv("SHOW_TAG"), false),
		show_tag_count: parseBooleanFlag(viteEnv("SHOW_TAG_COUNT"), false),
		show_net_transfer: parseBooleanFlag(viteEnv("SHOW_NET_TRANSFER"), false),
		force_use_svg_flag: parseBooleanFlag(viteEnv("FORCE_USE_SVG_FLAG"), false),
		fixed_top_server_name: parseBooleanFlag(
			viteEnv("FIXED_TOP_SERVER_NAME"),
			false,
		),
		disable_index: parseBooleanFlag(viteEnv("DISABLE_INDEX"), false),
		show_ip_info: parseBooleanFlag(viteEnv("SHOW_IP_INFO"), false),
		show_server_detail_summary: parseBooleanFlag(
			viteEnv("SHOW_SERVER_DETAIL_SUMMARY"),
			false,
		),
		show_online_periods: parseBooleanFlag(
			viteEnv("SHOW_ONLINE_PERIODS"),
			false,
		),
		fetch_interval_ms:
			parseIntervalMs(viteEnv("FETCH_INTERVAL_MS")) ??
			DEFAULT_FETCH_INTERVAL_MS,
		font_family: viteEnv("FONT_FAMILY") ?? "",
		theme_color: viteEnv("THEME_COLOR") ?? "",
		size_unit: viteEnv("SIZE_UNIT") === "binary" ? "binary" : "decimal",
		speed_unit: viteEnv("SPEED_UNIT") === "bytes" ? "bytes" : "bits",
		custom_css: "",
		custom_html: "",
		server_version: "",
	};
}

const FORBIDDEN_HTML_TAGS = new Set([
	"SCRIPT",
	"IFRAME",
	"OBJECT",
	"EMBED",
	"LINK",
	"META",
	"BASE",
	"FORM",
	"STYLE",
]);

function isSafeCustomUrl(value: string): boolean {
	const trimmed = value.trim().toLowerCase();
	if (trimmed.startsWith("#") || trimmed.startsWith("/")) return true;
	if (
		trimmed.startsWith("http://") ||
		trimmed.startsWith("https://") ||
		trimmed.startsWith("mailto:")
	) {
		return true;
	}
	return (
		trimmed.startsWith("data:image/") && !trimmed.startsWith("data:image/svg")
	);
}

// 过滤自定义前端 HTML 中的脚本、嵌入标签与危险事件/协议，保持严格 CSP 下的安全性
// Sanitize custom frontend HTML by stripping script/embed tags, inline event handlers, and unsafe URL schemes under strict CSP
function sanitizeCustomHtml(raw: string): DocumentFragment {
	const doc = new DOMParser().parseFromString(raw, "text/html");
	const fragment = document.createDocumentFragment();
	const sanitizeNode = (node: Node): Node | null => {
		if (node.nodeType === Node.TEXT_NODE) {
			return document.createTextNode(node.textContent ?? "");
		}
		if (node.nodeType !== Node.ELEMENT_NODE) {
			return null;
		}
		const source = node as Element;
		if (FORBIDDEN_HTML_TAGS.has(source.tagName.toUpperCase())) {
			return null;
		}
		const target = document.createElement(source.tagName);
		for (const attr of Array.from(source.attributes)) {
			const name = attr.name.toLowerCase();
			if (name.startsWith("on") || name === "srcdoc") continue;
			if (
				(name === "href" || name === "src" || name === "xlink:href") &&
				!isSafeCustomUrl(attr.value)
			) {
				continue;
			}
			target.setAttribute(attr.name, attr.value);
		}
		for (const child of Array.from(source.childNodes)) {
			const cleaned = sanitizeNode(child);
			if (cleaned) target.appendChild(cleaned);
		}
		return target;
	};
	for (const child of Array.from(doc.body.childNodes)) {
		const cleaned = sanitizeNode(child);
		if (cleaned) fragment.appendChild(cleaned);
	}
	return fragment;
}

function hexToHslTriplet(hex: string): string | null {
	const match = /^#([0-9a-f]{6})$/i.exec(hex.trim());
	if (!match) return null;
	const value = Number.parseInt(match[1], 16);
	const r = ((value >> 16) & 0xff) / 255;
	const g = ((value >> 8) & 0xff) / 255;
	const b = (value & 0xff) / 255;
	const max = Math.max(r, g, b);
	const min = Math.min(r, g, b);
	const l = (max + min) / 2;
	if (max === min) return `0 0% ${(l * 100).toFixed(1)}%`;
	const delta = max - min;
	const s = l > 0.5 ? delta / (2 - max - min) : delta / (max + min);
	let h = 0;
	if (max === r) h = (g - b) / delta + (g < b ? 6 : 0);
	else if (max === g) h = (b - r) / delta + 2;
	else h = (r - g) / delta + 4;
	h /= 6;
	return `${(h * 360).toFixed(1)} ${(s * 100).toFixed(1)}% ${(l * 100).toFixed(1)}%`;
}

function applyCustomAssets(config: PublicConfig, pathname?: string): void {
	if (typeof document === "undefined") return;
	const currentPath =
		pathname ?? (typeof window !== "undefined" ? window.location.pathname : "");
	const isAdminRoute = currentPath.startsWith("/admin");
	let customStyle = document.querySelector<HTMLStyleElement>(
		'style[data-injected="custom-css"]',
	);
	const customCss = !isAdminRoute ? config.custom_css.trim() : "";
	if (customCss) {
		if (!customStyle) {
			customStyle = document.createElement("style");
			customStyle.setAttribute("data-injected", "custom-css");
			document.head.appendChild(customStyle);
		}
		customStyle.textContent = customCss;
	} else if (customStyle) {
		customStyle.remove();
	}
	let customHtmlContainer = document.querySelector<HTMLDivElement>(
		'div[data-injected="custom-html"]',
	);
	const customHtml = !isAdminRoute ? config.custom_html.trim() : "";
	if (customHtml && document.body) {
		if (!customHtmlContainer) {
			customHtmlContainer = document.createElement("div");
			customHtmlContainer.setAttribute("data-injected", "custom-html");
			document.body.appendChild(customHtmlContainer);
		}
		customHtmlContainer.replaceChildren(sanitizeCustomHtml(customHtml));
	} else if (customHtmlContainer) {
		customHtmlContainer.remove();
	}
}

function applyDocumentConfig(config: PublicConfig): void {
	if (typeof document === "undefined") return;
	const root = document.documentElement;
	const fontFamily = config.font_family.trim();
	if (fontFamily) {
		root.style.setProperty("--font-sans", fontFamily);
		if (document.body) document.body.style.fontFamily = fontFamily;
	} else {
		root.style.removeProperty("--font-sans");
		if (document.body) document.body.style.removeProperty("font-family");
	}
	const rawThemeColor = config.theme_color.trim().toLowerCase();
	const triplet =
		rawThemeColor && rawThemeColor !== "#000000"
			? hexToHslTriplet(rawThemeColor)
			: null;
	if (triplet) {
		root.style.setProperty("--primary", triplet);
		root.style.setProperty("--ring", triplet);
		root.style.setProperty("--chart-1", triplet);
	} else {
		root.style.removeProperty("--primary");
		root.style.removeProperty("--ring");
		root.style.removeProperty("--chart-1");
	}
	let robots = document.querySelector<HTMLMetaElement>('meta[name="robots"]');
	if (config.disable_index) {
		if (!robots) {
			robots = document.createElement("meta");
			robots.name = "robots";
			document.head.appendChild(robots);
		}
		robots.content = "noindex, nofollow";
	} else if (robots) {
		robots.remove();
	}
	const title = config.site_title.trim() || "Lanx";
	document.title = title;
	const description = config.site_description.trim();
	let descriptionMeta = document.querySelector<HTMLMetaElement>(
		'meta[name="description"]',
	);
	if (description) {
		if (!descriptionMeta) {
			descriptionMeta = document.createElement("meta");
			descriptionMeta.name = "description";
			document.head.appendChild(descriptionMeta);
		}
		descriptionMeta.content = description;
	} else if (descriptionMeta) {
		descriptionMeta.remove();
	}
	applyCustomAssets(config);
}

// 在 SPA 路由切换时按当前路径重新挂载或移除自定义 CSS 与 HTML，避免前后台串用
// Re-apply or remove custom CSS and HTML on SPA route transitions so dashboard assets do not leak into admin routes
export function syncCustomAssetsForRoute(pathname: string): void {
	applyCustomAssets(snapshot, pathname);
}

let snapshot: PublicConfig = buildEnvDefaults();
const listeners = new Set<() => void>();
let configPromise: Promise<PublicConfig> | null = null;

function emit(next: PublicConfig): void {
	snapshot = next;
	applyDocumentConfig(snapshot);
	for (const listener of listeners) listener();
}

export function getRuntimeConfig(): PublicConfig {
	if (typeof document !== "undefined") applyDocumentConfig(snapshot);
	return snapshot;
}

function parsePublicConfig(
	raw: Record<string, unknown>,
): Partial<PublicConfig> {
	const result: Partial<PublicConfig> = {};
	for (const key of [
		"site_title",
		"site_description",
		"logo_url",
		"default_locale",
		"font_family",
	] as const) {
		if (typeof raw[key] === "string") {
			result[key] = raw[key];
		}
	}
	if (
		typeof raw.theme_color === "string" &&
		/^#[0-9a-fA-F]{6}$/.test(raw.theme_color.trim())
	) {
		result.theme_color = raw.theme_color.trim();
	}
	for (const key of [
		"show_flag",
		"disable_cartoon",
		"reduce_motion",
		"show_tag",
		"show_tag_count",
		"show_net_transfer",
		"force_use_svg_flag",
		"fixed_top_server_name",
		"disable_index",
		"show_ip_info",
		"show_server_detail_summary",
		"show_online_periods",
	] as const) {
		if (raw[key] !== undefined) {
			result[key] = parseBooleanFlag(raw[key], snapshot[key]);
		}
	}
	if (raw.size_unit === "binary" || raw.size_unit === "decimal") {
		result.size_unit = raw.size_unit;
	}
	if (raw.speed_unit === "bytes" || raw.speed_unit === "bits") {
		result.speed_unit = raw.speed_unit;
	}
	if (typeof raw.custom_css === "string") {
		result.custom_css = raw.custom_css;
	}
	if (typeof raw.custom_html === "string") {
		result.custom_html = raw.custom_html;
	}
	const links = parseLinks(raw.links);
	if (links) result.links = links;
	// 服务端未下发 server_version 时保持为空，前台据此不显示版本号
	// Keep server_version empty when the server withholds it so the frontend shows no version
	result.server_version =
		typeof raw.server_version === "string" ? raw.server_version : "";
	const interval = parseIntervalMs(raw.fetch_interval_ms);
	if (interval !== undefined) result.fetch_interval_ms = interval;
	return result;
}

export async function loadPublicConfig(): Promise<PublicConfig> {
	if (!configPromise) {
		configPromise = fetchPublicConfig()
			.then((response) => {
				const next = { ...snapshot, ...parsePublicConfig(response.config) };
				emit(next);
				return next;
			})
			.catch(() => {
				// 请求失败时不缓存结果，登录后或下一次调用仍可重新拉取站点设置
				// Do not cache a failed request so site settings can be fetched again after sign-in or on the next call
				configPromise = null;
				return snapshot;
			});
	}
	return configPromise;
}

// 强制丢弃缓存并重新拉取 /api/v1/public/config，确保后台修改或登录态切换后立即生效
// Discard the cached promise and re-fetch /api/v1/public/config so admin saves and auth transitions apply immediately
export async function reloadPublicConfig(): Promise<PublicConfig> {
	configPromise = null;
	return loadPublicConfig();
}

// 将后台保存成功的设置立即同步到前台运行时配置，避免等待刷新页面
// Immediately apply saved admin settings to the live runtime config without requiring a page reload
export function applyRuntimeConfigPatch(patch: Partial<PublicConfig>): void {
	const next: PublicConfig = { ...snapshot, ...patch };
	emit(next);
}

export function resetPublicConfigForTests(
	config?: Partial<PublicConfig>,
): void {
	configPromise = null;
	emit({ ...buildEnvDefaults(), ...(config ?? {}) });
}

export function subscribeRuntimeConfig(listener: () => void): () => void {
	listeners.add(listener);
	return () => {
		listeners.delete(listener);
	};
}

// 用会话接口返回的版本号更新运行时配置，未下发时清空以便隐藏登录页版本
// Update the runtime config version from the session response and clear it when withheld so the login page hides the version
export function setServerVersion(version: string | undefined): void {
	const next = version ?? "";
	if (snapshot.server_version === next) return;
	emit({ ...snapshot, server_version: next });
}

export function useRuntimeConfig(): PublicConfig {
	return useSyncExternalStore(
		subscribeRuntimeConfig,
		() => snapshot,
		() => snapshot,
	);
}
