// 管理后台三语资源测试：语言键集合一致，品牌文案为 Lanx
// Admin locale tests: identical key sets across the three languages and Lanx as the brand name

import { describe, expect, it } from "vitest";
import adminI18n, {
	applyAdminLanguage,
	resolveAdminLanguage,
} from "@/admin/lib/i18n";
import enUS from "@/admin/locales/en-US/translation.json";
import jaJP from "@/admin/locales/ja-JP/translation.json";
import zhHans from "@/admin/locales/zh-Hans/translation.json";
import zhHant from "@/admin/locales/zh-Hant/translation.json";

function flattenKeys(value: unknown, prefix = ""): string[] {
	if (typeof value !== "object" || value === null || Array.isArray(value)) {
		return [prefix];
	}
	return Object.entries(value as Record<string, unknown>).flatMap(
		([key, child]) => flattenKeys(child, prefix ? `${prefix}.${key}` : key),
	);
}

function flattenEntries(value: unknown, prefix = ""): [string, string][] {
	if (typeof value === "string") return [[prefix, value]];
	if (typeof value !== "object" || value === null) return [];
	return Object.entries(value as Record<string, unknown>).flatMap(
		([key, child]) => flattenEntries(child, prefix ? `${prefix}.${key}` : key),
	);
}

// 常见仅简体字形集合，用于发现 zh-Hant 中混入的简体字
// Common simplified-only character set used to detect simplified characters mixed into zh-Hant
const SIMPLIFIED_ONLY = new Set(
	"与丢两严个临为义产仅从仓仪会传体储兑关册写减凭击则创删别务动区单历压参双发变号启员响围图场墙处备头实审宽对寻导将尝属帜带库应开异强录径怀态总户执抢护报拥择换据数断无旧时显暂机权条来构标样检汇没测滚点状独环现监盖盘码确离积称签类约级纹线组细终经绑结给络绝统继续维缀编缩网脚腾获装见规览触计认让议记许设访证识试话询该详语误说请读调败账贴费资踪转轮载较辑输达过运还这进连迟适选释针钟钥链销锁错键长闭问闲间阅阶险随隐页顶项须顿预频题额风验".split(
		"",
	),
);

function simplifiedCharsIn(value: string): string[] {
	return [...value].filter((char) => SIMPLIFIED_ONLY.has(char));
}

