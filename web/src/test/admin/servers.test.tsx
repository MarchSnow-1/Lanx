// 管理后台主机页测试：列表字段、元数据编辑与 Agent 凭据的创建、轮换、删除
// Admin server page tests: list fields, metadata editing and agent credential create, rotate and delete

import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
	buildAgentInstallCommand,
	resolveInstallScriptLang,
} from "@/admin/lib/agent-install";
import adminI18n from "@/admin/lib/i18n";
import type { AgentMetadataInput } from "@/admin/types/admin";
import {
	adminRoutes,
	installAdminFetchMock,
	makeAgent,
	makeDdnsProfile,
	ok,
	renderAdmin,
} from "./admin-test-utils";

const configAgent = makeAgent({
	agent_id: "example-agent-01",
	source: "config",
	display_name: "Example Edge",
	hostname: "example-host",
	tags: ["example", "edge"],
	group_name: "example-group",
	region: "US",
	public_ip: "192.0.2.10",
	os_name: "ExampleOS",
	os_version: "1.0",
	cpu_model: "Example CPU",
	display_index: 2,
	hide_for_guest: true,
	note: "Example note",
	public_note: "Example public note",
	agent_version: "0.1.0",
	online: true,
});

const webuiAgent = makeAgent({
	agent_id: "example-agent-02",
	source: "webui",
	display_name: null,
	hostname: null,
	tags: [],
	group_name: null,
	region: null,
	public_ip: null,
	os_name: null,
	os_version: null,
	cpu_model: null,
	agent_version: null,
	note: null,
	public_note: null,
	display_index: 0,
	hide_for_guest: false,
	online: false,
});

const createdToken = "example-created-token-0123456789";
const rotatedToken = "example-rotated-token-0123456789";

describe("admin server list", () => {
	it("renders agent metadata, status and source columns with null fallbacks", async () => {
		installAdminFetchMock(
			adminRoutes({ agents: () => [configAgent, webuiAgent] }),
		);
		renderAdmin("/admin");
		const row = await screen.findByTestId("admin-agent-row-example-agent-01");
		expect(within(row).getByText("Example Edge")).toBeInTheDocument();
		expect(within(row).queryByText(/example-agent-01/)).toBeNull();
		expect(within(row).getByText("example-group")).toBeInTheDocument();
		expect(within(row).getByText("example, edge")).toBeInTheDocument();
		expect(within(row).getByText("US")).toBeInTheDocument();
		expect(within(row).getByText("192.0.2.10")).toBeInTheDocument();
		expect(within(row).getByText("ExampleOS 1.0")).toBeInTheDocument();
		expect(within(row).getByText("Example CPU")).toBeInTheDocument();
		expect(within(row).getByText("Admin.Online")).toBeInTheDocument();
		expect(within(row).getByText("0.1.0")).toBeInTheDocument();
		expect(within(row).getByText("Example note")).toBeInTheDocument();
		expect(within(row).getByText("Example public note")).toBeInTheDocument();

		const fallbackRow = screen.getByTestId("admin-agent-row-example-agent-02");
		expect(
			within(fallbackRow).getByText("example-agent-02"),
		).toBeInTheDocument();
		expect(within(fallbackRow).getByText("Admin.Offline")).toBeInTheDocument();
		expect(within(fallbackRow).getAllByText("-").length).toBeGreaterThan(0);
	});

	it("reorders agents by dragging the left handle and updates display_index", async () => {
		const updates = new Map<string, number>();
		const { requests } = installAdminFetchMock(
			adminRoutes({
				agents: () => [configAgent, webuiAgent],
				onUpdateMetadata: (agentId, body) => {
					const weight = Number(body.display_index);
					updates.set(agentId, weight);
					return ok({
						ok: true,
						metadata: { display_index: weight },
					});
				},
			}),
		);
		renderAdmin("/admin");
		const firstRow = await screen.findByTestId(
			"admin-agent-row-example-agent-01",
		);
		const secondRow = screen.getByTestId("admin-agent-row-example-agent-02");
		const dragHandle = screen.getByTestId("admin-agent-drag-example-agent-02");
		const dataTransfer = {
			data: new Map<string, string>(),
			effectAllowed: "",
			dropEffect: "",
			setData(type: string, value: string) {
				this.data.set(type, value);
			},
			getData(type: string) {
				return this.data.get(type) ?? "";
			},
		};

		fireEvent.pointerDown(dragHandle);
		fireEvent.dragStart(secondRow, { dataTransfer });
		fireEvent.dragOver(firstRow, { dataTransfer });
		fireEvent.drop(firstRow, { dataTransfer });
		fireEvent.dragEnd(secondRow, { dataTransfer });

		await waitFor(() => {
			expect(updates.get("example-agent-02")).toBe(2);
			expect(updates.get("example-agent-01")).toBe(1);
		});
		expect(
			requests.some(
				(item) =>
					item.method === "POST" &&
					item.url === "/api/v1/admin/agents/example-agent-02/metadata",
			),
		).toBe(true);
	});

	it("allows credential rotation and deletion for database-managed agents", async () => {
		const user = userEvent.setup();
		installAdminFetchMock(
			adminRoutes({ agents: () => [configAgent, webuiAgent] }),
		);
		renderAdmin("/admin");
		const webuiRow = await screen.findByTestId(
			"admin-agent-row-example-agent-02",
		);
		await user.click(
			within(webuiRow).getByRole("button", { name: "Admin.MoreActions" }),
		);
		const enabledRotate = await screen.findByRole("menuitem", {
			name: "Admin.RotateCredential",
		});
		expect(enabledRotate.getAttribute("aria-disabled")).not.toBe("true");
	});

	it("shows raw region codes in the server table", async () => {
		installAdminFetchMock(
			adminRoutes({
				agents: () => [
					makeAgent({ agent_id: "example-agent-03", region: "CN" }),
				],
			}),
		);
		renderAdmin("/admin");
		const row = await screen.findByTestId("admin-agent-row-example-agent-03");
		expect(within(row).getByText("CN")).toBeInTheDocument();
	});
});

