// 覆盖登录页、会话守卫与登录回跳
//
// Tests covering the sign-in page, session guard and post-login return

import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import App from "@/App";
import { ThemeProvider } from "@/components/ThemeProvider";
import { TooltipProvider } from "@/components/ui/tooltip";
import { setAuthStatus } from "@/lib/auth";
import { queryClient, resetQueryCache } from "@/lib/queryClient";
import { resetPublicConfigForTests } from "@/lib/runtime-config";
import { fail, installFetchMock, lanxRoutes, ok } from "@/test/fetch-mock";
import { translate, useRealChineseLocale } from "@/test/frontend/test-helpers";

vi.unmock("react-i18next");
vi.mock("@/admin/AdminApp", () => ({
	default: () => <div data-testid="admin-app">admin-app-mounted</div>,
}));

// 登录与后台守卫测试：未登录跳转带 next、固定错误提示、不落存储、登录后按 next 回跳
// Login and admin guard tests: anonymous redirect with next, fixed error copy, no storage writes, and post-login next navigation

function renderApp(route: string) {
	window.history.replaceState({}, "", route);
	return render(
		<ThemeProvider storageKey="vite-ui-theme">
			<QueryClientProvider client={queryClient}>
				<TooltipProvider>
					<App />
				</TooltipProvider>
			</QueryClientProvider>
		</ThemeProvider>,
	);
}

function assertNoCredentialStorage() {
	const local = Object.entries({ ...localStorage });
	const session = Object.entries({ ...sessionStorage });
	const all = JSON.stringify([local, session]);
	expect(all).not.toContain("example-password");
	expect(all).not.toContain("example-session");
	expect(session).toEqual([]);
}

