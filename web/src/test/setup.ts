// 配置 Vitest DOM 环境、全局 mock 与测试清理
//
// Vitest DOM environment setup, global mocks and test cleanup

import "@testing-library/jest-dom/vitest";
import { cleanup } from "@testing-library/react";
import { afterEach, vi } from "vitest";
import { clearLoginRequired, setAuthStatus } from "@/lib/auth";
import { resetQueryCache } from "@/lib/queryClient";

// jsdom 不提供真实布局尺寸，过滤 Recharts 的已知 0 尺寸提示，避免淹没测试输出
// jsdom has no real layout dimensions; filter Recharts' known zero-size warning so test output stays readable
const originalConsoleWarn = console.warn.bind(console);
console.warn = (...args: unknown[]) => {
	const first = typeof args[0] === "string" ? args[0] : "";
	if (first.includes("of chart should be greater than 0")) {
		return;
	}
	originalConsoleWarn(...args);
};

vi.mock("react-i18next", () => ({
	initReactI18next: {
		type: "3rdParty",
		init: vi.fn(),
	},
	useTranslation: () => ({
		t: (key: string) => key,
		i18n: {
			language: "en-US",
			languages: ["en-US"],
			changeLanguage: vi.fn(),
		},
	}),
}));

Object.defineProperty(window, "matchMedia", {
	writable: true,
	value: vi.fn().mockImplementation((query: string) => ({
		matches: false,
		media: query,
		onchange: null,
		addListener: vi.fn(),
		removeListener: vi.fn(),
		addEventListener: vi.fn(),
		removeEventListener: vi.fn(),
		dispatchEvent: vi.fn(),
	})),
});

class ResizeObserverMock {
	observe = vi.fn();
	unobserve = vi.fn();
	disconnect = vi.fn();
}

class IntersectionObserverMock {
	readonly root = null;
	readonly rootMargin = "";
	readonly thresholds = [];

	observe = vi.fn();
	unobserve = vi.fn();
	disconnect = vi.fn();
	takeRecords = vi.fn(() => []);
}

Object.defineProperty(globalThis, "ResizeObserver", {
	writable: true,
	value: ResizeObserverMock,
});

Object.defineProperty(globalThis, "IntersectionObserver", {
	writable: true,
	value: IntersectionObserverMock,
});

Object.defineProperty(HTMLElement.prototype, "scrollIntoView", {
	configurable: true,
	value: vi.fn(),
});

Object.defineProperty(HTMLElement.prototype, "hasPointerCapture", {
	configurable: true,
	value: vi.fn(() => false),
});

Object.defineProperty(HTMLElement.prototype, "setPointerCapture", {
	configurable: true,
	value: vi.fn(),
});

Object.defineProperty(HTMLElement.prototype, "releasePointerCapture", {
	configurable: true,
	value: vi.fn(),
});

Object.defineProperty(HTMLElement.prototype, "scrollTo", {
	configurable: true,
	value: vi.fn(),
});

afterEach(() => {
	cleanup();
	localStorage.clear();
	sessionStorage.clear();
	document.head
		.querySelectorAll(
			'meta[name="theme-color"], meta[name="robots"], meta[name="description"], [data-injected]',
		)
		.forEach((node) => {
			node.remove();
		});
	document.body.querySelectorAll("[data-injected]").forEach((node) => {
		node.remove();
	});
	document.documentElement.className = "";
	document.documentElement.removeAttribute("style");
	Object.defineProperty(document, "cookie", {
		configurable: true,
		value: "",
	});
	// 每个测试结束后回到初始登录态并清空查询缓存，避免会话与轮询状态泄漏
	// Reset auth state and clear the query cache after each test so session and polling state do not leak
	resetQueryCache();
	setAuthStatus("checking");
	clearLoginRequired();
	vi.unstubAllGlobals();
	vi.restoreAllMocks();
	vi.useRealTimers();
});
