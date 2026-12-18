// 管理后台登录守卫测试：匿名访问跳转全局登录页并带回跳地址，已登录可进入管理页面
// Admin auth guard tests: anonymous visits go to the shared login page with a return target, signed-in visits render admin pages

import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { getAuthState } from "@/lib/auth";
import {
	adminRoutes,
	installAdminFetchMock,
	makeAgent,
	renderAdmin,
} from "./admin-test-utils";

describe("admin auth guard", () => {
	it("redirects anonymous visits to the shared login page with the current path as next", async () => {
		installAdminFetchMock(adminRoutes({ authenticated: () => false }));
		renderAdmin("/admin/service");
		const probe = await screen.findByTestId("login-probe");
		expect(probe).toHaveTextContent("/login|/admin/service");
		expect(getAuthState().status).toBe("anonymous");
	});

	it("keeps query parameters in the login return target", async () => {
		installAdminFetchMock(adminRoutes({ authenticated: () => false }));
		renderAdmin("/admin/settings?tab=theme");
		const probe = await screen.findByTestId("login-probe");
		expect(probe).toHaveTextContent("/login|/admin/settings?tab=theme");
	});

	it("renders the admin shell for an authenticated session", async () => {
		installAdminFetchMock(
			adminRoutes({
				agents: () => [makeAgent({ display_name: "Example Edge" })],
			}),
		);
		renderAdmin("/admin");
		expect(await screen.findByTestId("admin-agents-table")).toBeInTheDocument();
		expect(await screen.findByText("Example Edge")).toBeInTheDocument();
		expect(screen.queryByTestId("login-probe")).not.toBeInTheDocument();
	});

	it("logs out through the Lanx session endpoint and returns to login", async () => {
		const user = userEvent.setup();
		const { requests } = installAdminFetchMock(
			adminRoutes({ agents: () => [makeAgent()] }),
		);
		renderAdmin("/admin");
		await screen.findByTestId("admin-agents-table");
		const avatar = screen.getByTestId("admin-avatar-menu");
		expect(avatar).toHaveAttribute("aria-label", "example");
		await user.click(avatar);
		const logoutItem = await screen.findByRole("menuitem", { name: /Logout/ });
		await user.click(logoutItem);
		await waitFor(() => {
			expect(
				requests.some(
					(request) =>
						request.url === "/api/v1/auth/logout" && request.method === "POST",
				),
			).toBe(true);
		});
		expect(await screen.findByTestId("login-probe")).toHaveTextContent(
			"/login|",
		);
		expect(getAuthState().status).toBe("anonymous");
	});
});
