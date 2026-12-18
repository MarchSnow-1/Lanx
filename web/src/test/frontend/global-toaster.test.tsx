// 前台全局 Toaster 测试，校验管理端路由不渲染、登录页与其他前台路由正常渲染
//
// Dashboard global Toaster tests verifying admin routes stay empty while the login page and other dashboard routes still render it

import { render, waitFor } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it } from "vitest";
import { GlobalToaster } from "@/components/GlobalToaster";

function renderAt(path: string) {
	return render(
		<MemoryRouter initialEntries={[path]}>
			<GlobalToaster />
		</MemoryRouter>,
	);
}

describe("前台全局 Toaster", () => {
	it.each([
		"/admin",
		"/admin/",
		"/admin/service?x=1",
		"/admin/profile",
	])("管理端路由 %s 不渲染全局 Toaster", (path) => {
		renderAt(path);
		expect(
			document.querySelector('section[aria-label^="Notifications"]'),
		).toBeNull();
	});

	it.each([
		"/",
		"/login",
		"/network",
		"/server/example-agent-01",
	])("前台路由 %s 正常渲染全局 Toaster", async (path) => {
		renderAt(path);
		await waitFor(() => {
			expect(
				document.querySelector('section[aria-label^="Notifications"]'),
			).not.toBeNull();
		});
	});
});
