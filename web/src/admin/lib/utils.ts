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

// 将临时 textarea 挂在当前对话框内，避免 Radix Dialog 焦点锁打断选区并恢复原焦点与选区
// Mount the temporary textarea inside the active dialog so Radix focus trapping does not interrupt selection, then restore focus and selection
function fallbackCopyWithTextarea(text: string): boolean {
	try {
		const previousActive =
			document.activeElement instanceof HTMLElement
				? document.activeElement
				: null;
		const selection = document.getSelection();
		const savedRanges: Range[] = [];
		if (selection) {
			for (let i = 0; i < selection.rangeCount; i += 1) {
				savedRanges.push(selection.getRangeAt(i).cloneRange());
			}
		}
		const container =
			(previousActive?.closest('[role="dialog"]') as HTMLElement | null) ??
			document.body;
		const area = document.createElement("textarea");
		area.value = text;
		area.setAttribute("readonly", "");
		area.setAttribute("aria-hidden", "true");
		area.tabIndex = -1;
		area.style.position = "fixed";
		area.style.top = "0";
		area.style.left = "0";
		area.style.width = "1px";
		area.style.height = "1px";
		area.style.padding = "0";
		area.style.border = "0";
		area.style.opacity = "0";
		area.style.pointerEvents = "none";
		container.appendChild(area);
		try {
			area.focus({ preventScroll: true });
			area.select();
			area.setSelectionRange(0, text.length);
			return document.execCommand("copy");
		} finally {
			container.removeChild(area);
			if (selection) {
				selection.removeAllRanges();
				for (const range of savedRanges) {
					selection.addRange(range);
				}
			}
			previousActive?.focus({ preventScroll: true });
		}
	} catch {
		return false;
	}
}

// 在非安全上下文中直接同步回退到 textarea，避免 await 失败后丢失点击手势
// In insecure contexts, fall back synchronously to a temporary textarea so a failed await does not drop user activation
export async function copyToClipboard(text: string): Promise<boolean> {
	const canUseAsyncClipboard =
		typeof navigator !== "undefined" &&
		typeof navigator.clipboard?.writeText === "function" &&
		(typeof window === "undefined" || window.isSecureContext !== false);
	if (canUseAsyncClipboard) {
		try {
			await navigator.clipboard.writeText(text);
			return true;
		} catch {
			// 浏览器拒绝写入权限时继续尝试兼容方案
			// Continue to the legacy path when clipboard permission is denied
		}
	}
	return fallbackCopyWithTextarea(text);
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
