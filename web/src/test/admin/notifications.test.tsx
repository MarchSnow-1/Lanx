// 通知管理页测试：外置启用开关与可视化 AND/OR 告警规则构建器
// Notification page tests: table-level enable switches and visual AND/OR alert rule builder

import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import {
	adminRoutes,
	installAdminFetchMock,
	ok,
	renderAdmin,
} from "./admin-test-utils";

describe("admin notification page", () => {
	it("toggles channel enabled state directly from the table switch", async () => {
		const savedPayloads: unknown[] = [];
		const base = adminRoutes({});
		installAdminFetchMock((req) => {
			if (
				req.url === "/api/v1/admin/notifications/channels" &&
				req.method === "GET"
			) {
				return ok({
					ok: true,
					channels: [
						{
							id: "ch-1",
							name: "Example Bark",
							kind: "bark",
							enabled: true,
							config: {
								url: "https://example.com",
								device_key: "example-key",
							},
						},
					],
				});
			}
			if (
				req.url === "/api/v1/admin/notifications/groups" &&
				req.method === "GET"
			) {
				return ok({ ok: true, groups: [] });
			}
			if (
				req.url === "/api/v1/admin/notifications/rules" &&
				req.method === "GET"
			) {
				return ok({ ok: true, rules: [] });
			}
			if (
				req.url === "/api/v1/admin/notifications/channels" &&
				req.method === "POST"
			) {
				savedPayloads.push(JSON.parse(req.body ?? "{}"));
				return ok({ ok: true });
			}
			return base(req);
		});

		renderAdmin("/admin/notification");

		const toggle = await screen.findByTestId("channel-enable-ch-1");
		expect(toggle).toHaveAttribute("aria-checked", "true");
		fireEvent.click(toggle);

		await waitFor(() => {
			expect(savedPayloads).toHaveLength(1);
		});
		expect(savedPayloads[0]).toMatchObject({
			id: "ch-1",
			enabled: false,
		});
	});

	it("toggles alert rule enabled state from table and saves composite rule from visual builder", async () => {
		const savedRules: unknown[] = [];
		const base = adminRoutes({});
		installAdminFetchMock((req) => {
			if (
				req.url === "/api/v1/admin/notifications/channels" &&
				req.method === "GET"
			) {
				return ok({ ok: true, channels: [] });
			}
			if (
				req.url === "/api/v1/admin/notifications/groups" &&
				req.method === "GET"
			) {
				return ok({
					ok: true,
					groups: [{ id: "grp-1", name: "Default Group", channel_ids: [] }],
				});
			}
			if (
				req.url === "/api/v1/admin/notifications/rules" &&
				req.method === "GET"
			) {
				return ok({
					ok: true,
					rules: [
						{
							id: "rule-1",
							name: "Legacy SLA Rule",
							enabled: true,
							rule_type: "agent_sla",
							params: { window_days: 7, threshold: 99 },
							scope_groups: [],
							scope_agents: [],
							scope_services: [],
							notification_group_id: "grp-1",
							cooldown_seconds: 300,
							notify_recovery: true,
						},
					],
				});
			}
			if (
				req.url === "/api/v1/admin/notifications/rules" &&
				req.method === "POST"
			) {
				savedRules.push(JSON.parse(req.body ?? "{}"));
				return ok({ ok: true });
			}
			return base(req);
		});

		renderAdmin("/admin/alert-rule");

		const row = await screen.findByTestId("rule-row-rule-1");
		expect(row).toHaveTextContent("Admin.RuleTypeAgentSla: 99% (7d)");

		const ruleToggle = screen.getByTestId("rule-enable-rule-1");
		fireEvent.click(ruleToggle);
		await waitFor(() => {
			expect(savedRules).toHaveLength(1);
		});
		expect(savedRules[0]).toMatchObject({ id: "rule-1", enabled: false });

		fireEvent.click(screen.getByTestId("add-alert-rule-btn"));
		fireEvent.change(screen.getByTestId("rule-name-input"), {
			target: { value: "Composite Rule" },
		});
		fireEvent.click(screen.getByTestId("add-condition-btn"));
		expect(screen.getByTestId("rule-condition-row-0")).toBeInTheDocument();
		expect(screen.getByTestId("rule-condition-row-1")).toBeInTheDocument();

		fireEvent.click(screen.getByTestId("save-rule-btn"));
		await waitFor(() => {
			expect(savedRules).toHaveLength(2);
		});
		expect(savedRules[1]).toMatchObject({
			name: "Composite Rule",
			enabled: true,
			rule_type: "composite",
			params: {
				logic: "and",
				conditions: [
					{ rule_type: "agent_offline", params: {} },
					{ rule_type: "agent_offline", params: {} },
				],
			},
		});
	});

	it("copies notification channels and groups with a (copy) suffix", async () => {
		const savedChannels: unknown[] = [];
		const savedGroups: unknown[] = [];
		const base = adminRoutes({});
		installAdminFetchMock((req) => {
			if (
				req.url === "/api/v1/admin/notifications/channels" &&
				req.method === "GET"
			) {
				return ok({
					ok: true,
					channels: [
						{
							id: "ch-1",
							name: "Example Bark",
							kind: "bark",
							enabled: true,
							config: {
								url: "https://example.com",
								device_key: "example-key",
							},
						},
					],
				});
			}
			if (
				req.url === "/api/v1/admin/notifications/groups" &&
				req.method === "GET"
			) {
				return ok({
					ok: true,
					groups: [
						{
							id: "grp-1",
							name: "Alert Group",
							channel_ids: ["ch-1"],
						},
					],
				});
			}
			if (
				req.url === "/api/v1/admin/notifications/rules" &&
				req.method === "GET"
			) {
				return ok({ ok: true, rules: [] });
			}
			if (
				req.url === "/api/v1/admin/notifications/channels" &&
				req.method === "POST"
			) {
				savedChannels.push(JSON.parse(req.body ?? "{}"));
				return ok({ ok: true });
			}
			if (
				req.url === "/api/v1/admin/notifications/groups" &&
				req.method === "POST"
			) {
				savedGroups.push(JSON.parse(req.body ?? "{}"));
				return ok({ ok: true });
			}
			return base(req);
		});

		renderAdmin("/admin/notification");
		fireEvent.click(await screen.findByTestId("copy-channel-ch-1"));
		await waitFor(() => expect(savedChannels).toHaveLength(1));
		expect(savedChannels[0]).toEqual({
			name: "Example Bark (copy)",
			kind: "bark",
			enabled: true,
			config: {
				url: "https://example.com",
				device_key: "example-key",
			},
		});

		fireEvent.mouseDown(screen.getByTestId("notif-tab-groups"));
		fireEvent.click(await screen.findByTestId("copy-notif-group-grp-1"));
		await waitFor(() => expect(savedGroups).toHaveLength(1));
		expect(savedGroups[0]).toEqual({
			name: "Alert Group (copy)",
			channel_ids: ["ch-1"],
		});
	});
});
