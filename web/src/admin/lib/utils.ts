// 管理后台共用的小工具：类名合并、安全外链判断与剪贴板复制
// Shared admin helpers: class merging, safe external links and clipboard copy

import { type ClassValue, clsx } from "clsx";
import { twMerge } from "tailwind-merge";

export function cn(...inputs: ClassValue[]) {
	return twMerge(clsx(inputs));
}

// 仅接受 http/https 链接，避免把不可信配置渲染成可点击的脚本地址
// Accept http/https links only; javascript: and data: targets are rejected before rendering as clickable URLs
export function safeExternalHref(url?: string): string | undefined {
	if (!url) return undefined;
	try {
		const parsed = new URL(url, window.location.origin);
		return parsed.protocol === "https:" || parsed.protocol === "http:"
			? parsed.href
			: undefined;
	} catch {
		return undefined;
	}
}

// 优先使用异步剪贴板，不可用时回退到临时 textarea
// Prefer the async clipboard API and fall back to a temporary textarea when unavailable
export async function copyToClipboard(text: string): Promise<boolean> {
	try {
		await navigator.clipboard.writeText(text);
		return true;
	} catch {
		// 浏览器拒绝或没有安全上下文时继续尝试兼容方案
		// Browsers may reject the call or lack a secure context, so try the legacy path next
	}
	try {
		const area = document.createElement("textarea");
		area.value = text;
		area.setAttribute("readonly", "");
		area.style.position = "fixed";
		area.style.opacity = "0";
		document.body.appendChild(area);
		area.select();
		const ok = document.execCommand("copy");
		document.body.removeChild(area);
		return ok;
	} catch {
		return false;
	}
}

export function splitComma(value: string): string[] {
	return value
		.split(",")
		.map((part) => part.trim())
		.filter(Boolean);
}

export function formatDateTime(ms?: number | null): string {
	if (!ms || !Number.isFinite(ms)) return "-";
	try {
		return new Date(ms).toLocaleString();
	} catch {
		return "-";
	}
}

// 本地时间 ISO 样式时间戳用于悬浮提示，不包含时区后缀
// Local ISO-style timestamp for hover hints, without a timezone suffix
export function formatDateTimeIso(ms?: number | null): string {
	if (!ms || !Number.isFinite(ms)) return "";
	const date = new Date(ms);
	const pad = (value: number) => String(value).padStart(2, "0");
	return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}
