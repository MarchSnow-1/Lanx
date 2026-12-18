// 管理后台深色主题测试：深色 token 对比度与按钮显式文字颜色
// Admin dark theme tests: dark token contrast and explicit button text colors

import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import adminCss from "@/admin/admin.css?raw";
import {
	adminRoutes,
	installAdminFetchMock,
	makeService,
	renderAdmin,
} from "./admin-test-utils";

function tokenValue(css: string, blockStart: string, token: string): string {
	const start = css.indexOf(blockStart);
	expect(start).toBeGreaterThanOrEqual(0);
	const block = css.slice(start, css.indexOf("}", start));
	const match = new RegExp(`${token}:\\s*([^;]+);`).exec(block);
	return match?.[1]?.trim() ?? "";
}

function lightness(hsl: string): number {
	const parts = hsl.split(/\s+/);
	return Number(parts[2]?.replace("%", ""));
}

describe("admin dark theme contrast", () => {
	it("keeps dark surfaces dark and dark text tokens light", () => {
		const css = adminCss;
		const dark = "html.admin-theme.dark";
		for (const token of ["--background", "--secondary", "--destructive"]) {
			expect(lightness(tokenValue(css, dark, token))).toBeLessThan(50);
		}
		for (const token of [
			"--foreground",
			"--secondary-foreground",
			"--destructive-foreground",
		]) {
			expect(lightness(tokenValue(css, dark, token))).toBeGreaterThan(80);
		}
		// 深色主按钮为浅底深字，保证主色与主色前景相互对比
		// Dark primary buttons use light fills with dark text so the primary pair contrasts
		expect(lightness(tokenValue(css, dark, "--primary"))).toBeGreaterThan(80);
		expect(
			lightness(tokenValue(css, dark, "--primary-foreground")),
		).toBeLessThan(50);
	});

	it("renders explicit text colors for dialog and operation buttons in dark mode", async () => {
		const user = userEvent.setup();
		localStorage.setItem("vite-ui-theme", "dark");
		installAdminFetchMock(
			adminRoutes({
				services: () => [makeService({ id: "svc-example-000001" })],
			}),
		);
		renderAdmin("/admin/service");
		const row = await screen.findByTestId(
			"admin-service-row-svc-example-000001",
		);
		expect(document.documentElement.classList.contains("dark")).toBe(true);
		expect(document.documentElement.classList.contains("admin-theme")).toBe(
			true,
		);
		const editButton = within(row).getByTestId(
			"admin-service-edit-svc-example-000001",
		);
		expect(editButton.className).toContain("text-foreground");
		expect(editButton.className).toContain("dark:bg-secondary");
		const deleteButton = within(row).getByTestId(
			"admin-service-delete-svc-example-000001",
		);
		expect(deleteButton.className).toContain("bg-destructive");
		expect(deleteButton.className).toContain("text-white");

		await user.click(editButton);
		const dialog = await screen.findByRole("dialog");
		const closeButton = within(dialog)
			.getAllByRole("button", { name: "Close" })
			.find((button) => button.className.includes("bg-secondary"));
		if (!closeButton) throw new Error("expected a secondary close button");
		expect(closeButton.className).toContain("bg-secondary");
		expect(closeButton.className).toContain("text-secondary-foreground");
		const submitButton = within(dialog).getByRole("button", {
			name: "Submit",
		});
		expect(submitButton.className).toContain("bg-primary");
		expect(submitButton.className).toContain("text-primary-foreground");
	});
});
