// 前台多语言 Hook，限定支持的三套语言资源并回退到简体中文
//
// Dashboard translation hook restricted to three locale resources with a fallback to Simplified Chinese

import { useTranslation } from "react-i18next";
import { SUPPORTED_LANGUAGES } from "@/i18n";

// 兼容 next-intl 的命名空间翻译用法，底层复用项目现有的 react-i18next 资源
// Compatibility hook for next-intl style namespaced lookups backed by the existing react-i18next resources
export function useTranslations(namespace?: string) {
	const { t } = useTranslation();
	return (key: string, values?: Record<string, unknown>): string =>
		t(namespace ? `${namespace}.${key}` : key, {
			defaultValue: key,
			...values,
		});
}

// 读取当前解析后的语言代码，供 TabSwitch 等布局指示器在切换语言时重新计算宽度
// Read the resolved language code so layout indicators such as TabSwitch recalculate widths after language switches
export function useLocale(): string {
	const { i18n } = useTranslation();
	return i18n.resolvedLanguage ?? i18n.language;
}

export const LANGUAGE_ITEMS = [
	{ code: "zh-Hans", name: "简体中文" },
	{ code: "zh-Hant", name: "繁體中文" },
	{ code: "en-US", name: "English" },
	{ code: "ja-JP", name: "日本語" },
] as const;

export function isSupportedLocale(value: string): boolean {
	return (SUPPORTED_LANGUAGES as readonly string[]).includes(value);
}