describe("登录与后台守卫", () => {
	beforeEach(async () => {
		resetPublicConfigForTests();
		resetQueryCache();
		setAuthStatus("checking");
		await useRealChineseLocale();
	});

	it("未登录访问 /admin/* 带完整 next 跳登录，错误凭据不落存储，成功后回跳", async () => {
		let loggedIn = false;
		const { requests } = installFetchMock(
			lanxRoutes({
				authenticated: () => loggedIn,
				login: (credentials) => {
					if (
						credentials?.username === "example" &&
						credentials.password === "example-password"
					) {
						loggedIn = true;
						return ok({ ok: true, expires_in_seconds: 43_200 });
					}
					return fail(401, "invalid_credentials");
				},
			}),
		);
		const user = userEvent.setup();
		renderApp("/admin/services?x=1");

		expect(
			await screen.findByText(translate("lanx.login.title")),
		).toBeInTheDocument();
		expect(window.location.pathname).toBe("/login");
		expect(window.location.search).toBe("?next=%2Fadmin%2Fservices%3Fx%3D1");
		expect(screen.queryByTestId("admin-app")).toBeNull();

		const usernameInput = await screen.findByLabelText(
			translate("lanx.login.usernameLabel"),
		);
		const passwordInput = screen.getByLabelText(
			translate("lanx.login.passwordLabel"),
		);
		await user.type(usernameInput, "wrong-user");
		await user.type(passwordInput, "wrong-password");
		await user.click(
			screen.getByRole("button", { name: translate("lanx.login.submit") }),
		);
		expect(
			await screen.findByText(
				translate("lanx.login.errors.invalidCredentials"),
			),
		).toBeInTheDocument();
		expect(usernameInput).toHaveValue("");
		expect(passwordInput).toHaveValue("");
		expect(window.location.pathname).toBe("/login");
		assertNoCredentialStorage();
		const failedBody = JSON.parse(
			requests.find((r) => r.url === "/api/v1/auth/login")?.body ?? "null",
		);
		expect(failedBody).toEqual({
			username: "wrong-user",
			password: "wrong-password",
		});

		await user.type(usernameInput, "example");
		await user.type(passwordInput, "example-password");
		await user.click(
			screen.getByRole("button", { name: translate("lanx.login.submit") }),
		);
		expect(await screen.findByTestId("admin-app")).toHaveTextContent(
			"admin-app-mounted",
		);
		expect(window.location.pathname).toBe("/admin/services");
		expect(window.location.search).toBe("?x=1");
		assertNoCredentialStorage();
		const loginRequests = requests.filter(
			(request) => request.url === "/api/v1/auth/login",
		);
		expect(JSON.parse(loginRequests[1].body ?? "null")).toEqual({
			username: "example",
			password: "example-password",
		});
		expect(loginRequests[1].headers["content-type"]).toContain(
			"application/json",
		);
	});

	it("登录后的 next 只接受站内路径，协议相对地址回退首页", async () => {
		let loggedIn = false;
		installFetchMock(
			lanxRoutes({
				authenticated: () => loggedIn,
				login: (credentials) => {
					if (credentials?.username === "example") {
						loggedIn = true;
						return ok({ ok: true, expires_in_seconds: 43_200 });
					}
					return fail(401, "invalid_credentials");
				},
			}),
		);
		const user = userEvent.setup();
		renderApp("/login?next=%2F%2Fexample.com%2Fevil");
		const usernameInput = await screen.findByLabelText(
			translate("lanx.login.usernameLabel"),
		);
		await user.type(usernameInput, "example");
		await user.type(
			screen.getByLabelText(translate("lanx.login.passwordLabel")),
			"example-password",
		);
		await user.click(
			screen.getByRole("button", { name: translate("lanx.login.submit") }),
		);
		expect(await screen.findByText("概览")).toBeInTheDocument();
		await waitFor(() => {
			expect(window.location.pathname).toBe("/");
		});
		expect(window.location.origin).toBe("https://localhost");
		assertNoCredentialStorage();
	});

	it("passkey sign-in posts flat assertion fields with camelCase credentials options", async () => {
		const encode = (value: string) => new TextEncoder().encode(value).buffer;
		const toBase64url = (value: string) =>
			btoa(value).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
		const getMock = vi.fn().mockResolvedValue({
			id: "example-credential-id",
			type: "public-key",
			rawId: encode("example-credential-id"),
			response: {
				clientDataJSON: encode("example-client-data"),
				authenticatorData: encode("example-auth-data"),
				signature: encode("example-signature"),
			},
		});
		Object.defineProperty(navigator, "credentials", {
			configurable: true,
			value: { get: getMock },
		});
		const base = lanxRoutes({ authenticated: () => false });
		const { requests } = installFetchMock((request) => {
			const pathname = request.url.split("?")[0];
			if (pathname === "/api/v1/auth/methods") {
				return ok({
					ok: true,
					require_password: false,
					require_totp: false,
					require_passkey: true,
					totp_enabled: false,
					has_passkey: true,
				});
			}
			if (pathname === "/api/v1/auth/passkey/start") {
				return ok({
					ok: true,
					challenge: toBase64url("example-challenge"),
					rpId: "example.com",
					allowCredentials: [
						{
							id: toBase64url("example-credential-id"),
							type: "public-key",
						},
					],
				});
			}
			if (pathname === "/api/v1/auth/login") {
				return ok({ ok: true, expires_in_seconds: 43_200 });
			}
			return base(request);
		});
		const user = userEvent.setup();
		renderApp("/login");
		await user.click(
			await screen.findByRole("button", {
				name: translate("lanx.login.passkeyButton"),
			}),
		);
		await waitFor(() => {
			expect(
				requests.some((request) => request.url === "/api/v1/auth/login"),
			).toBe(true);
		});
		expect(getMock).toHaveBeenCalledTimes(1);
		const options = getMock.mock.calls[0][0] as {
			publicKey: PublicKeyCredentialRequestOptions;
		};
		expect(options.publicKey.rpId).toBe("example.com");
		expect(options.publicKey.allowCredentials).toEqual([
			expect.objectContaining({ type: "public-key" }),
		]);
		const loginRequest = requests.find(
			(request) => request.url === "/api/v1/auth/login",
		);
		expect(JSON.parse(loginRequest?.body ?? "null")).toEqual({
			passkey: {
				credential_id: toBase64url("example-credential-id"),
				client_data_json: toBase64url("example-client-data"),
				authenticator_data: toBase64url("example-auth-data"),
				signature: toBase64url("example-signature"),
			},
		});
	});

	it("splits password, passkey, and TOTP sign-in into ordered pages", async () => {
		const encode = (value: string) => new TextEncoder().encode(value).buffer;
		const toBase64url = (value: string) =>
			btoa(value).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
		const getMock = vi.fn().mockResolvedValue({
			id: "example-credential-id",
			type: "public-key",
			rawId: encode("example-credential-id"),
			response: {
				clientDataJSON: encode("example-client-data"),
				authenticatorData: encode("example-auth-data"),
				signature: encode("example-signature"),
			},
		});
		Object.defineProperty(navigator, "credentials", {
			configurable: true,
			value: { get: getMock },
		});
		let loggedIn = false;
		const base = lanxRoutes({ authenticated: () => loggedIn });
		const { requests } = installFetchMock((request) => {
			const pathname = request.url.split("?")[0];
			if (pathname === "/api/v1/auth/methods") {
				return ok({
					ok: true,
					require_password: true,
					require_totp: true,
					require_passkey: true,
					totp_enabled: true,
					has_passkey: true,
				});
			}
			if (pathname === "/api/v1/auth/passkey/start") {
				return ok({
					ok: true,
					challenge: toBase64url("example-challenge"),
					rpId: "example.com",
					allowCredentials: [],
				});
			}
			if (pathname === "/api/v1/auth/login/password") {
				return ok({
					ok: true,
					next: "passkey",
					login_token: "example-login-token",
				});
			}
			if (pathname === "/api/v1/auth/login/passkey") {
				return ok({
					ok: true,
					next: "totp",
					login_token: "example-login-token",
				});
			}
			if (pathname === "/api/v1/auth/login/totp") {
				loggedIn = true;
				return ok({ ok: true, expires_in_seconds: 43_200 });
			}
			return base(request);
		});
		const user = userEvent.setup();
		renderApp("/login?next=%2Fadmin");
		expect(await screen.findByTestId("login-step-progress")).toHaveTextContent(
			"步骤 1 / 3",
		);
		expect(
			screen.queryByLabelText(translate("lanx.login.totpLabel")),
		).toBeNull();
		expect(
			screen.queryByRole("button", {
				name: translate("lanx.login.passkeyButton"),
			}),
		).toBeNull();

		await user.type(
			screen.getByLabelText(translate("lanx.login.usernameLabel")),
			"example",
		);
		await user.type(
			screen.getByLabelText(translate("lanx.login.passwordLabel")),
			"example-password",
		);
		await user.click(
			screen.getByRole("button", { name: translate("lanx.login.next") }),
		);
		expect(
			await screen.findByRole("button", {
				name: translate("lanx.login.passkeyButton"),
			}),
		).toBeInTheDocument();
		expect(screen.getByTestId("login-step-progress")).toHaveTextContent(
			"步骤 2 / 3",
		);
		expect(
			screen.queryByLabelText(translate("lanx.login.usernameLabel")),
		).toBeNull();
		expect(
			screen.queryByLabelText(translate("lanx.login.totpLabel")),
		).toBeNull();

		await user.click(
			screen.getByRole("button", {
				name: translate("lanx.login.passkeyButton"),
			}),
		);
		expect(
			await screen.findByLabelText(translate("lanx.login.totpLabel")),
		).toBeInTheDocument();
		expect(screen.getByTestId("login-step-progress")).toHaveTextContent(
			"步骤 3 / 3",
		);
		expect(
			screen.queryByRole("button", {
				name: translate("lanx.login.passkeyButton"),
			}),
		).toBeNull();

		await user.type(
			screen.getByLabelText(translate("lanx.login.totpLabel")),
			"123456",
		);
		await user.click(
			screen.getByRole("button", { name: translate("lanx.login.submit") }),
		);
		expect(await screen.findByTestId("admin-app")).toBeInTheDocument();
		const authRequests = requests.filter((request) =>
			request.url.startsWith("/api/v1/auth/login"),
		);
		expect(authRequests.map((request) => request.url)).toEqual([
			"/api/v1/auth/login/password",
			"/api/v1/auth/login/passkey",
			"/api/v1/auth/login/totp",
		]);
		expect(JSON.parse(authRequests[0].body ?? "null")).toEqual({
			username: "example",
			password: "example-password",
		});
		const passkeyBody = JSON.parse(authRequests[1].body ?? "null") as {
			login_token?: string;
			passkey?: Record<string, string>;
		};
		expect(passkeyBody.login_token).toBe("example-login-token");
		expect(passkeyBody.passkey?.credential_id).toBe(
			toBase64url("example-credential-id"),
		);
		expect(JSON.parse(authRequests[2].body ?? "null")).toEqual({
			login_token: "example-login-token",
			totp_code: "123456",
		});
		expect(getMock).toHaveBeenCalledTimes(1);
		expect(window.location.pathname).toBe("/admin");
	});
});
