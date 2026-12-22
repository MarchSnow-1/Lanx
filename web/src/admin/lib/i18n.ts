// 管理后台独立 i18n 实例：沿用 Lanx 的 zh-Hans、zh-Hant、en-US、ja-JP 四语资源与 language 存储键
// Standalone admin i18n instance: keeps Lanx's zh-Hans, zh-Hant, en-US and ja-JP resources and the language storage key

import { createInstance } from "i18next";
import enUSTranslation from "../locales/en-US/translation.json";
import jaJPTranslation from "../locales/ja-JP/translation.json";
import zhHansTranslation from "../locales/zh-Hans/translation.json";
import zhHantTranslation from "../locales/zh-Hant/translation.json";

export const ADMIN_LANGUAGES = [
	"zh-Hans",
	"zh-Hant",
	"en-US",
	"ja-JP",
] as const;
export type AdminLanguage = (typeof ADMIN_LANGUAGES)[number];
export const ADMIN_DEFAULT_LANGUAGE: AdminLanguage = "zh-Hans";

const LEGACY_LANGUAGE_CODES: Readonly<Record<string, AdminLanguage>> = {
	"zh-CN": "zh-Hans",
	"zh-TW": "zh-Hant",
	en: "en-US",
	ja: "ja-JP",
};

export function resolveAdminLanguage(
	value: string | null | undefined,
): AdminLanguage | null {
	if (!value) return null;
	const mapped =
		value in LEGACY_LANGUAGE_CODES ? LEGACY_LANGUAGE_CODES[value] : value;
	return (ADMIN_LANGUAGES as readonly string[]).includes(mapped)
		? (mapped as AdminLanguage)
		: null;
}

function readStoredLanguage(): AdminLanguage | null {
	try {
		return resolveAdminLanguage(localStorage.getItem("language"));
	} catch {
		return null;
	}
}

export function detectBrowserAdminLanguage(): AdminLanguage {
	if (typeof navigator === "undefined") return ADMIN_DEFAULT_LANGUAGE;
	const candidates = [
		...(Array.isArray(navigator.languages) ? navigator.languages : []),
		navigator.language,
	];
	for (const raw of candidates) {
		if (!raw) continue;
		const lower = raw.toLowerCase();
		if (
			lower.startsWith("zh-tw") ||
			lower.startsWith("zh-hk") ||
			lower.startsWith("zh-mo") ||
			lower.includes("hant")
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
	}
	return ADMIN_DEFAULT_LANGUAGE;
}

function syncDocumentLanguage(language: AdminLanguage): void {
	if (typeof document !== "undefined") {
		document.documentElement.lang = language;
	}
}

const adminI18n = createInstance();

// 不注册 initReactI18next，避免把 react-i18next 的全局实例替换成管理端实例
// 管理端 Hook 通过 useAdminTranslation 显式传入这个实例
// Do not register initReactI18next, which would replace react-i18next's global instance with the admin one
// Admin components pass this instance explicitly through useAdminTranslation
void adminI18n.init({
	resources: {
		"zh-Hans": { translation: zhHansTranslation },
		"zh-Hant": { translation: zhHantTranslation },
		"en-US": { translation: enUSTranslation },
		"ja-JP": { translation: jaJPTranslation },
	},
	lng: readStoredLanguage() ?? detectBrowserAdminLanguage(),
	fallbackLng: "en-US",
	supportedLngs: [...ADMIN_LANGUAGES],
	interpolation: { escapeValue: false },
});

// 切换语言；persist 为真时同时写入共享的语言存储键，便于前后台保持一致
// Switch language; persist also writes the shared language storage key so front and admin stay aligned
export function applyAdminLanguage(
	language: string | null | undefined,
	persist: boolean,
): AdminLanguage | null {
	const resolved = resolveAdminLanguage(language);
	if (!resolved) return null;
	void adminI18n.changeLanguage(resolved);
	syncDocumentLanguage(resolved);
	if (persist) {
		try {
			localStorage.setItem("language", resolved);
		} catch {
			// 存储不可用时只影响下次启动的默认语言
			// When storage is unavailable, only the next startup default language is affected
		}
	}
	return resolved;
}

const LANGUAGE_SYNC_EVENT = "lanx:language-changed";

function broadcastLanguageChange(language: AdminLanguage): void {
	if (typeof window === "undefined") return;
	window.dispatchEvent(
		new CustomEvent(LANGUAGE_SYNC_EVENT, { detail: language }),
	);
}

adminI18n.on("languageChanged", (lng) => {
	const resolved = resolveAdminLanguage(lng);
	if (!resolved) return;
	syncDocumentLanguage(resolved);
	broadcastLanguageChange(resolved);
});

if (typeof window !== "undefined") {
	window.addEventListener(LANGUAGE_SYNC_EVENT, (event) => {
		const detail = (event as CustomEvent<string>).detail;
		const resolved = resolveAdminLanguage(detail);
		if (resolved && adminI18n.resolvedLanguage !== resolved) {
			void adminI18n.changeLanguage(resolved);
		}
	});
	window.addEventListener("storage", (event) => {
		if (event.key !== "language") return;
		const resolved = resolveAdminLanguage(event.newValue);
		if (resolved && adminI18n.resolvedLanguage !== resolved) {
			void adminI18n.changeLanguage(resolved);
		}
	});
}

syncDocumentLanguage(readStoredLanguage() ?? detectBrowserAdminLanguage());

export default adminI18n;