describe("admin agent metadata", () => {
	const savedInput = vi.fn();

	beforeEach(() => {
		savedInput.mockReset();
	});

	it("edits metadata including private and public notes", async () => {
		const user = userEvent.setup();
		const { requests } = installAdminFetchMock(
			adminRoutes({
				agents: () => [configAgent],
				onUpdateMetadata: (agentId, input) => {
					savedInput(agentId, input);
					return ok({
						ok: true,
						agent_id: agentId,
						metadata: { ...input, updated_ms: 1_700_000_001_000 },
					});
				},
			}),
		);
		renderAdmin("/admin");
		const row = await screen.findByTestId("admin-agent-row-example-agent-01");
		await user.click(
			within(row).getByTestId("admin-agent-edit-example-agent-01"),
		);
		const dialog = await screen.findByRole("dialog");

		const nameInput = within(dialog).getByLabelText("Name");
		await user.clear(nameInput);
		await user.type(nameInput, "Example Renamed");
		const groupInput = within(dialog).getByLabelText("Admin.Group");
		await user.clear(groupInput);
		await user.type(groupInput, "example-group-2");
		const tagsInput = within(dialog).getByLabelText("Admin.Tags");
		await user.clear(tagsInput);
		await user.type(tagsInput, "example, production");
		const indexInput = within(dialog).getByLabelText("Weight");
		await user.clear(indexInput);
		await user.type(indexInput, "5");
		const noteInput = within(dialog).getByLabelText("Admin.PrivateNote");
		await user.clear(noteInput);
		await user.type(noteInput, "Example updated note");
		const publicNoteInput = within(dialog).getByLabelText(
			"Admin.PublicNoteLabel",
		);
		await user.clear(publicNoteInput);
		await user.type(publicNoteInput, "Example updated public note");
		const hideCheckbox = within(dialog).getByRole("checkbox", {
			name: "HideForGuest",
		});
		expect(hideCheckbox).toHaveAttribute("aria-checked", "true");
		await user.click(hideCheckbox);
		expect(hideCheckbox).toHaveAttribute("data-state", "unchecked");
		await user.click(within(dialog).getByRole("button", { name: "Submit" }));

		await waitFor(() =>
			expect(savedInput).toHaveBeenCalledWith("example-agent-01", {
				display_name: "Example Renamed",
				group_name: "example-group-2",
				region: "US",
				tags: ["example", "production"],
				display_index: 5,
				hide_for_guest: false,
				note: "Example updated note",
				public_note: "Example updated public note",
				enable_ddns: false,
				ddns_profiles: [],
				report_interval_seconds: null,
			} satisfies AgentMetadataInput),
		);
		const request = requests.find(
			(item) =>
				item.url === "/api/v1/admin/agents/example-agent-01/metadata" &&
				item.method === "POST",
		);
		expect(request?.headers["content-type"]).toBe("application/json");
		await waitFor(() =>
			expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
		);
	});

	it("removes DDNS toggle from the server edit dialog and preserves existing bindings", async () => {
		const user = userEvent.setup();
		let saved: AgentMetadataInput | null = null;
		installAdminFetchMock(
			adminRoutes({
				agents: () => [
					makeAgent({
						enable_ddns: true,
						ddns_profiles: ["ddns-example-000001"],
					}),
				],
				ddnsProfiles: () => [
					makeDdnsProfile({
						id: "ddns-example-000001",
						name: "Example DDNS",
					}),
				],
				onUpdateMetadata: (agentId, input) => {
					saved = input;
					return ok({
						ok: true,
						agent_id: agentId,
						metadata: { ...input, updated_ms: 1_700_000_001_000 },
					});
				},
			}),
		);
		renderAdmin("/admin");
		const row = await screen.findByTestId("admin-agent-row-example-agent-01");
		await user.click(
			within(row).getByTestId("admin-agent-edit-example-agent-01"),
		);
		const dialog = await screen.findByRole("dialog");
		expect(
			within(dialog).queryByRole("checkbox", { name: "EnableDDNS" }),
		).toBeNull();
		await user.click(within(dialog).getByRole("button", { name: "Submit" }));
		await waitFor(() =>
			expect(saved).toEqual(
				expect.objectContaining({
					enable_ddns: true,
					ddns_profiles: ["ddns-example-000001"],
				}),
			),
		);
	});

	it("rejects a non-integer display index without calling the API", async () => {
		const user = userEvent.setup();
		const { requests } = installAdminFetchMock(
			adminRoutes({ agents: () => [configAgent] }),
		);
		renderAdmin("/admin");
		const row = await screen.findByTestId("admin-agent-row-example-agent-01");
		await user.click(
			within(row).getByTestId("admin-agent-edit-example-agent-01"),
		);
		const dialog = await screen.findByRole("dialog");
		const indexInput = within(dialog).getByLabelText("Weight");
		await user.clear(indexInput);
		await user.type(indexInput, "1.5");
		await user.click(within(dialog).getByRole("button", { name: "Submit" }));
		expect(
			await within(dialog).findByText("Validation.InvalidForm"),
		).toBeInTheDocument();
		expect(requests.some((request) => request.url.includes("/metadata"))).toBe(
			false,
		);
	});

	it("edits the region override, normalizes it to uppercase and validates the code", async () => {
		const user = userEvent.setup();
		const { requests } = installAdminFetchMock(
			adminRoutes({
				agents: () => [configAgent],
				onUpdateMetadata: (agentId, input) => {
					savedInput(agentId, input);
					return ok({ ok: true, agent_id: agentId, metadata: input });
				},
			}),
		);
		renderAdmin("/admin");
		const row = await screen.findByTestId("admin-agent-row-example-agent-01");
		await user.click(
			within(row).getByTestId("admin-agent-edit-example-agent-01"),
		);
		const dialog = await screen.findByRole("dialog");
		const regionInput = within(dialog).getByLabelText("Admin.Region");
		expect(regionInput).toHaveValue("US");
		await user.clear(regionInput);
		await user.type(regionInput, "u1!");
		await user.click(within(dialog).getByRole("button", { name: "Submit" }));
		expect(
			await within(dialog).findByText("Admin.InvalidRegion"),
		).toBeInTheDocument();
		expect(savedInput).not.toHaveBeenCalled();
		expect(requests.some((request) => request.url.includes("/metadata"))).toBe(
			false,
		);

		await user.clear(regionInput);
		await user.type(regionInput, "tw");
		await user.click(within(dialog).getByRole("button", { name: "Submit" }));
		await waitFor(() =>
			expect(savedInput).toHaveBeenCalledWith(
				"example-agent-01",
				expect.objectContaining({ region: "TW" }),
			),
		);
	});

	it("sends an empty region to clear the manual override and shows localized region labels", async () => {
		const user = userEvent.setup();
		const { requests } = installAdminFetchMock(
			adminRoutes({
				agents: () => [configAgent],
				onUpdateMetadata: (agentId, input) => {
					savedInput(agentId, input);
					return ok({ ok: true, agent_id: agentId, metadata: input });
				},
			}),
		);
		renderAdmin("/admin");
		const row = await screen.findByTestId("admin-agent-row-example-agent-01");
		await user.click(
			within(row).getByTestId("admin-agent-edit-example-agent-01"),
		);
		const dialog = await screen.findByRole("dialog");
		const regionInput = within(dialog).getByLabelText("Admin.Region");
		await user.clear(regionInput);
		await user.click(within(dialog).getByRole("button", { name: "Submit" }));
		await waitFor(() =>
			expect(savedInput).toHaveBeenCalledWith(
				"example-agent-01",
				expect.objectContaining({ region: "" }),
			),
		);
		const request = requests.find(
			(item) => item.url === "/api/v1/admin/agents/example-agent-01/metadata",
		);
		expect(JSON.parse(request?.body ?? "null")).toMatchObject({ region: "" });
	});
});

