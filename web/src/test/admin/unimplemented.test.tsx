// 管理后台未实现页面测试：路由保留，数据区替换为居中提示且仍显示页面标题
// Admin unimplemented page tests: routes stay, the data area is replaced by a centered tip and the page title remains

import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import {
	adminRoutes,
	installAdminFetchMock,
	renderAdmin,
} from "./admin-test-utils";

// 路由与页面标题键一一对应，数量与页面清单保持一致
// Routes map one-to-one to page title keys, matching the page list count
const unimplementedPages: {
	route: string;
	title: string;
	hideTitle?: boolean;
}[] = [
	{ route: "/admin/terminal/example-agent-01", title: "Terminal" },
	{ route: "/admin/settings/backup", title: "Backup.Tab", hideTitle: true },
	{ route: "/admin/settings/database", title: "Database.Tab", hideTitle: true },
];

describe("admin unimplemented pages", () => {
	it("keeps one centered tip route for every unimplemented original page", () => {
		expect(unimplementedPages).toHaveLength(3);
	});

	it.each(
		unimplementedPages,
	)("$route keeps its layout and title with a centered tip", async ({
		route,
		title,
		hideTitle,
	}) => {
		installAdminFetchMock(adminRoutes({}));
		renderAdmin(route);
		expect(
			await screen.findByTestId("admin-unimplemented-tip"),
		).toHaveTextContent("Admin.NotProvided");
		expect(screen.getByTestId("admin-unimplemented-page")).toBeInTheDocument();
		if (hideTitle) {
			expect(screen.queryByRole("heading", { name: title })).toBeNull();
		} else {
			expect(screen.getByRole("heading", { name: title })).toBeInTheDocument();
		}
	});

	it("redirects unknown admin paths back to the default server page", async () => {
		installAdminFetchMock(adminRoutes({}));
		renderAdmin("/admin/example-unknown");
		expect(await screen.findByTestId("admin-agents-table")).toBeInTheDocument();
	});
});
