// 提供真实中文语言与前台测试辅助
//
// Real Chinese locale and dashboard testing helpers

import { QueryClientProvider } from "@tanstack/react-query";
import { render } from "@testing-library/react";
import type { ReactElement, ReactNode } from "react";
import { vi } from "vitest";
import i18n from "@/i18n";
import { createTestQueryClient } from "@/test/utils";

// 前端界面测试使用真实 i18next 资源，避免全局 setup 的占位翻译遮蔽文案断言
// Frontend UI tests use real i18next resources so the global setup translation stub does not hide copy assertions
vi.unmock("react-i18next");

export async function useRealChineseLocale(): Promise<void> {
	localStorage.clear();
	await i18n.changeLanguage("zh-Hans");
	localStorage.clear();
}

export function translate(key: string): string {
	return i18n.t(key);
}

export function renderWithQuery(ui: ReactElement) {
	const queryClient = createTestQueryClient();
	function Wrapper({ children }: { children: ReactNode }) {
		return (
			<QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
		);
	}
	return {
		queryClient,
		...render(ui, { wrapper: Wrapper }),
	};
}
