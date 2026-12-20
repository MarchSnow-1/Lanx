// 管理后台 DDNS 页测试：列表展示、创建校验、编辑保留凭据与删除
// Admin DDNS page tests: list display, create validation, credential keeping on edit and deletion

import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import {
	isSelectableInterfaceAddress,
	isValidDdnsDomain,
	isValidWebhookUrl,
	splitDomains,
} from "@/admin/components/ddns-dialog";
import type { DdnsProfile, DdnsProfileInput } from "@/admin/types/admin";
import {
	adminRoutes,
	installAdminFetchMock,
	makeDdnsProfile,
	ok,
	renderAdmin,
} from "./admin-test-utils";

describe("admin DDNS helpers", () => {
	it("splits domains and validates domain and webhook address shapes", () => {
		expect(
			splitDomains("a.example.com, b.example.com\nc.example.com, "),
		).toEqual(["a.example.com", "b.example.com", "c.example.com"]);
		expect(isValidDdnsDomain("home.example.com")).toBe(true);
		expect(isValidDdnsDomain("bücher.example")).toBe(true);
		expect(isValidDdnsDomain("home.example.com.")).toBe(true);
		expect(isValidDdnsDomain("bad domain.example")).toBe(false);
		expect(isValidDdnsDomain("-bad.example")).toBe(false);
		expect(isValidDdnsDomain("bad-.example")).toBe(false);
		expect(isValidDdnsDomain("")).toBe(false);
		expect(
			isValidWebhookUrl(
				"https://ddns.example.com/update?hostname=#domain#&ip=#ip#",
			),
		).toBe(true);
		expect(isValidWebhookUrl("http://ddns.example.com/update")).toBe(true);
		expect(isValidWebhookUrl("ftp://example.com/update")).toBe(false);
		expect(isValidWebhookUrl("http://user:pass@example.com/update")).toBe(
			false,
		);
		expect(isValidWebhookUrl("https://example.com/up date")).toBe(false);
		expect(isSelectableInterfaceAddress("127.0.0.1", "ipv4")).toBe(false);
		expect(isSelectableInterfaceAddress("169.254.1.1", "ipv4")).toBe(false);
		expect(isSelectableInterfaceAddress("192.0.2.10", "ipv4")).toBe(true);
		expect(isSelectableInterfaceAddress("fe80::1", "ipv6")).toBe(false);
		expect(isSelectableInterfaceAddress("2001:db8::1%eth0", "ipv6")).toBe(true);
	});
});

