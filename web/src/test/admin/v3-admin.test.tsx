// 管理后台功能测试：导航精简、语言切换、TW 旗帜映射与前端管理
// Admin UI tests: nav simplification, language switcher, TW flag mapping, and frontend manager

import { screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { adminRegionFlagCode } from "@/admin/lib/region";
import {
	adminRoutes,
	installAdminFetchMock,
	renderAdmin,
} from "./admin-test-utils";

describe("admin UI", () => {
	it("maps TW flag code to CN", () => {
		expect(adminRegionFlagCode("TW")).toBe("CN");
		expect(adminRegionFlagCode("tw")).toBe("CN");
		expect(adminRegionFlagCode("US")).toBe("US");
	});

	it("renders simplified nav with Settings after Group, no waving hand, and language toggle", async () => {
		Object.defineProperty(window, "matchMedia", {
			writable: true,
			value: vi.fn().mockImplementation((query: string) => ({
				matches: true,
				media: query,
				onchange: null,
				addListener: vi.fn(),
				removeListener: vi.fn(),
				addEventListener: vi.fn(),
				removeEventListener: vi.fn(),
				dispatchEvent: vi.fn(),
			})),
		});
		installAdminFetchMock(adminRoutes({}));
		renderAdmin("/admin");
		expect(await screen.findByTestId("admin-agents-table")).toBeInTheDocument();

		expect(screen.queryByRole("link", { name: "Task" })).toBeNull();
		expect(screen.queryByRole("link", { name: "NATT" })).toBeNull();
		expect(screen.queryByRole("link", { name: "Transfer.Title" })).toBeNull();
		expect(screen.getByRole("link", { name: "Settings" })).toBeInTheDocument();
		expect(screen.getByRole("link", { name: /Lanx/ })).toHaveAttribute(
			"href",
			"/",
		);
		expect(
			screen.getByRole("button", { name: "Admin.ToggleLanguage" }),
		).toBeInTheDocument();
	});

	it("renders Theme and Custom Code sections on /admin/settings/frontends", async () => {
		installAdminFetchMock(adminRoutes({}));
		renderAdmin("/admin/settings/frontends");
		expect(
			await screen.findByTestId("settings-user-theme"),
		).toBeInTheDocument();
		expect(
			screen.getByTestId("admin-custom-code-user-tip"),
		).toBeInTheDocument();
		expect(
			screen.getByTestId("admin-custom-code-dashboard-tip"),
		).toBeInTheDocument();
	});
});
