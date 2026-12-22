// 后台翻译键覆盖测试：扫描管理端源码中的静态 Admin.* 文案键，确保三种语言都有对应值
// Admin translation key coverage test: scan static Admin.* keys in admin source and require values in all three locales

import { readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import enUS from "@/admin/locales/en-US/translation.json";
import jaJP from "@/admin/locales/ja-JP/translation.json";
import zhHans from "@/admin/locales/zh-Hans/translation.json";
import zhHant from "@/admin/locales/zh-Hant/translation.json";

const ADMIN_SOURCE_DIR = resolve(
	dirname(fileURLToPath(import.meta.url)),
	"../../admin",
);

function listAdminSourceFiles(dir: string): string[] {
	const files: string[] = [];
	for (const entry of readdirSync(dir)) {
		const path = join(dir, entry);
		if (statSync(path).isDirectory()) {
			if (entry === "locales") continue;
			files.push(...listAdminSourceFiles(path));
		} else if (/\.(ts|tsx)$/.test(entry) && !entry.includes(".test.")) {
			files.push(path);
		}
	}
	return files;
}

function collectAdminKeys(): string[] {
	const keys = new Set<string>();
	const pattern = /["'](Admin\.[A-Za-z0-9_.]+)["']/g;
	for (const file of listAdminSourceFiles(ADMIN_SOURCE_DIR)) {
		const source = readFileSync(file, "utf8");
		for (const match of source.matchAll(pattern)) {
			keys.add(match[1]);
		}
	}
	return [...keys].sort();
}

function resolveKey(locale: unknown, key: string): string | null {
	let current: unknown = locale;
	for (const part of key.split(".")) {
		if (typeof current !== "object" || current === null) return null;
		current = (current as Record<string, unknown>)[part];
	}
	return typeof current === "string" ? current : null;
}

describe("admin i18n key coverage", () => {
	const keys = collectAdminKeys();

	it("collects a meaningful set of static Admin.* keys", () => {
		expect(keys.length).toBeGreaterThan(100);
	});

	it("defines every static Admin.* key in zh-Hans, zh-Hant, en-US and ja-JP", () => {
		const missing: string[] = [];
		for (const [language, locale] of [
			["zh-Hans", zhHans],
			["zh-Hant", zhHant],
			["en-US", enUS],
			["ja-JP", jaJP],
		] as const) {
			for (const key of keys) {
				const value = resolveKey(locale, key);
				if (!value || value.trim().length === 0) {
					missing.push(`${language}: ${key}`);
				}
			}
		}
		expect(missing).toEqual([]);
	});
});
