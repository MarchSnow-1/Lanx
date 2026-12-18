// 管理后台个人信息页测试：资料展示、用户名与密码修改、校验与本地化错误
// Admin profile page tests: profile display, username/password updates, validation and localized errors

import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import adminI18n from "@/admin/lib/i18n";
import type { AdminProfile, AdminProfileUpdate } from "@/admin/types/admin";
import {
	adminRoutes,
	installAdminFetchMock,
	ok,
	renderAdmin,
} from "./admin-test-utils";

describe("admin profile", () => {
	it("shows the username, avatar icon, security panel and the unsupported reject-password tip", async () => {
		const user = userEvent.setup();
		installAdminFetchMock(
			adminRoutes({
				profile: () => ({ username: "example-admin" }),
			}),
		);
		renderAdmin("/admin/profile");
		expect(await screen.findByTestId("admin-profile-page")).toBeInTheDocument();
		expect(await screen.findByText("example-admin")).toBeInTheDocument();
		const avatar = screen.getByTestId("admin-profile-avatar");
		expect(avatar.querySelector("svg")).not.toBeNull();
		expect(avatar).toHaveTextContent("");
		expect(
			screen.getByTestId("admin-security-policy-card"),
		).toBeInTheDocument();
		expect(
			screen.queryByTestId("admin-profile-agent-count"),
		).not.toBeInTheDocument();
		expect(
			screen.queryByTestId("admin-profile-group-count"),
		).not.toBeInTheDocument();
		await user.click(screen.getByRole("button", { name: "UpdateProfile" }));
		const dialog = await screen.findByRole("dialog");
		expect(
			within(dialog).getByTestId("admin-profile-reject-password-tip"),
		).toHaveTextContent("Admin.RejectPasswordUnsupported");
		await user.keyboard("{Escape}");
	});

	it("updates the password and sends only the provided fields", async () => {
		const user = userEvent.setup();
		const bodies: AdminProfileUpdate[] = [];
		installAdminFetchMock(
			adminRoutes({
				profile: () => ({ username: "example-admin" }),
				onUpdateProfile: (input) => {
					bodies.push(input);
					return ok({ ok: true, profile: { username: "example-admin" } });
				},
			}),
		);
		renderAdmin("/admin/profile");
		await screen.findByTestId("admin-profile-page");
		await user.click(screen.getByRole("button", { name: "UpdateProfile" }));
		const dialog = await screen.findByRole("dialog");
		await user.type(
			within(dialog).getByTestId("admin-profile-original-password"),
			"example-current-password",
		);
		await user.type(
			within(dialog).getByTestId("admin-profile-new-password"),
			"example-new-password",
		);
		await user.click(within(dialog).getByRole("button", { name: "Confirm" }));
		await waitFor(() =>
			expect(bodies).toEqual([
				{
					original_password: "example-current-password",
					new_password: "example-new-password",
				},
			]),
		);
		await waitFor(() =>
			expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
		);
	});

	it("updates the username, refreshes the header and sends only the new username", async () => {
		const user = userEvent.setup();
		let profile: AdminProfile = { username: "example-admin" };
		const bodies: AdminProfileUpdate[] = [];
		installAdminFetchMock(
			adminRoutes({
				profile: () => profile,
				onUpdateProfile: (input) => {
					bodies.push(input);
					if (input.new_username) {
						profile = { username: input.new_username };
					}
					return ok({ ok: true, profile });
				},
			}),
		);
		renderAdmin("/admin/profile");
		expect(await screen.findByText("example-admin")).toBeInTheDocument();
		await user.click(screen.getByRole("button", { name: "UpdateProfile" }));
		const dialog = await screen.findByRole("dialog");
		await user.type(
			within(dialog).getByTestId("admin-profile-original-password"),
			"example-current-password",
		);
		await user.type(
			within(dialog).getByTestId("admin-profile-new-username"),
			"example-renamed",
		);
		await user.click(within(dialog).getByRole("button", { name: "Confirm" }));
		await waitFor(() =>
			expect(bodies).toEqual([
				{
					original_password: "example-current-password",
					new_username: "example-renamed",
				},
			]),
		);
		await waitFor(() =>
			expect(screen.getAllByText("example-renamed").length).toBeGreaterThan(0),
		);
		expect(screen.getByTestId("admin-avatar-menu")).toHaveAttribute(
			"aria-label",
			"example-renamed",
		);
	});

	it("validates the form without sending a request", async () => {
		const user = userEvent.setup();
		const { requests } = installAdminFetchMock(
			adminRoutes({ profile: () => ({ username: "example-admin" }) }),
		);
		renderAdmin("/admin/profile");
		await screen.findByTestId("admin-profile-page");
		await user.click(screen.getByRole("button", { name: "UpdateProfile" }));
		const dialog = await screen.findByRole("dialog");
		await user.click(within(dialog).getByRole("button", { name: "Confirm" }));
		expect(
			await within(dialog).findByText("Admin.PasswordRequired"),
		).toBeInTheDocument();
		expect(
			within(dialog).getByText("Admin.ProfileNothingToUpdate"),
		).toBeInTheDocument();

		await user.type(
			within(dialog).getByTestId("admin-profile-original-password"),
			"example-current-password",
		);
		await user.type(
			within(dialog).getByTestId("admin-profile-new-username"),
			"example user",
		);
		await user.type(
			within(dialog).getByTestId("admin-profile-new-password"),
			"short",
		);
		await user.click(within(dialog).getByRole("button", { name: "Confirm" }));
		expect(
			await within(dialog).findByText("Admin.UsernameInvalid"),
		).toBeInTheDocument();
		expect(
			within(dialog).getByText("Admin.PasswordInvalid"),
		).toBeInTheDocument();
		expect(
			requests.some(
				(request) =>
					request.url === "/api/v1/admin/profile" && request.method === "POST",
			),
		).toBe(false);
	});

	it("shows a localized error for a wrong current password", async () => {
		const user = userEvent.setup();
		installAdminFetchMock(
			adminRoutes({
				profile: () => ({ username: "example-admin" }),
				onUpdateProfile: () => ({
					status: 400,
					body: {
						ok: false,
						error: "invalid_credentials",
						message: "RAW_ENGLISH_MESSAGE",
					},
				}),
			}),
		);
		renderAdmin("/admin/profile");
		await screen.findByTestId("admin-profile-page");
		await user.click(screen.getByRole("button", { name: "UpdateProfile" }));
		const dialog = await screen.findByRole("dialog");
		await user.type(
			within(dialog).getByTestId("admin-profile-original-password"),
			"example-wrong-password",
		);
		await user.type(
			within(dialog).getByTestId("admin-profile-new-password"),
			"example-new-password",
		);
		await user.click(within(dialog).getByRole("button", { name: "Confirm" }));
		expect(
			await within(dialog).findByText(
				adminI18n.t("Admin.Error.invalidCredentials"),
			),
		).toBeInTheDocument();
		expect(document.body.textContent ?? "").not.toContain(
			"RAW_ENGLISH_MESSAGE",
		);
	});
});
