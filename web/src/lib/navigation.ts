// 登录回跳路径校验与构建辅助，只接受站内路径
//
// Post-login return path validation and builder accepting same-site paths only

import { safeSessionStorage } from "@/lib/storage";

export function saveMainPageScrollPosition() {
	const scrollPosition =
		window.scrollY ||
		document.documentElement.scrollTop ||
		document.body.scrollTop ||
		0;

	safeSessionStorage.setItem("fromMainPage", "true");
	safeSessionStorage.setItem("scrollPosition", String(scrollPosition));
}

// 只接受站内绝对路径作为登录后的跳转目标，拒绝协议相对地址与外部 URL
// Only accept an in-site absolute path as the post-login target; protocol-relative and external URLs are rejected
export function safeInternalPath(value: string | null | undefined): string {
	if (!value) return "/";
	if (
		!value.startsWith("/") ||
		value.startsWith("//") ||
		value.startsWith("/\\")
	) {
		return "/";
	}
	return value;
}

// 生成带 next 参数的登录页地址
// Build the login URL carrying the next target
export function buildLoginPath(nextPath: string): string {
	return `/login?next=${encodeURIComponent(safeInternalPath(nextPath))}`;
}
