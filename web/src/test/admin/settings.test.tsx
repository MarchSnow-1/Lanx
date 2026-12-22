// 管理后台设置与主题样式页测试：表单渲染、自动保存与校验
// Admin settings and theme & style page tests: form render, auto-save and validation

import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { fetchAdminSettings, saveAdminSettings } from "@/admin/api/settings";
import {
	type AdminSettings,
	DEFAULT_ADMIN_SETTINGS,
} from "@/admin/types/admin";
import {
	adminRoutes,
	installAdminFetchMock,
	makeSettings,
	ok,
	renderAdmin,
} from "./admin-test-utils";

const initialSettings = makeSettings({
	site_title: "Lanx",
	site_description: "Example description",
	logo_url: "https://example.com/logo.svg",
	links: [{ name: "Example", url: "https://example.com" }],
	fetch_interval_ms: 3000,
});

describe("admin settings", () => {
	it("renders core settings on /admin/settings", async () => {
		installAdminFetchMock(adminRoutes({ settings: () => initialSettings }));
		renderAdmin("/admin/settings");
		const titleInput = await screen.findByTestId("admin-setting-site-title");
		expect(titleInput).toHaveValue("Lanx");
		expect(screen.getByTestId("admin-setting-site-description")).toHaveValue(
			"Example description",
		);
		expect(screen.getByTestId("admin-setting-size-unit")).toBeInTheDocument();
		expect(screen.getByTestId("admin-setting-speed-unit")).toBeInTheDocument();
		expect(
			screen.getByTestId("admin-setting-report-channels"),
		).toBeInTheDocument();
		expect(
			screen.queryByTestId("admin-setting-default-locale"),
		).not.toBeInTheDocument();
	});

	it("renders logo, links, switches and custom code tips on /admin/settings/frontends", async () => {
		installAdminFetchMock(adminRoutes({ settings: () => initialSettings }));
		renderAdmin("/admin/settings/frontends");
		expect(await screen.findByTestId("admin-setting-logo-url")).toHaveValue(
			"https://example.com/logo.svg",
		);
		expect(screen.getByTestId("admin-setting-fetch-interval")).toHaveValue(
			3000,
		);
		const switches = screen.getByTestId("admin-setting-switches");
		expect(within(switches).getAllByRole("checkbox").length).toBe(14);
		expect(
			screen.getByTestId("admin-setting-show_version_guest"),
		).toBeChecked();
		expect(screen.getByTestId("admin-setting-show_version_auth")).toBeChecked();
		expect(screen.getByText("Admin.ShowFlagHint")).toBeInTheDocument();
		expect(screen.getByText("Admin.DisableIndexHint")).toBeInTheDocument();
		expect(screen.getByTestId("admin-setting-custom-css")).toBeInTheDocument();
		expect(screen.getByTestId("admin-setting-custom-html")).toBeInTheDocument();
	});

	it("auto-saves checkbox changes immediately on /admin/settings/frontends", async () => {
		const user = userEvent.setup();
		const bodies: AdminSettings[] = [];
		installAdminFetchMock(
			adminRoutes({
				settings: () => initialSettings,
				onSaveSettings: (settings) => {
					bodies.push(settings);
					return ok({ ok: true, settings });
				},
			}),
		);
		renderAdmin("/admin/settings/frontends");
		await screen.findByTestId("admin-setting-logo-url");
		await user.click(screen.getByText("Admin.DisableCartoon"));

		await waitFor(() => expect(bodies).toHaveLength(1));
		expect(bodies[0].disable_cartoon).toBe(false);
	});

	it("rejects an invalid logo URL without sending a request", async () => {
		const bodies: AdminSettings[] = [];
		installAdminFetchMock(
			adminRoutes({
				settings: () => initialSettings,
				onSaveSettings: (settings) => {
					bodies.push(settings);
					return ok({ ok: true, settings });
				},
			}),
		);
		renderAdmin("/admin/settings/frontends");
		const logoInput = await screen.findByTestId("admin-setting-logo-url");
		fireEvent.change(logoInput, { target: { value: "javascript:alert(1)" } });

		expect(
			await screen.findByText("Admin.ValidationLogoUrl"),
		).toBeInTheDocument();
		expect(bodies).toHaveLength(0);
	});

	it("round-trips settings via API helpers with defaults", async () => {
		installAdminFetchMock(
			adminRoutes({
				settings: () => DEFAULT_ADMIN_SETTINGS,
				onSaveSettings: (settings) => ok({ ok: true, settings }),
			}),
		);
		const loaded = await fetchAdminSettings();
		expect(loaded.size_unit).toBe("decimal");
		expect(loaded.speed_unit).toBe("bits");
		const saved = await saveAdminSettings({
			...loaded,
			size_unit: "decimal",
			speed_unit: "bits",
		});
		expect(saved.size_unit).toBe("decimal");
		expect(saved.speed_unit).toBe("bits");
	});
});