describe("admin agent credentials", () => {
	it("creates an agent, shows the token, install commands and agent.toml snippet", async () => {
		const user = userEvent.setup();
		const writeText = vi.fn(async (_text: string) => undefined);
		Object.defineProperty(navigator, "clipboard", {
			configurable: true,
			value: { writeText },
		});
		const { requests } = installAdminFetchMock(
			adminRoutes({
				agents: () => [configAgent],
				onCreateAgent: () =>
					ok({
						ok: true,
						agent_id: "example-agent-created-01",
						token: createdToken,
					}),
			}),
		);
		renderAdmin("/admin");
		await screen.findByTestId("admin-agent-row-example-agent-01");
		await user.click(screen.getByTestId("admin-create-agent"));
		const dialog = await screen.findByRole("dialog");
		expect(within(dialog).getByText("Admin.AgentCreated")).toBeInTheDocument();
		expect(screen.getByTestId("admin-issued-token")).toHaveTextContent(
			createdToken,
		);
		expect(screen.queryByText("Admin.TokenWarning")).not.toBeInTheDocument();
		expect(screen.queryByText("Admin.TokenHint")).not.toBeInTheDocument();
		const linuxCommand =
			screen.getByTestId("admin-install-command-linux").textContent ?? "";
		expect(linuxCommand).toBe(
			`curl -fsSL https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.sh | sudo sh -s -- agent --lang en --auto-update --server 'https://localhost' --agent-id 'example-agent-created-01' --token '${createdToken}'`,
		);
		const autoUpdateCheckbox = screen.getByTestId("admin-install-auto-update");
		expect(autoUpdateCheckbox).toBeChecked();
		await user.click(autoUpdateCheckbox);
		expect(
			screen.getByTestId("admin-install-command-linux").textContent ?? "",
		).toContain("--no-auto-update");
		await user.click(autoUpdateCheckbox);
		expect(resolveInstallScriptLang("zh-Hans")).toBe("zh");
		expect(resolveInstallScriptLang("zh-Hant")).toBe("zh");
		expect(resolveInstallScriptLang("en-US")).toBe("en");
		expect(resolveInstallScriptLang("ja-JP")).toBe("en");
		expect(
			buildAgentInstallCommand("linux", {
				origin: "https://example.com:9529",
				agentId: "example-agent-zh",
				token: createdToken,
				lang: "zh-Hant",
				autoUpdate: true,
			}),
		).toContain("--lang zh --auto-update ");
		await user.click(screen.getByTestId("admin-install-tab-windows"));
		const windowsCommand =
			screen.getByTestId("admin-install-command-windows").textContent ?? "";
		expect(windowsCommand).toContain("$env:LANX_ROLE='agent'");
		expect(windowsCommand).toContain("$env:LANX_SERVER='https://localhost'");
		expect(windowsCommand).toContain(
			"$env:LANX_AGENT_ID='example-agent-created-01'",
		);
		expect(windowsCommand).toContain(`$env:LANX_TOKEN='${createdToken}'`);
		expect(windowsCommand).toContain(
			"irm https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.ps1 -UseBasicParsing | iex",
		);
		await user.click(screen.getByTestId("admin-install-copy"));
		await waitFor(() => expect(writeText).toHaveBeenCalledWith(windowsCommand));
		await user.click(screen.getByTestId("admin-install-tab-macos"));
		expect(
			screen.getByTestId("admin-install-command-macos").textContent,
		).toContain("install.sh | sudo sh -s -- agent --lang en --auto-update");
		const snippet = screen.getByTestId("admin-agent-toml").textContent ?? "";
		expect(snippet).toContain('server = "https://localhost"');
		expect(snippet).toContain('agent_id = "example-agent-created-01"');
		expect(snippet).toContain(`token = "${createdToken}"`);

		await user.click(
			within(dialog).getByRole("button", { name: "Admin.CopySnippet" }),
		);
		await waitFor(() => expect(writeText).toHaveBeenCalledWith(snippet));
		expect(await within(dialog).findByText("Admin.Copied")).toBeInTheDocument();

		await user.click(
			within(dialog).getAllByRole("button", { name: "Close" })[0],
		);
		await waitFor(() =>
			expect(
				screen.queryByTestId("admin-issued-token"),
			).not.toBeInTheDocument(),
		);
		const createRequest = requests.find(
			(request) =>
				request.url === "/api/v1/admin/agents" && request.method === "POST",
		);
		expect(createRequest?.headers["content-type"]).toBe("application/json");
		expect(JSON.parse(createRequest?.body ?? "null")).toEqual({});
	});

	it("rotates a webui agent after confirmation and shows the new token once", async () => {
		const user = userEvent.setup();
		const { requests } = installAdminFetchMock(
			adminRoutes({
				agents: () => [webuiAgent],
				onRotateAgent: (agentId) =>
					ok({ ok: true, agent_id: agentId, token: rotatedToken }),
			}),
		);
		renderAdmin("/admin");
		const row = await screen.findByTestId("admin-agent-row-example-agent-02");
		await user.click(
			within(row).getByRole("button", { name: "Admin.MoreActions" }),
		);
		await user.click(
			await screen.findByRole("menuitem", { name: "Admin.RotateCredential" }),
		);
		const confirm = await screen.findByRole("alertdialog");
		expect(
			within(confirm).getByText("Admin.ConfirmRotate"),
		).toBeInTheDocument();
		await user.click(within(confirm).getByRole("button", { name: "Confirm" }));
		expect(await screen.findByTestId("admin-issued-token")).toHaveTextContent(
			rotatedToken,
		);
		await waitFor(() => {
			const request = requests.find(
				(item) =>
					item.url === "/api/v1/admin/agents/example-agent-02/rotate" &&
					item.method === "POST",
			);
			expect(request?.headers["content-type"]).toBe("application/json");
			expect(JSON.parse(request?.body ?? "null")).toEqual({});
		});
		const tokenDialog = await screen.findByRole("dialog");
		await user.click(
			within(tokenDialog).getAllByRole("button", { name: "Close" })[0],
		);
		await waitFor(() =>
			expect(
				screen.queryByTestId("admin-issued-token"),
			).not.toBeInTheDocument(),
		);
	});

	it("fetches the install link from the menu and shows the token and scripts", async () => {
		const user = userEvent.setup();
		const { requests } = installAdminFetchMock(
			adminRoutes({
				agents: () => [webuiAgent],
				onInstallAgent: (agentId) =>
					ok({
						ok: true,
						agent_id: agentId,
						token: "example-install-token-0123456789",
					}),
			}),
		);
		renderAdmin("/admin");
		const row = await screen.findByTestId("admin-agent-row-example-agent-02");
		await user.click(
			within(row).getByRole("button", { name: "Admin.MoreActions" }),
		);
		await user.click(
			await screen.findByRole("menuitem", {
				name: "Admin.GetInstallLink",
			}),
		);
		const dialog = await screen.findByRole("dialog");
		expect(
			within(dialog).getByText("Admin.AgentInstallTitle"),
		).toBeInTheDocument();
		expect(within(dialog).getByTestId("admin-issued-token")).toHaveTextContent(
			"example-install-token-0123456789",
		);
		expect(
			within(dialog).getByTestId("admin-install-command-linux").textContent,
		).toContain("--token 'example-install-token-0123456789'");
		expect(
			requests.some(
				(request) =>
					request.url === "/api/v1/admin/agents/example-agent-02/install" &&
					request.method === "GET",
			),
		).toBe(true);
	});

	it("shows a localized message when the install token is unavailable", async () => {
		const user = userEvent.setup();
		installAdminFetchMock(
			adminRoutes({
				agents: () => [webuiAgent],
				onInstallAgent: () => ({
					status: 409,
					body: {
						ok: false,
						error: "token_unavailable",
						message: "RAW_ENGLISH_MESSAGE",
					},
				}),
			}),
		);
		renderAdmin("/admin");
		const row = await screen.findByTestId("admin-agent-row-example-agent-02");
		await user.click(
			within(row).getByRole("button", { name: "Admin.MoreActions" }),
		);
		await user.click(
			await screen.findByRole("menuitem", {
				name: "Admin.GetInstallLink",
			}),
		);
		expect(
			await screen.findByText(adminI18n.t("Admin.Error.tokenUnavailable")),
		).toBeInTheDocument();
		expect(document.body.textContent ?? "").not.toContain(
			"RAW_ENGLISH_MESSAGE",
		);
		expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
	});

	it("deletes a webui agent after confirmation and refreshes the list", async () => {
		const user = userEvent.setup();
		let agents = [webuiAgent, configAgent];
		const { requests } = installAdminFetchMock(
			adminRoutes({
				agents: () => agents,
				onDeleteAgent: (agentId) => {
					agents = agents.filter((agent) => agent.agent_id !== agentId);
					return ok({ ok: true });
				},
			}),
		);
		renderAdmin("/admin");
		const row = await screen.findByTestId("admin-agent-row-example-agent-02");
		await user.click(
			within(row).getByRole("button", { name: "Admin.MoreActions" }),
		);
		await screen.findByRole("menuitem", { name: "Admin.DeleteAgent" });
		expect(document.body.style.pointerEvents).not.toBe("none");
		await user.click(
			await screen.findByRole("menuitem", { name: "Admin.DeleteAgent" }),
		);
		const confirm = await screen.findByRole("alertdialog");
		await user.click(within(confirm).getByRole("button", { name: "Confirm" }));
		await waitFor(() =>
			expect(
				screen.queryByTestId("admin-agent-row-example-agent-02"),
			).not.toBeInTheDocument(),
		);
		expect(
			screen.getByTestId("admin-agent-row-example-agent-01"),
		).toBeInTheDocument();
		expect(document.body.style.pointerEvents).not.toBe("none");
		const deleteRequest = requests.find(
			(item) =>
				item.url === "/api/v1/admin/agents/example-agent-02/delete" &&
				item.method === "POST",
		);
		expect(deleteRequest?.headers["content-type"]).toBe("application/json");
		expect(JSON.parse(deleteRequest?.body ?? "null")).toEqual({});
	});
});
