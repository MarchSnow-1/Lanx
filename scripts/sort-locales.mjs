// 递归按字典序排序前后台 i18n JSON 文件的键（使用 tab 缩进，与 Biome 格式一致）
// Recursively sort keys in frontend and admin i18n JSON files (tab-indented to match Biome)

import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const LOCALE_ROOTS = [
	resolve("web/src/locales"),
	resolve("web/src/admin/locales"),
];

function sortKeysDeep(value) {
	if (Array.isArray(value)) {
		return value.map(sortKeysDeep);
	}
	if (value && typeof value === "object") {
		const sorted = {};
		for (const key of Object.keys(value).sort((a, b) =>
			a.localeCompare(b, "en"),
		)) {
			sorted[key] = sortKeysDeep(value[key]);
		}
		return sorted;
	}
	return value;
}

const checkOnly = process.argv.includes("--check");
let updated = 0;
const unsorted = [];
for (const root of LOCALE_ROOTS) {
	for (const entry of readdirSync(root, { withFileTypes: true })) {
		if (!entry.isDirectory()) continue;
		const file = join(root, entry.name, "translation.json");
		const raw = readFileSync(file, "utf8");
		const parsed = JSON.parse(raw);
		const formatted = `${JSON.stringify(sortKeysDeep(parsed), null, "\t")}\n`;
		if (formatted !== raw) {
			if (checkOnly) {
				unsorted.push(file);
			} else {
				writeFileSync(file, formatted, "utf8");
				updated += 1;
				console.log(`sorted: ${file}`);
			}
		}
	}
}
if (checkOnly) {
	if (unsorted.length > 0) {
		console.error("Unsorted locale file(s):");
		for (const file of unsorted) {
			console.error(`  - ${file}`);
		}
		console.error("Run `npm run sort:locales` to fix.");
		process.exit(1);
	}
	console.log("All locale files are sorted.");
} else {
	console.log(`Done. Updated ${updated} locale file(s).`);
}