// 判断一段文本是否像整段英文用户文案；URL、占位符与常见技术缩写不算
// Decide whether a value reads like a whole English user-facing sentence; URLs, placeholders and common technical abbreviations do not count
function looksLikeEnglishUserText(value: string): boolean {
	if (value.includes("://") || value.includes("{{")) return false;
	const cjk = (value.match(/[\u3400-\u9fff]/g) ?? []).length;
	const words = (value.match(/[A-Za-z][A-Za-z'-]*/g) ?? []).filter(
		(word) => word.length >= 2,
	);
	if (cjk === 0) return words.length >= 4 && value.length >= 24;
	return words.length >= 6 && cjk <= 2;
}

describe("admin locales", () => {
	it("keeps the same key set in zh-Hans, zh-Hant, en-US and ja-JP", () => {
		const base = flattenKeys(zhHans).sort();
		expect(flattenKeys(zhHant).sort()).toEqual(base);
		expect(flattenKeys(enUS).sort()).toEqual(base);
		expect(flattenKeys(jaJP).sort()).toEqual(base);
		expect(base.length).toBeGreaterThan(0);
	});

	it("uses Lanx as the brand and provides Lanx-only admin strings", () => {
		expect(zhHans).toMatchObject({ lanx: "Lanx" });
		expect(zhHant).toMatchObject({ lanx: "Lanx" });
		expect(enUS).toMatchObject({ lanx: "Lanx" });
		expect(jaJP).toMatchObject({ lanx: "Lanx" });
		for (const locale of [zhHans, zhHant, enUS, jaJP] as Record<
			string,
			any
		>[]) {
			for (const key of [
				"NotProvided",
				"CustomCodeUnsupported",
				"CreateAgent",
				"RotateCredential",
				"DeleteAgent",
				"SiteDescription",
				"FontFamily",
				"ThemeColor",
				"FetchInterval",
				"InvalidInterval",
				"InvalidTimeout",
				"Warning",
				"ToggleMenu",
				"ToggleTheme",
				"Greeting",
				"SelectAll",
				"SelectRow",
				"MoreActions",
				"Yes",
				"No",
				"PlaceholderServerName",
				"PlaceholderTags",
				"PlaceholderServiceName",
				"PlaceholderServiceType",
				"PlaceholderWeight",
				"PlaceholderInterval",
				"PlaceholderTimeout",
				"PlaceholderLogoUrl",
				"PlaceholderLinkUrl",
				"PlaceholderFetchInterval",
				"GetInstallLink",
				"AgentInstallTitle",
				"InstallScript",
				"CopyScript",
				"InvalidRegion",
				"RegionHint",
				"PlaceholderRegion",
				"CoverageGroups",
				"CoverageAgents",
				"CoverageHint",
				"SelectGroups",
				"SelectAgents",
				"ServiceTargetHintHttp",
				"ServiceTargetHintHttps",
				"ServiceTargetHintTcp",
				"ServiceTargetHintIcmp",
				"PlaceholderTargetHttp",
				"PlaceholderTargetHttps",
				"PlaceholderTargetTcp",
				"PlaceholderTargetIcmp",
				"GroupNameRequired",
				"GroupNameExists",
				"GroupNamePlaceholder",
				"ClearSelection",
				"PasswordRequired",
				"PasswordTooLong",
				"UsernameInvalid",
				"PasswordInvalid",
				"ProfileNothingToUpdate",
				"RejectPasswordUnsupported",
				"UsernameHint",
				"PasswordHint",
			]) {
				expect(locale.Admin[key]).toBeTruthy();
			}
			for (const key of ["TokenWarning", "TokenHint"]) {
				expect(locale.Admin[key]).toBeUndefined();
			}
			for (const key of [
				"network",
				"invalidResponse",
				"unauthorized",
				"rateLimited",
				"badRequest",
				"notFound",
				"methodNotAllowed",
				"payloadTooLarge",
				"internal",
				"notConfigured",
				"generic",
				"invalidCredentials",
				"tokenUnavailable",
			]) {
				expect(locale.Admin.Error[key]).toBeTruthy();
			}
		}
	});

	it("uses Traditional Chinese for fixed terms and Lanx for the MCP resource", () => {
		expect(zhHant.Repository).toBe("倉庫");
		expect(zhHant.BlockByUser).toBe("被管理員封鎖");
		expect(zhHant.MCPOAuth.Resource).toBe("Lanx MCP 位址");
		expect(zhHans.MCPOAuth.Resource).toBe("Lanx MCP 地址");
		expect(enUS.MCPOAuth.Resource).toBe("Lanx MCP address");
	});
});

describe("admin zh-Hant locale quality", () => {
	it("contains no simplified-only characters", () => {
		const hits = flattenEntries(zhHant).flatMap(([key, value]) => {
			const chars = [...new Set(simplifiedCharsIn(value))];
			return chars.length ? [`${key}: ${chars.join("")}`] : [];
		});
		expect(hits).toEqual([]);
	});

	it("covers the fixed Traditional forms and rejects their simplified variants", () => {
		expect(zhHant.Repository).toBe("倉庫");
		expect(zhHant.BlockByUser).toBe("被管理員封鎖");
		expect(simplifiedCharsIn("仓库")).toEqual(["仓", "库"]);
		expect(simplifiedCharsIn("管理员")).toEqual(["员"]);
		expect(simplifiedCharsIn(zhHant.Repository)).toEqual([]);
		expect(simplifiedCharsIn(zhHant.BlockByUser)).toEqual([]);
	});

	it("uses Lanx for the MCP resource and removes the upstream brand", () => {
		expect(zhHant.MCPOAuth.Resource).toBe("Lanx MCP 位址");
		const brandHits = flattenEntries(zhHant).filter(([, value]) =>
			/哪吒|Nezha/i.test(value),
		);
		expect(brandHits).toEqual([]);
	});

	it("contains no whole English user-facing sentences", () => {
		expect(looksLikeEnglishUserText(enUS.FrontendManager.Description)).toBe(
			true,
		);
		expect(
			looksLikeEnglishUserText("No releases with dist.zip on this page."),
		).toBe(true);
		const hits = flattenEntries(zhHant).filter(([, value]) =>
			looksLikeEnglishUserText(value),
		);
		expect(hits).toEqual([]);
	});
});

describe("admin i18n instance", () => {
	it("maps legacy language codes to the three supported locales", () => {
		expect(resolveAdminLanguage("zh-CN")).toBe("zh-Hans");
		expect(resolveAdminLanguage("zh-TW")).toBe("zh-Hant");
		expect(resolveAdminLanguage("en")).toBe("en-US");
		expect(resolveAdminLanguage("fr")).toBeNull();
	});

	it("translates Lanx admin strings and persists an explicit language choice", async () => {
		await adminI18n.changeLanguage("zh-Hans");
		expect(adminI18n.t("lanx")).toBe("Lanx");
		expect(adminI18n.t("Admin.CreateAgent")).toBe("创建 Agent");
		applyAdminLanguage("en-US", true);
		expect(localStorage.getItem("language")).toBe("en-US");
	});

	it("resolves server list, note, setting and TOTP labels in every locale", async () => {
		for (const language of ["zh-Hans", "zh-Hant", "en-US"] as const) {
			await adminI18n.changeLanguage(language);
			for (const key of [
				"Admin.Status",
				"Admin.AgentVersion",
				"Admin.PrivateNote",
				"Admin.PublicNoteLabel",
				"Admin.ShowFlagHint",
				"Admin.Security.TotpQrLabel",
			]) {
				const value = adminI18n.t(key);
				expect(value).not.toBe(key);
				expect(value.trim().length).toBeGreaterThan(0);
			}
		}
		await adminI18n.changeLanguage("zh-Hans");
	});
});
