// 管理后台分组页测试：列表、创建、编辑改名与删除分组
// Admin group page tests: list, create, rename on edit and delete groups

import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { AdminGroup, AdminGroupInput } from "@/admin/types/admin";
import {
	adminRoutes,
	installAdminFetchMock,
	makeAgent,
	makeGroup,
	ok,
	renderAdmin,
} from "./admin-test-utils";

const firstAgent = makeAgent({
	agent_id: "example-agent-01",
	display_name: "Example Edge 01",
});
const secondAgent = makeAgent({
	agent_id: "example-agent-02",
	display_name: "Example Edge 02",
});

describe("admin server groups", () => {
	it("renders group names and member agent ids", async () => {
		installAdminFetchMock(
			adminRoutes({
				groups: () => [
					makeGroup({
						name: "example-group",
						agents: ["example-agent-01", "example-agent-02"],
					}),
				],
				agents: () => [firstAgent, secondAgent],
			}),
		);
		renderAdmin("/admin/server-group");
		expect(
			await screen.findByRole("heading", { name: "ServerGroup" }),
		).toBeInTheDocument();
		const row = await screen.findByTestId("admin-group-row-example-group");
		expect(within(row).getByText("example-group")).toBeInTheDocument();
		expect(
			within(row).getByText("example-agent-01, example-agent-02"),
		).toBeInTheDocument();
		expect(
			screen.queryByTestId("admin-unimplemented-tip"),
		).not.toBeInTheDocument();
	});

	it("creates a group with selected agents", async () => {
		const user = userEvent.setup();
		let groups: AdminGroup[] = [
			makeGroup({ name: "existing-group", agents: [] }),
		];
		const bodies: AdminGroupInput[] = [];
		installAdminFetchMock(
			adminRoutes({
				groups: () => groups,
				agents: () => [firstAgent, secondAgent],
				onSaveGroup: (input) => {
					bodies.push(input);
					groups = [
						{
							name: input.name,
							agents: input.agents,
							count: input.agents.length,
						},
					];
					return ok({ ok: true, groups });
				},
			}),
		);
		renderAdmin("/admin/server-group");
		// 列表行出现时说明分组与机器两个列表都已加载完成
		// The row appears only after both the group and agent lists finish loading
		await screen.findByTestId("admin-group-row-existing-group");
		await user.click(screen.getByTestId("admin-group-create"));
		const dialog = await screen.findByRole("dialog");
		await user.type(
			within(dialog).getByTestId("admin-group-name"),
			"example-group",
		);
		await user.click(within(dialog).getByTestId("admin-group-agents"));
		const list = await screen.findByTestId("admin-group-agents-list");
		expect(dialog).toContainElement(list);
		expect(list.closest("[data-radix-scroll-area-viewport]")).toBeNull();
		await user.click(
			await screen.findByTestId("admin-group-agents-option-example-agent-01"),
		);
		await user.click(within(dialog).getByRole("button", { name: "Confirm" }));
		await waitFor(() =>
			expect(bodies).toEqual([
				{ name: "example-group", agents: ["example-agent-01"] },
			]),
		);
		expect(
			await screen.findByTestId("admin-group-row-example-group"),
		).toBeInTheDocument();
	});

	it("rejects an empty or duplicate group name without sending a request", async () => {
		const user = userEvent.setup();
		const { requests } = installAdminFetchMock(
			adminRoutes({
				groups: () => [makeGroup({ name: "example-group", agents: [] })],
				agents: () => [firstAgent],
			}),
		);
		renderAdmin("/admin/server-group");
		await screen.findByTestId("admin-group-row-example-group");
		await user.click(screen.getByTestId("admin-group-create"));
		const dialog = await screen.findByRole("dialog");
		await user.click(within(dialog).getByRole("button", { name: "Confirm" }));
		expect(
			await within(dialog).findByText("Admin.GroupNameRequired"),
		).toBeInTheDocument();
		await user.type(
			within(dialog).getByTestId("admin-group-name"),
			"example-group",
		);
		await user.click(within(dialog).getByRole("button", { name: "Confirm" }));
		expect(
			await within(dialog).findByText("Admin.GroupNameExists"),
		).toBeInTheDocument();
		expect(
			requests.some(
				(request) =>
					request.url === "/api/v1/admin/groups" && request.method === "POST",
			),
		).toBe(false);
	});

	it("renames a group by creating the new name and deleting the old one", async () => {
		const user = userEvent.setup();
		let groups: AdminGroup[] = [
			makeGroup({ name: "example-group", agents: ["example-agent-01"] }),
		];
		const saved: AdminGroupInput[] = [];
		const deleted: string[] = [];
		installAdminFetchMock(
			adminRoutes({
				groups: () => groups,
				agents: () => [firstAgent, secondAgent],
				onSaveGroup: (input) => {
					saved.push(input);
					groups = [
						...groups.filter((group) => group.name !== input.name),
						{
							name: input.name,
							agents: input.agents,
							count: input.agents.length,
						},
					];
					return ok({ ok: true, groups });
				},
				onDeleteGroup: (name) => {
					deleted.push(name);
					groups = groups.filter((group) => group.name !== name);
					return ok({ ok: true, groups });
				},
			}),
		);
		renderAdmin("/admin/server-group");
		const row = await screen.findByTestId("admin-group-row-example-group");
		await user.click(within(row).getByTestId("admin-group-edit-example-group"));
		const dialog = await screen.findByRole("dialog");
		const nameInput = within(dialog).getByTestId("admin-group-name");
		await user.clear(nameInput);
		await user.type(nameInput, "example-renamed");
		await user.click(within(dialog).getByRole("button", { name: "Confirm" }));
		await waitFor(() =>
			expect(saved).toEqual([
				{ name: "example-renamed", agents: ["example-agent-01"] },
			]),
		);
		await waitFor(() => expect(deleted).toEqual(["example-group"]));
		expect(
			await screen.findByTestId("admin-group-row-example-renamed"),
		).toBeInTheDocument();
	});

	it("deletes a group after confirmation and refreshes the list", async () => {
		const user = userEvent.setup();
		let groups: AdminGroup[] = [
			makeGroup({ name: "example-group", agents: ["example-agent-01"] }),
		];
		const { requests } = installAdminFetchMock(
			adminRoutes({
				groups: () => groups,
				agents: () => [firstAgent],
				onDeleteGroup: (name) => {
					groups = groups.filter((group) => group.name !== name);
					return ok({ ok: true, groups });
				},
			}),
		);
		renderAdmin("/admin/server-group");
		const row = await screen.findByTestId("admin-group-row-example-group");
		await user.click(
			within(row).getByTestId("admin-group-delete-example-group"),
		);
		const confirm = await screen.findByRole("alertdialog");
		await user.click(within(confirm).getByTestId("admin-group-delete-confirm"));
		await waitFor(() =>
			expect(
				screen.queryByTestId("admin-group-row-example-group"),
			).not.toBeInTheDocument(),
		);
		const request = requests.find(
			(item) =>
				item.url === "/api/v1/admin/groups/delete" && item.method === "POST",
		);
		expect(JSON.parse(request?.body ?? "null")).toEqual({
			name: "example-group",
		});
	});
});
