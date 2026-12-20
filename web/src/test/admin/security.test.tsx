// 管理后台安全与多因素认证测试：登录策略、TOTP 启用/禁用与 Passkey 注册/删除
// Admin security & MFA tests: login policy, TOTP setup/enable/disable, and Passkey registration/deletion

import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { SecurityPolicy, SecurityStatus } from "@/admin/api/security";
import {
	adminRoutes,
	installAdminFetchMock,
	makeSettings,
	ok,
	renderAdmin,
} from "./admin-test-utils";

describe("admin security & MFA", () => {
	it("manages login authentication policy and requires at least one factor", async () => {
		const user = userEvent.setup();
		const status: SecurityStatus = {
			policy: {
				require_password: true,
				require_totp: false,
				require_passkey: false,
			},
			totp_enabled: true,
			passkeys: [],
		};
		const savedPolicies: SecurityPolicy[] = [];

		const base = adminRoutes({
			profile: () => ({ username: "example-admin" }),
		});
		installAdminFetchMock((req) => {
			const { url, method, body } = req;
			if (method === "GET" && url === "/api/v1/admin/security") {
				return ok({ ok: true, ...status });
			}
			if (method === "POST" && url === "/api/v1/admin/security/policy") {
				const next = JSON.parse(body ?? "{}") as SecurityPolicy;
				savedPolicies.push(next);
				status.policy = next;
				return ok({ ok: true, policy: next });
			}
			return base(req);
		});

		renderAdmin("/admin/profile");
		await screen.findByTestId("admin-security-policy-card");

		await waitFor(() =>
			expect(screen.getByTestId("policy-require-totp")).not.toBeDisabled(),
		);
		expect(screen.getByTestId("policy-require-passkey")).toBeDisabled();

		await user.click(screen.getByTestId("policy-require-totp"));

		await waitFor(() =>
			expect(savedPolicies).toEqual([
				{
					require_password: true,
					require_totp: true,
					require_passkey: false,
				},
			]),
		);
		expect(screen.queryByTestId("policy-save-button")).toBeNull();
		await waitFor(() =>
			expect(screen.getByTestId("policy-require-password")).toBeEnabled(),
		);

		// 仍有其他因子时取消密码会自动保存；取消最后一个因子不应发送保存请求
		// Unchecking password while another factor remains auto-saves; unchecking the last factor should not send a save request
		await user.click(screen.getByTestId("policy-require-password"));
		await waitFor(() =>
			expect(savedPolicies).toEqual([
				{
					require_password: true,
					require_totp: true,
					require_passkey: false,
				},
				{
					require_password: false,
					require_totp: true,
					require_passkey: false,
				},
			]),
		);
		await waitFor(() =>
			expect(screen.getByTestId("policy-require-totp")).toBeEnabled(),
		);
		await user.click(screen.getByTestId("policy-require-totp"));
		expect(savedPolicies).toHaveLength(2);
		expect(screen.getByTestId("policy-require-totp")).toBeChecked();
	});

	it("sets up, enables, and disables TOTP two-factor authentication", async () => {
		const user = userEvent.setup();
		const status: SecurityStatus = {
			policy: {
				require_password: true,
				require_totp: false,
				require_passkey: false,
			},
			totp_enabled: false,
			passkeys: [],
		};

		const base = adminRoutes({
			profile: () => ({ username: "example-admin" }),
		});
		installAdminFetchMock((req) => {
			const { url, method, body } = req;
			if (method === "GET" && url === "/api/v1/admin/security") {
				return ok({ ok: true, ...status });
			}
			if (method === "POST" && url === "/api/v1/admin/security/totp/setup") {
				return ok({
					ok: true,
					secret: "EXAMPLEBASE32SECRET",
					otpauth_uri:
						"otpauth://totp/Lanx:example-admin?secret=EXAMPLEBASE32SECRET",
				});
			}
			if (method === "POST" && url === "/api/v1/admin/security/totp/enable") {
				expect(JSON.parse(body ?? "{}")).toEqual({ code: "123456" });
				status.totp_enabled = true;
				return ok({ ok: true });
			}
			if (method === "POST" && url === "/api/v1/admin/security/totp/disable") {
				expect(JSON.parse(body ?? "{}")).toEqual({
					password: "example-password",
				});
				status.totp_enabled = false;
				return ok({ ok: true });
			}
			return base(req);
		});

		renderAdmin("/admin/profile");
		await screen.findByTestId("totp-enable-button");
		await user.click(screen.getByTestId("totp-enable-button"));

		expect(await screen.findByTestId("totp-secret-input")).toHaveValue(
			"EXAMPLEBASE32SECRET",
		);
		expect(screen.getByTestId("totp-uri-input")).toHaveValue(
			"otpauth://totp/Lanx:example-admin?secret=EXAMPLEBASE32SECRET",
		);
		expect(screen.getByTestId("totp-qr-code")).toBeInTheDocument();
		expect(
			screen.getByTestId("totp-qr-code").querySelector("svg"),
		).not.toBeNull();
		const secretInput = screen.getByTestId("totp-secret-input");
		const uriInput = screen.getByTestId("totp-uri-input");
		expect(secretInput.className).toContain("blur-[5px]");
		expect(uriInput.className).toContain("blur-[5px]");
		expect(secretInput.className).toContain("transition-[filter]");
		await user.click(screen.getByTestId("totp-secret-toggle"));
		expect(secretInput.className).toContain("blur-[0px]");
		expect(secretInput.className).not.toContain("blur-[5px]");
		expect(uriInput.className).toContain("blur-[5px]");
		await user.click(screen.getByTestId("totp-uri-toggle"));
		expect(uriInput.className).toContain("blur-[0px]");
		expect(uriInput.className).not.toContain("blur-[5px]");

		await user.type(screen.getByTestId("totp-code-input"), "123456");
		await user.click(screen.getByTestId("totp-confirm-enable"));

		expect(await screen.findByTestId("totp-enabled-badge")).toBeInTheDocument();

		await user.click(screen.getByTestId("totp-disable-button"));
		await user.type(
			await screen.findByTestId("totp-disable-password-input"),
			"example-password",
		);
		await user.click(screen.getByTestId("totp-confirm-disable"));

		await waitFor(() =>
			expect(
				screen.queryByTestId("totp-enabled-badge"),
			).not.toBeInTheDocument(),
		);
	});

	it("skips the TOTP reveal transition when motion reduction is enabled", async () => {
		const user = userEvent.setup();
		const base = adminRoutes({
			profile: () => ({ username: "example-admin" }),
			settings: () => makeSettings({ reduce_motion: true }),
		});
		installAdminFetchMock((req) => {
			const { url, method } = req;
			if (method === "GET" && url === "/api/v1/admin/security") {
				return ok({
					ok: true,
					policy: {
						require_password: true,
						require_totp: false,
						require_passkey: false,
					},
					totp_enabled: false,
					passkeys: [],
				});
			}
			if (method === "POST" && url === "/api/v1/admin/security/totp/setup") {
				return ok({
					ok: true,
					secret: "EXAMPLEBASE32SECRET",
					otpauth_uri:
						"otpauth://totp/Lanx:example-admin?secret=EXAMPLEBASE32SECRET",
				});
			}
			return base(req);
		});

		renderAdmin("/admin/profile");
		await user.click(await screen.findByTestId("totp-enable-button"));
		const secretInput = await screen.findByTestId("totp-secret-input");
		await waitFor(() =>
			expect(secretInput.className).not.toContain("transition-[filter]"),
		);
		expect(secretInput.className).toContain("blur-[5px]");
		await user.click(screen.getByTestId("totp-secret-toggle"));
		expect(secretInput.className).toContain("blur-[0px]");
		expect(secretInput.className).not.toContain("transition-[filter]");
	});

	it("registers and deletes a passkey", async () => {
		const user = userEvent.setup();
		const status: SecurityStatus = {
			policy: {
				require_password: true,
				require_totp: false,
				require_passkey: false,
			},
			totp_enabled: false,
			passkeys: [],
		};

		const createMock = vi.fn().mockResolvedValue({
			response: {
				clientDataJSON: new Uint8Array([1, 2, 3]).buffer,
				attestationObject: new Uint8Array([4, 5, 6]).buffer,
			},
		});
		Object.defineProperty(navigator, "credentials", {
			configurable: true,
			value: { create: createMock },
		});

		const base = adminRoutes({
			profile: () => ({ username: "example-admin" }),
		});
		installAdminFetchMock((req) => {
			const { url, method, body } = req;
			if (method === "GET" && url === "/api/v1/admin/security") {
				return ok({ ok: true, ...status });
			}
			if (
				method === "POST" &&
				url === "/api/v1/admin/security/passkey/register/start"
			) {
				return ok({
					ok: true,
					challenge: "AQID",
					rp: { id: "example.com", name: "Lanx" },
					user: {
						id: "BAUG",
						name: "example-admin",
						displayName: "example-admin",
					},
					pubKeyCredParams: [{ type: "public-key", alg: -7 }],
				});
			}
			if (
				method === "POST" &&
				url === "/api/v1/admin/security/passkey/register/finish"
			) {
				const input = JSON.parse(body ?? "{}") as {
					name: string;
					client_data_json: string;
					attestation_object: string;
				};
				expect(input.name).toBe("Example Key");
				expect(input.client_data_json).toBe("AQID");
				expect(input.attestation_object).toBe("BAUG");
				const created = {
					id: "pk-1",
					name: input.name,
					created_at: "2026-01-01T00:00:00Z",
				};
				status.passkeys = [created];
				return ok({ ok: true, passkey: created });
			}
			if (
				method === "DELETE" &&
				url === "/api/v1/admin/security/passkey/pk-1"
			) {
				status.passkeys = [];
				return ok({ ok: true });
			}
			return base(req);
		});

		renderAdmin("/admin/profile");
		await screen.findByTestId("passkey-empty");

		await user.type(screen.getByTestId("passkey-name-input"), "Example Key");
		await user.click(screen.getByTestId("passkey-register-button"));

		expect(await screen.findByTestId("passkey-item-pk-1")).toBeInTheDocument();
		expect(createMock).toHaveBeenCalledTimes(1);

		await user.click(screen.getByTestId("passkey-delete-pk-1"));
		expect(await screen.findByTestId("passkey-empty")).toBeInTheDocument();
	});
});