describe("admin DDNS page", () => {
	it("renders DDNS profiles with provider, addresses, domains and retries", async () => {
		const profiles = [
			makeDdnsProfile(),
			makeDdnsProfile({
				id: "ddns-example-000002",
				name: "Example Webhook",
				provider: "webhook",
				enable_ipv4: false,
				enable_ipv6: true,
				max_retries: 5,
				domains: ["a.example.com", "b.example.com"],
			}),
		];
		installAdminFetchMock(adminRoutes({ ddnsProfiles: () => profiles }));
		renderAdmin("/admin/ddns");
		const row = await screen.findByTestId("admin-ddns-row-ddns-example-000001");
		expect(within(row).getByText("Example DDNS")).toBeInTheDocument();
		expect(
			within(row).getByText("DDNSForm.ProviderLabels.cloudflare"),
		).toBeInTheDocument();
		expect(within(row).getByText("home.example.com")).toBeInTheDocument();
		expect(within(row).getByText("3")).toBeInTheDocument();
		expect(within(row).getByText("Admin.Yes")).toBeInTheDocument();
		expect(within(row).getByText("Admin.No")).toBeInTheDocument();
		const second = screen.getByTestId("admin-ddns-row-ddns-example-000002");
		expect(within(second).getByText("Example Webhook")).toBeInTheDocument();
		expect(
			within(second).getByText("a.example.com, b.example.com"),
		).toBeInTheDocument();
		expect(within(second).getByText("5")).toBeInTheDocument();
	});

	it("validates the create form and creates a DDNS profile with a JSON body", async () => {
		const user = userEvent.setup();
		let profiles: DdnsProfile[] = [];
		const bodies: DdnsProfileInput[] = [];
		const { requests } = installAdminFetchMock(
			adminRoutes({
				ddnsProfiles: () => profiles,
				onSaveDdnsProfile: (input) => {
					bodies.push(input);
					const created: DdnsProfile = {
						...input,
						id: input.id ?? "ddns-example-new001",
						access_secret: "",
						webhook_url: "",
						webhook_request_body: "",
						webhook_headers: "",
					};
					profiles = [...profiles, created];
					return ok({ ok: true, profile: created });
				},
			}),
		);
		renderAdmin("/admin/ddns");
		await screen.findByTestId("admin-ddns-table");
		await user.click(screen.getByTestId("admin-ddns-create"));
		const dialog = await screen.findByRole("dialog");
		expect(within(dialog).queryByLabelText("Webhook URL")).toBeNull();
		expect(within(dialog).queryByLabelText("Credential 2")).toBeNull();

		await user.click(within(dialog).getByRole("button", { name: "Save" }));
		expect(
			await within(dialog).findByText("Admin.NameRequired"),
		).toBeInTheDocument();
		expect(
			requests.some(
				(request) =>
					request.url === "/api/v1/admin/ddns" && request.method === "POST",
			),
		).toBe(false);

		await user.type(within(dialog).getByLabelText("Name"), "Example DDNS");
		await user.type(
			within(dialog).getByLabelText("API Token"),
			"example-token",
		);
		const retriesInput = within(dialog).getByLabelText("MaximumRetryAttempts");
		await user.clear(retriesInput);
		await user.type(retriesInput, "0");
		await user.click(within(dialog).getByRole("button", { name: "Save" }));
		expect(
			await within(dialog).findByText("Admin.InvalidMaxRetries"),
		).toBeInTheDocument();

		const domainsInput = within(dialog).getByLabelText("Domains");
		await user.type(domainsInput, "bad domain");
		await user.click(within(dialog).getByRole("button", { name: "Save" }));
		expect(
			await within(dialog).findByText("Admin.InvalidDomains"),
		).toBeInTheDocument();
		expect(bodies).toHaveLength(0);

		await user.clear(domainsInput);
		await user.type(domainsInput, "home.example.com, example.com");
		await user.clear(retriesInput);
		await user.type(retriesInput, "3");
		expect(
			within(dialog).getByRole("checkbox", { name: "Enable IPv4" }),
		).toBeChecked();
		await user.click(within(dialog).getByRole("button", { name: "Save" }));
		await waitFor(() =>
			expect(bodies).toEqual([
				{
					name: "Example DDNS",
					provider: "cloudflare",
					enable_ipv4: true,
					enable_ipv6: false,
					max_retries: 3,
					domains: ["home.example.com", "example.com"],
					access_id: "",
					access_secret: "example-token",
					webhook_url: "",
					webhook_method: 1,
					webhook_request_type: 1,
					webhook_request_body: "",
					webhook_headers: "",
					ipv4_source: "egress",
					ipv4_interface: "",
					ipv4_match: "",
					ipv6_source: "egress",
					ipv6_interface: "",
					ipv6_match: "",
					notify_success_group_id: "",
					notify_failure_group_id: "",
				},
			]),
		);
		expect(
			await screen.findByTestId("admin-ddns-row-ddns-example-new001"),
		).toBeInTheDocument();
		const request = requests.find(
			(item) => item.url === "/api/v1/admin/ddns" && item.method === "POST",
		);
		expect(request?.headers["content-type"]).toBe("application/json");
		expect(JSON.parse(request?.body ?? "null")).toEqual(bodies[0]);
	});

	it("edits a webhook profile, validates templates and keeps empty credentials", async () => {
		const user = userEvent.setup();
		const profile = makeDdnsProfile({
			id: "ddns-example-000001",
			name: "Example Webhook",
			provider: "webhook",
			enable_ipv4: true,
			enable_ipv6: false,
			max_retries: 4,
			domains: ["home.example.com"],
			access_id: "example-id",
			access_secret: "",
			webhook_url: "",
			webhook_method: 2,
			webhook_request_type: 1,
			webhook_request_body: "",
			webhook_headers: "",
		});
		const bodies: DdnsProfileInput[] = [];
		const { requests } = installAdminFetchMock(
			adminRoutes({
				ddnsProfiles: () => [profile],
				onSaveDdnsProfile: (input) => {
					bodies.push(input);
					return ok({ ok: true, profile: { ...profile, ...input } });
				},
			}),
		);
		renderAdmin("/admin/ddns");
		await screen.findByTestId("admin-ddns-row-ddns-example-000001");
		await user.click(screen.getByTestId("admin-ddns-edit-ddns-example-000001"));
		const dialog = await screen.findByRole("dialog");
		const accessIdInput = within(dialog).getByLabelText(
			"DDNSForm.WebhookAccessIdLabel",
		);
		expect(accessIdInput).toHaveValue("example-id");
		const secretInput = within(dialog).getByLabelText(
			"DDNSForm.WebhookAccessSecretLabel",
		);
		expect(secretInput).toHaveValue("");
		expect(secretInput).toHaveAttribute("placeholder", "********");
		await user.click(secretInput);
		expect(secretInput).toHaveAttribute("placeholder", "");
		expect(
			within(dialog).getByTestId("admin-ddns-webhook-method"),
		).toHaveTextContent("POST");
		expect(
			within(dialog).getByTestId("admin-ddns-webhook-request-type"),
		).toHaveTextContent("JSON");

		const urlInput = within(dialog).getByLabelText("Webhook URL");
		await user.type(urlInput, "ftp://example.com/update");
		const headersInput = within(dialog).getByLabelText("Webhook RequestHeader");
		await user.type(headersInput, "not json");
		await user.click(within(dialog).getByRole("button", { name: "Save" }));
		expect(
			await within(dialog).findByText("Admin.InvalidURL"),
		).toBeInTheDocument();
		expect(
			within(dialog).getByText("Admin.InvalidWebhookJSON"),
		).toBeInTheDocument();
		expect(bodies).toHaveLength(0);

		await user.clear(urlInput);
		await user.type(
			urlInput,
			"https://ddns.example.com/update?hostname=#domain#&ip=#ip#",
		);
		await user.clear(headersInput);
		const bodyInput = within(dialog).getByLabelText("Webhook RequestBody");
		fireEvent.change(bodyInput, { target: { value: '{"ip":"#ip#"}' } });
		await user.type(secretInput, "example-new-secret");
		await user.click(within(dialog).getByRole("button", { name: "Save" }));
		await waitFor(() =>
			expect(bodies).toEqual([
				expect.objectContaining({
					id: "ddns-example-000001",
					name: "Example Webhook",
					provider: "webhook",
					enable_ipv4: true,
					enable_ipv6: false,
					max_retries: 4,
					domains: ["home.example.com"],
					access_id: "example-id",
					access_secret: "example-new-secret",
					webhook_url:
						"https://ddns.example.com/update?hostname=#domain#&ip=#ip#",
					webhook_method: 2,
					webhook_request_type: 1,
					webhook_request_body: '{"ip":"#ip#"}',
					webhook_headers: "",
					ipv4_match: "",
					ipv6_match: "",
					notify_success_group_id: "",
					notify_failure_group_id: "",
				}),
			]),
		);
		expect(
			requests.some(
				(item) => item.url === "/api/v1/admin/ddns" && item.method === "POST",
			),
		).toBe(true);
	});

	it("shows provider specific credential fields and deletes single and bulk rows", async () => {
		const user = userEvent.setup();
		let profiles = [
			makeDdnsProfile(),
			makeDdnsProfile({
				id: "ddns-example-000002",
				name: "Example Webhook",
				provider: "webhook",
			}),
		];
		const deleteBodies: string[][] = [];
		installAdminFetchMock(
			adminRoutes({
				ddnsProfiles: () => profiles,
				onDeleteDdnsProfiles: (ids) => {
					deleteBodies.push(ids);
					profiles = profiles.filter((profile) => !ids.includes(profile.id));
					return ok({ ok: true, deleted: ids.length });
				},
			}),
		);
		renderAdmin("/admin/ddns");
		await screen.findByTestId("admin-ddns-row-ddns-example-000001");
		await user.click(screen.getByTestId("admin-ddns-edit-ddns-example-000001"));
		const dialog = await screen.findByRole("dialog");
		expect(within(dialog).queryByLabelText("SecretId")).toBeNull();
		expect(within(dialog).getByLabelText("API Token")).toBeInTheDocument();
		expect(within(dialog).queryByLabelText("Webhook URL")).toBeNull();
		await user.click(within(dialog).getByTestId("admin-ddns-close"));
		await waitFor(() =>
			expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
		);

		await user.click(
			screen.getByTestId("admin-ddns-delete-ddns-example-000001"),
		);
		let confirm = await screen.findByRole("alertdialog");
		await user.click(within(confirm).getByTestId("admin-ddns-delete-confirm"));
		await waitFor(() =>
			expect(
				screen.queryByTestId("admin-ddns-row-ddns-example-000001"),
			).not.toBeInTheDocument(),
		);
		expect(deleteBodies).toEqual([["ddns-example-000001"]]);

		const secondRow = screen.getByTestId("admin-ddns-row-ddns-example-000002");
		await user.click(
			within(secondRow).getByRole("checkbox", { name: "Admin.SelectRow" }),
		);
		await user.click(screen.getByTestId("admin-ddns-bulk-delete"));
		confirm = await screen.findByRole("alertdialog");
		await user.click(within(confirm).getByTestId("admin-ddns-delete-confirm"));
		await waitFor(() =>
			expect(
				screen.queryByTestId("admin-ddns-row-ddns-example-000002"),
			).not.toBeInTheDocument(),
		);
		expect(deleteBodies).toEqual([
			["ddns-example-000001"],
			["ddns-example-000002"],
		]);
	});

	it("saves interface IP match rules from the edit dialog", async () => {
		const user = userEvent.setup();
		const profile = makeDdnsProfile({
			id: "ddns-example-000001",
			provider: "cloudflare",
			enable_ipv4: true,
			enable_ipv6: true,
			ipv4_source: "interface",
			ipv4_interface: "eth0",
			ipv4_match: "@2",
			ipv6_source: "interface",
			ipv6_interface: "eth0",
			ipv6_match: "^2001:db8::2$",
		});
		const bodies: DdnsProfileInput[] = [];
		installAdminFetchMock(
			adminRoutes({
				ddnsProfiles: () => [profile],
				onSaveDdnsProfile: (input) => {
					bodies.push(input);
					return ok({ ok: true, profile: { ...profile, ...input } });
				},
			}),
		);
		renderAdmin("/admin/ddns");
		await screen.findByTestId("admin-ddns-row-ddns-example-000001");
		await user.click(screen.getByTestId("admin-ddns-edit-ddns-example-000001"));
		const dialog = await screen.findByRole("dialog");
		const ipv4Match = within(dialog).getByTestId("admin-ddns-ipv4-match");
		const ipv6Match = within(dialog).getByTestId("admin-ddns-ipv6-match");
		expect(ipv4Match).toHaveValue("@2");
		expect(ipv6Match).toHaveValue("^2001:db8::2$");
		await user.clear(ipv6Match);
		await user.type(ipv6Match, "@3");
		await user.click(within(dialog).getByRole("button", { name: "Save" }));
		await waitFor(() => expect(bodies).toHaveLength(1));
		expect(bodies[0]).toMatchObject({
			id: "ddns-example-000001",
			ipv4_source: "interface",
			ipv4_interface: "eth0",
			ipv4_match: "@2",
			ipv6_source: "interface",
			ipv6_interface: "eth0",
			ipv6_match: "@3",
		});
	});
});
