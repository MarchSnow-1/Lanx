// 管理后台服务监控页测试：列表展示、创建校验、编辑与删除
// Admin service monitoring page tests: list display, create validation, edit and delete

import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { serviceTargetTextKeys } from "@/admin/components/service-dialog";
import type { AdminService, ServiceInput } from "@/admin/types/admin";
import {
	adminRoutes,
	installAdminFetchMock,
	makeAgent,
	makeGroup,
	makeService,
	ok,
	renderAdmin,
} from "./admin-test-utils";

describe("admin services", () => {
	it("renders service targets with kind, interval, timeout and enabled state", async () => {
		const services = [
			makeService(),
			makeService({
				id: "svc-example-000002",
				name: "Example TCP Monitor",
				kind: "tcp",
				target: "example.com:443",
				interval_seconds: 30,
				timeout_ms: 1000,
				enabled: false,
			}),
		];
		installAdminFetchMock(adminRoutes({ services: () => services }));
		renderAdmin("/admin/service");
		const row = await screen.findByTestId(
			"admin-service-row-svc-example-000001",
		);
		expect(within(row).getByText("Example HTTP Monitor")).toBeInTheDocument();
		expect(within(row).getByText("https://example.com")).toBeInTheDocument();
		expect(within(row).getByText("HTTPS")).toBeInTheDocument();
		expect(within(row).getByText("60")).toBeInTheDocument();
		expect(within(row).getByText("3000")).toBeInTheDocument();
		expect(within(row).getByText("Admin.Yes")).toBeInTheDocument();
		const second = screen.getByTestId("admin-service-row-svc-example-000002");
		expect(within(second).getByText("TCP")).toBeInTheDocument();
		expect(within(second).getByText("Admin.No")).toBeInTheDocument();
	});

	it("validates the create form and creates a service with a JSON request body", async () => {
		const user = userEvent.setup();
		let services: AdminService[] = [];
		const bodies: ServiceInput[] = [];
		const { requests } = installAdminFetchMock(
			adminRoutes({
				services: () => services,
				onSaveService: (input) => {
					bodies.push(input);
					const created: AdminService = {
						id: input.id ?? "svc-example-new001",
						name: input.name,
						kind: input.kind,
						target: input.target,
						interval_seconds: input.interval_seconds ?? 60,
						timeout_ms: input.timeout_ms ?? 3000,
						enabled: input.enabled ?? true,
						groups: input.groups,
						agents: input.agents,
					};
					services = [...services, created];
					return ok({ ok: true, revision: 2, service: created });
				},
			}),
		);
		renderAdmin("/admin/service");
		await screen.findByTestId("admin-services-table");
		await user.click(screen.getByTestId("admin-service-create"));
		const dialog = await screen.findByRole("dialog");

		await user.click(within(dialog).getByRole("button", { name: "Submit" }));
		expect(
			await within(dialog).findByText("Admin.NameRequired"),
		).toBeInTheDocument();
		expect(
			within(dialog).getByText("Admin.TargetRequired"),
		).toBeInTheDocument();
		expect(
			requests.some(
				(request) =>
					request.url === "/api/v1/admin/services" && request.method === "POST",
			),
		).toBe(false);

		await user.type(
			within(dialog).getByLabelText("Name"),
			"Example HTTP Monitor",
		);
		await user.type(
			within(dialog).getByLabelText("Target"),
			"https://example.com",
		);
		await user.click(within(dialog).getByRole("button", { name: "Submit" }));
		expect(
			await within(dialog).findByText("Admin.InvalidTarget"),
		).toBeInTheDocument();
		expect(bodies).toHaveLength(0);
		const targetInput = within(dialog).getByLabelText("Target");
		await user.clear(targetInput);
		await user.type(targetInput, "http://example.com");
		const intervalInput = within(dialog).getByLabelText("Interval (s)");
		await user.clear(intervalInput);
		await user.type(intervalInput, "1");
		const timeoutInput = within(dialog).getByLabelText("Admin.TimeoutMs");
		await user.clear(timeoutInput);
		await user.type(timeoutInput, "100");
		await user.click(within(dialog).getByRole("button", { name: "Submit" }));
		expect(
			await within(dialog).findByText("Admin.InvalidInterval"),
		).toBeInTheDocument();
		expect(
			within(dialog).getByText("Admin.InvalidTimeout"),
		).toBeInTheDocument();
		expect(bodies).toHaveLength(0);

		await user.clear(intervalInput);
		await user.type(intervalInput, "30");
		await user.clear(timeoutInput);
		await user.type(timeoutInput, "1500");
		await user.click(within(dialog).getByRole("button", { name: "Submit" }));

		await waitFor(() =>
			expect(bodies).toEqual([
				{
					name: "Example HTTP Monitor",
					kind: "http",
					target: "http://example.com",
					interval_seconds: 30,
					timeout_ms: 1500,
					enabled: true,
					groups: [],
					agents: [],
				},
			]),
		);
		expect(
			await screen.findByTestId("admin-service-row-svc-example-new001"),
		).toBeInTheDocument();
		const request = requests.find(
			(item) => item.url === "/api/v1/admin/services" && item.method === "POST",
		);
		expect(request?.headers["content-type"]).toBe("application/json");
		expect(JSON.parse(request?.body ?? "null")).toEqual(bodies[0]);
	});

	it("edits an existing service with its id", async () => {
		const user = userEvent.setup();
		let services = [makeService()];
		const bodies: ServiceInput[] = [];
		installAdminFetchMock(
			adminRoutes({
				services: () => services,
				onSaveService: (input) => {
					bodies.push(input);
					services = services.map((service) =>
						service.id === input.id ? { ...service, ...input } : service,
					);
					return ok({
						ok: true,
						revision: 3,
						service: { ...services[0], ...input },
					});
				},
			}),
		);
		renderAdmin("/admin/service");
		await screen.findByTestId("admin-service-row-svc-example-000001");
		await user.click(
			screen.getByTestId("admin-service-edit-svc-example-000001"),
		);
		const dialog = await screen.findByRole("dialog");
		expect(
			(within(dialog).getByLabelText("Name") as HTMLInputElement).value,
		).toBe("Example HTTP Monitor");
		const nameInput = within(dialog).getByLabelText("Name");
		await user.clear(nameInput);
		await user.type(nameInput, "Example Edited Monitor");
		await user.click(within(dialog).getByRole("button", { name: "Submit" }));
		await waitFor(() =>
			expect(bodies).toEqual([
				{
					id: "svc-example-000001",
					name: "Example Edited Monitor",
					kind: "https",
					target: "https://example.com",
					interval_seconds: 60,
					timeout_ms: 3000,
					enabled: true,
					groups: [],
					agents: [],
				},
			]),
		);
		await waitFor(() =>
			expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
		);
	});

	it("deletes a service after confirmation", async () => {
		const user = userEvent.setup();
		let services = [
			makeService(),
			makeService({ id: "svc-example-000002", name: "Example TCP Monitor" }),
		];
		const { requests } = installAdminFetchMock(
			adminRoutes({
				services: () => services,
				onDeleteService: (serviceId) => {
					services = services.filter((service) => service.id !== serviceId);
					return ok({ ok: true, revision: 4 });
				},
			}),
		);
		renderAdmin("/admin/service");
		await screen.findByTestId("admin-service-row-svc-example-000001");
		await user.click(
			screen.getByTestId("admin-service-delete-svc-example-000001"),
		);
		const confirm = await screen.findByRole("alertdialog");
		await user.click(
			within(confirm).getByTestId("admin-service-delete-confirm"),
		);
		await waitFor(() =>
			expect(
				screen.queryByTestId("admin-service-row-svc-example-000001"),
			).not.toBeInTheDocument(),
		);
		expect(
			screen.getByTestId("admin-service-row-svc-example-000002"),
		).toBeInTheDocument();
		const request = requests.find(
			(item) =>
				item.url === "/api/v1/admin/services/svc-example-000001/delete" &&
				item.method === "POST",
		);
		expect(request?.headers["content-type"]).toBe("application/json");
		expect(JSON.parse(request?.body ?? "null")).toEqual({});
	});

	it("switches the target placeholder and hint with the selected kind", async () => {
		const user = userEvent.setup();
		installAdminFetchMock(adminRoutes({}));
		renderAdmin("/admin/service");
		await screen.findByTestId("admin-services-table");
		await user.click(screen.getByTestId("admin-service-create"));
		const dialog = await screen.findByRole("dialog");
		const targetInput = within(dialog).getByLabelText("Target");
		expect(targetInput).toHaveAttribute(
			"placeholder",
			"Admin.PlaceholderTargetHttp",
		);
		expect(
			within(dialog).getByLabelText("Admin.ServiceTargetHintHttp"),
		).toBeInTheDocument();
		expect(serviceTargetTextKeys("https")).toEqual({
			hint: "Admin.ServiceTargetHintHttps",
			placeholder: "Admin.PlaceholderTargetHttps",
		});
		expect(serviceTargetTextKeys("tcp")).toEqual({
			hint: "Admin.ServiceTargetHintTcp",
			placeholder: "Admin.PlaceholderTargetTcp",
		});
		expect(serviceTargetTextKeys("icmp")).toEqual({
			hint: "Admin.ServiceTargetHintIcmp",
			placeholder: "Admin.PlaceholderTargetIcmp",
		});
	});

	it("sends the selected group and agent coverage", async () => {
		const user = userEvent.setup();
		const bodies: ServiceInput[] = [];
		installAdminFetchMock(
			adminRoutes({
				groups: () => [makeGroup({ name: "example-group" })],
				agents: () => [makeAgent({ agent_id: "example-agent-01" })],
				onSaveService: (input) => {
					bodies.push(input);
					return ok({
						ok: true,
						revision: 2,
						service: { ...input, id: input.id ?? "svc-example-new002" },
					});
				},
			}),
		);
		renderAdmin("/admin/service");
		await screen.findByTestId("admin-services-table");
		await user.click(screen.getByTestId("admin-service-create"));
		const dialog = await screen.findByRole("dialog");
		await waitFor(() =>
			expect(within(dialog).getByTestId("admin-service-groups")).toBeEnabled(),
		);
		await user.type(within(dialog).getByLabelText("Name"), "Example Covered");
		await user.type(
			within(dialog).getByLabelText("Target"),
			"http://example.com",
		);
		await user.click(within(dialog).getByTestId("admin-service-groups"));
		await user.click(
			await screen.findByTestId("admin-service-groups-option-example-group"),
		);
		await user.click(within(dialog).getByTestId("admin-service-agents"));
		await user.click(
			await screen.findByTestId("admin-service-agents-option-example-agent-01"),
		);
		await user.click(within(dialog).getByRole("button", { name: "Submit" }));
		await waitFor(() =>
			expect(bodies).toEqual([
				expect.objectContaining({
					groups: ["example-group"],
					agents: ["example-agent-01"],
				}),
			]),
		);
	});

	it("loads the existing coverage when editing a service", async () => {
		const user = userEvent.setup();
		const bodies: ServiceInput[] = [];
		installAdminFetchMock(
			adminRoutes({
				services: () => [
					makeService({
						groups: ["example-group"],
						agents: ["example-agent-01"],
					}),
				],
				groups: () => [makeGroup({ name: "example-group" })],
				agents: () => [makeAgent({ agent_id: "example-agent-01" })],
				onSaveService: (input) => {
					bodies.push(input);
					return ok({ ok: true, revision: 3, service: input });
				},
			}),
		);
		renderAdmin("/admin/service");
		await screen.findByTestId("admin-service-row-svc-example-000001");
		await user.click(
			screen.getByTestId("admin-service-edit-svc-example-000001"),
		);
		const dialog = await screen.findByRole("dialog");
		await waitFor(() =>
			expect(
				within(dialog).getByTestId("admin-service-groups"),
			).toHaveTextContent("example-group"),
		);
		expect(
			within(dialog).getByTestId("admin-service-agents"),
		).toHaveTextContent("example-agent-01");
		await user.click(within(dialog).getByRole("button", { name: "Submit" }));
		await waitFor(() =>
			expect(bodies).toEqual([
				expect.objectContaining({
					groups: ["example-group"],
					agents: ["example-agent-01"],
				}),
			]),
		);
	});
});
