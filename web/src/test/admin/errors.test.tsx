// 管理后台错误本地化测试：错误码映射到三语提示，表单与提示不展示服务端原文或错误码
// Admin error localization tests: error codes map to three-language text, and forms and toasts do not show raw server text or codes

import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { AdminApiError } from "@/admin/api/http";
import { adminErrorMessage } from "@/admin/lib/errors";
import adminI18n from "@/admin/lib/i18n";
import {
	adminRoutes,
	installAdminFetchMock,
	makeAgent,
	makeSettings,
	renderAdmin,
} from "./admin-test-utils";

const ERROR_CASES: [string, string][] = [
	["network_error", "Admin.Error.network"],
	["invalid_response", "Admin.Error.invalidResponse"],
	["unauthorized", "Admin.Error.unauthorized"],
	["rate_limited", "Admin.Error.rateLimited"],
	["bad_request", "Admin.Error.badRequest"],
	["not_found", "Admin.Error.notFound"],
	["method_not_allowed", "Admin.Error.methodNotAllowed"],
	["payload_too_large", "Admin.Error.payloadTooLarge"],
	["internal_error", "Admin.Error.internal"],
	["auth_not_configured", "Admin.Error.notConfigured"],
];

const CHINESE_LANGUAGES = ["zh-Hans", "zh-Hant"] as const;

describe("admin error localization", () => {
	it("maps known codes to localized text without leaking raw messages or codes", async () => {
		for (const language of CHINESE_LANGUAGES) {
			await adminI18n.changeLanguage(language);
			for (const [code, key] of ERROR_CASES) {
				const message = adminErrorMessage(
					new AdminApiError("RAW_ENGLISH_MESSAGE", 400, code),
				);
				expect(message).toBe(adminI18n.t(key));
				expect(message).not.toContain("RAW_ENGLISH_MESSAGE");
				expect(message).not.toContain(code);
				expect(message).not.toMatch(/[A-Za-z]/);
			}
			const unknown = adminErrorMessage(
				new AdminApiError("RAW_UNKNOWN_MESSAGE", 500, "raw_unknown_code"),
			);
			expect(unknown).toBe(adminI18n.t("Admin.Error.generic"));
			expect(unknown).not.toContain("RAW_UNKNOWN_MESSAGE");
			expect(unknown).not.toContain("raw_unknown_code");
			expect(adminErrorMessage(new Error("RAW_ENGLISH_MESSAGE"))).toBe(
				adminI18n.t("Admin.Error.generic"),
			);
		}
	});

	it.each([
		["zh-Hans", 400, "bad_request"],
		["zh-Hant", 404, "not_found"],
	] as const)("shows a localized form error in %s without raw server text", async (language, status, code) => {
		const user = userEvent.setup();
		await adminI18n.changeLanguage(language);
		installAdminFetchMock(
			adminRoutes({
				settings: () =>
					makeSettings({
						links: [{ name: "Example", url: "https://example.com" }],
					}),
				onSaveSettings: () => ({
					status,
					body: {
						ok: false,
						error: code,
						message: "RAW_SERVER_ENGLISH_MESSAGE",
					},
				}),
			}),
		);
		renderAdmin("/admin/settings");
		const titleInput = await screen.findByTestId("admin-setting-site-title");
		await user.type(titleInput, "!");
		const error = await screen.findByTestId("admin-settings-error");
		expect(error).toHaveTextContent(
			adminI18n.t(
				`Admin.Error.${code === "bad_request" ? "badRequest" : "notFound"}`,
			),
		);
		expect(document.body.textContent ?? "").not.toContain(
			"RAW_SERVER_ENGLISH_MESSAGE",
		);
		expect(document.body.textContent ?? "").not.toContain(code);
	});

	it.each([
		["zh-Hans", 500, "internal_error"],
		["zh-Hant", 429, "rate_limited"],
	] as const)("shows a localized toast error in %s without raw server text", async (language, status, code) => {
		const user = userEvent.setup();
		await adminI18n.changeLanguage(language);
		installAdminFetchMock(
			adminRoutes({
				agents: () => [makeAgent()],
				onCreateAgent: () => ({
					status,
					body: {
						ok: false,
						error: code,
						message: "RAW_SERVER_ENGLISH_MESSAGE",
					},
				}),
			}),
		);
		renderAdmin("/admin");
		const create = await screen.findByTestId("admin-create-agent");
		await waitFor(() => expect(create).toBeEnabled());
		await user.click(create);
		const expectedKey =
			code === "internal_error"
				? "Admin.Error.internal"
				: "Admin.Error.rateLimited";
		expect(
			await screen.findByText(adminI18n.t(expectedKey)),
		).toBeInTheDocument();
		expect(document.body.textContent ?? "").not.toContain(
			"RAW_SERVER_ENGLISH_MESSAGE",
		);
		expect(document.body.textContent ?? "").not.toContain(code);
	});
});
