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

		const usernameInput = screen.getByLabelText(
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
});
