// 前台 i18next 初始化模块，注册三套语言资源与回退语言
//
// Dashboard i18next initialization registering three locale resources and the fallback language

import i18n, { type Resource } from "i18next";
import { initReactI18next } from "react-i18next";
import { safeLocalStorage } from "@/lib/storage";

import enUSTranslation from "./locales/en-US/translation.json";
import jaJPTranslation from "./locales/ja-JP/translation.json";
import zhHansTranslation from "./locales/zh-Hans/translation.json";
import zhHantTranslation from "./locales/zh-Hant/translation.json";

// 提供简体中文、繁体中文、英文与日文四套本地资源，语言代码统一采用 BCP-47 风格；默认 zh-Hans，fallback en-US
// Simplified Chinese, Traditional Chinese, English and Japanese resources are bundled using BCP-47 codes; default zh-Hans, fallback en-US
export const SUPPORTED_LANGUAGES = [
	"zh-Hans",
	"zh-Hant",
	"en-US",
	"ja-JP",
] as const;
export type SupportedLanguage = (typeof SUPPORTED_LANGUAGES)[number];
export const DEFAULT_LANGUAGE: SupportedLanguage = "zh-Hans";

// 旧版本写入 localStorage 的语言代码到新代码的兼容映射
// Compatibility map from legacy localStorage language codes to the new codes
export const LEGACY_LANGUAGE_CODES: Readonly<
	Record<string, SupportedLanguage>
> = {
	"zh-CN": "zh-Hans",
	"zh-TW": "zh-Hant",
	en: "en-US",
	ja: "ja-JP",
};

// 解析任意存储值：旧代码先映射，新代码或未知值返回规范代码；无法识别时返回 null
// Resolve any stored value: legacy codes are mapped first, valid codes return themselves, unknown values return null
export function resolveSupportedLanguage(
	value: string | null | undefined,
): SupportedLanguage | null {
	if (!value) return null;
	// 不使用 Object.hasOwn：目标包含 Safari 15 早期版本，保持 ES2020 运行时可用的写法
	// Avoid Object.hasOwn to stay compatible with early Safari 15 releases within the ES2020 runtime target
	const mapped =
		value in LEGACY_LANGUAGE_CODES ? LEGACY_LANGUAGE_CODES[value] : value;
	return SUPPORTED_LANGUAGES.includes(mapped as SupportedLanguage)
		? (mapped as SupportedLanguage)
		: null;
}

const resources: Resource = {
	"zh-Hans": {
		translation: zhHansTranslation,
	},
	"zh-Hant": {
		translation: zhHantTranslation,
	},
	"en-US": {
		translation: enUSTranslation,
	},
	"ja-JP": {
		translation: jaJPTranslation,
	},
};

// 将浏览器语言标签映射到受支持的语言代码，未命中时返回 null
// Map a browser language tag to a supported locale code, returning null when unmatched
function mapBrowserLocale(
	tag: string | null | undefined,
): SupportedLanguage | null {
	if (!tag) return null;
	const lower = tag.trim().toLowerCase();
	if (!lower) return null;
	if (
		lower.startsWith("zh-hant") ||
		lower.startsWith("zh-tw") ||
		lower.startsWith("zh-hk") ||
		lower.startsWith("zh-mo")
	) {
		return "zh-Hant";
	}
	if (lower.startsWith("zh")) {
		return "zh-Hans";
	}
	if (lower.startsWith("en")) {
		return "en-US";
	}
	if (lower.startsWith("ja")) {
		return "ja-JP";
	}
	return null;
}

// 按 navigator.languages / navigator.language 顺序检测浏览器首选语言
// Detect preferred browser language from navigator.languages / navigator.language
export function detectBrowserLanguage(): SupportedLanguage {
	if (typeof navigator !== "undefined") {
		const candidates =
			Array.isArray(navigator.languages) && navigator.languages.length > 0
				? navigator.languages
				: navigator.language
					? [navigator.language]
					: [];
		for (const candidate of candidates) {
			const mapped = mapBrowserLocale(candidate);
			if (mapped) return mapped;
		}
	}
	return DEFAULT_LANGUAGE;
}

const getInitialLanguage = (): SupportedLanguage => {
	const stored = safeLocalStorage.getItem("language");
	const resolved = resolveSupportedLanguage(stored);
	if (resolved) {
		// 读取旧存储值时映射为新代码并回写，后续启动不再进入兼容分支
		// Map a legacy stored value to the new code and write it back so later startups skip the compatibility branch
		if (stored && stored !== resolved) {
			safeLocalStorage.setItem("language", resolved);
		}
		return resolved;
	}
	return detectBrowserLanguage();
};

const syncDocumentLanguage = (language: string | null | undefined) => {
	if (typeof document === "undefined") return;
	document.documentElement.lang =
		resolveSupportedLanguage(language) ?? DEFAULT_LANGUAGE;
};

i18n.use(initReactI18next).init({
	resources,
	lng: getInitialLanguage(),
	fallbackLng: "en-US",
	supportedLngs: [...SUPPORTED_LANGUAGES],
	interpolation: {
		// React 已经会安全地转义文本，这里关闭 i18next 的重复转义
		// React already escapes text safely, so disable duplicate escaping in i18next
		escapeValue: false,
	},
});

syncDocumentLanguage(i18n.resolvedLanguage ?? i18n.language);

// 语言切换时同步 <html lang>；仅在用户手动切换时由调用方写入 localStorage
// Sync <html lang> on language change; localStorage persistence happens on explicit user selection
const LANGUAGE_SYNC_EVENT = "lanx:language-changed";

const broadcastLanguageChange = (language: SupportedLanguage) => {
	if (typeof window === "undefined") return;
	window.dispatchEvent(
		new CustomEvent(LANGUAGE_SYNC_EVENT, { detail: language }),
	);
};

i18n.on("languageChanged", (lng) => {
	const resolved = resolveSupportedLanguage(lng);
	if (!resolved) return;
	syncDocumentLanguage(resolved);
	broadcastLanguageChange(resolved);
});

if (typeof window !== "undefined") {
	window.addEventListener(LANGUAGE_SYNC_EVENT, (event) => {
		const detail = (event as CustomEvent<string>).detail;
		const resolved = resolveSupportedLanguage(detail);
		if (resolved && i18n.resolvedLanguage !== resolved) {
			void i18n.changeLanguage(resolved);
		}
	});
	window.addEventListener("storage", (event) => {
		if (event.key !== "language") return;
		const resolved = resolveSupportedLanguage(event.newValue);
		if (resolved && i18n.resolvedLanguage !== resolved) {
			void i18n.changeLanguage(resolved);
		}
	});
}

export default i18n;
