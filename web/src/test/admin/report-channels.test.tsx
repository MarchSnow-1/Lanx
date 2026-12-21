import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { AgentTokenDialog } from "@/admin/components/agent-token-dialog";
import { AdminSettingsProvider } from "@/admin/hooks/useSettings";
import { buildAgentInstallCommand } from "@/admin/lib/agent-install";
import { buildAgentToml } from "@/admin/lib/agent-toml";
import { DEFAULT_ADMIN_SETTINGS } from "@/admin/types/admin";
import {
	adminRoutes,
	installAdminFetchMock,
	ok,
	renderAdmin,
} from "./admin-test-utils";

describe("report channels and agent install failover", () => {
	it("builds single-server and multi-server install commands", () => {
		const singleLinux = buildAgentInstallCommand("linux", {
			servers: ["https://example.com:9528"],
			agentId: "agent-1",
			token: "tok-1",
		});
		expect(singleLinux).toContain("--server 'https://example.com:9528'");
		expect(singleLinux).not.toContain("--servers");

		const multiLinux = buildAgentInstallCommand("linux", {
			servers: ["wss://example.com:9528", "tcp://example.com:9531"],
			agentId: "agent-1",
			token: "tok-1",
		});
		expect(multiLinux).toContain(
			"--servers 'wss://example.com:9528,tcp://example.com:9531'",
		);

		const multiWin = buildAgentInstallCommand("windows", {
			servers: ["wss://example.com:9528", "tcp://example.com:9531"],
			agentId: "agent-1",
			token: "tok-1",
		});
		expect(multiWin).toContain(
			"$env:LANX_SERVERS='wss://example.com:9528,tcp://example.com:9531'",
		);
	});

	it("builds single-server and multi-server agent.toml", () => {
		const singleToml = buildAgentToml({
			agentId: "agent-1",
			token: "tok-1",
			servers: ["https://example.com:9528"],
		});
		expect(singleToml).toContain('server = "https://example.com:9528"');
		expect(singleToml).not.toContain("allow_insecure = true");

		const multiToml = buildAgentToml({
			agentId: "agent-1",
			token: "tok-1",
			servers: ["ws://example.com:9528", "tcp://example.com:9531"],
		});
		expect(multiToml).toContain(
			'servers = ["ws://example.com:9528", "tcp://example.com:9531"]',
		);
		expect(multiToml).toContain("allow_insecure = true");
	});

	it("loads ordered channels from settings and supports temporary duplicate entries", async () => {
		const user = userEvent.setup();
		const base = adminRoutes({
			settings: () => ({
				...DEFAULT_ADMIN_SETTINGS,
				report_channels: [
					"https://example.com:9528",
					"wss://example.com:9528",
					"tcp://example.com:9531",
				],
			}),
		});
		installAdminFetchMock(base);

		render(
			<AdminSettingsProvider>
				<AgentTokenDialog
					issued={{
						mode: "install",
						credential: { agent_id: "agent-1", token: "tok-1" },
					}}
					onClose={vi.fn()}
				/>
			</AdminSettingsProvider>,
		);

		await waitFor(() => {
			expect(screen.getByTestId("admin-agent-toml").textContent).toContain(
				'servers = ["https://example.com:9528", "wss://example.com:9528", "tcp://example.com:9531"]',
			);
		});

		await user.click(screen.getByTestId("admin-channel-up-1"));
		expect(screen.getByTestId("admin-agent-toml").textContent).toContain(
			'servers = ["wss://example.com:9528", "https://example.com:9528", "tcp://example.com:9531"]',
		);
		expect(
			screen.getByTestId("admin-install-command-linux").textContent,
		).toContain(
			"--servers 'wss://example.com:9528,https://example.com:9528,tcp://example.com:9531'",
		);

		await user.click(screen.getByTestId("admin-channel-add"));
		fireEvent.change(screen.getByTestId("admin-channel-url-3"), {
			target: { value: "https://backup.example.com:9528" },
		});
		expect(screen.getByTestId("admin-agent-toml").textContent).toContain(
			'servers = ["wss://example.com:9528", "https://example.com:9528", "tcp://example.com:9531", "https://backup.example.com:9528"]',
		);
	});

	it("validates and saves ordered report_channels in SettingsPage", async () => {
		let savedBody: unknown = null;
		const base = adminRoutes({
			settings: () => DEFAULT_ADMIN_SETTINGS,
		});
		installAdminFetchMock((req) => {
			if (req.url === "/api/v1/admin/settings" && req.method === "POST") {
				savedBody = JSON.parse(req.body ?? "{}");
				return ok({
					ok: true,
					settings: (savedBody as { settings: unknown }).settings,
				});
			}
			return base(req);
		});

		renderAdmin("/admin/settings");

		await waitFor(() => {
			expect(
				screen.getByTestId("admin-setting-report-channel-add"),
			).toBeInTheDocument();
		});

		fireEvent.click(screen.getByTestId("admin-setting-report-channel-add"));
		fireEvent.change(
			screen.getByTestId("admin-setting-report-channel-input-0"),
			{
				target: { value: "https://primary.example.com:9528" },
			},
		);
		fireEvent.click(screen.getByTestId("admin-setting-report-channel-add"));
		fireEvent.change(
			screen.getByTestId("admin-setting-report-channel-input-1"),
			{
				target: { value: "https://backup.example.com:9528" },
			},
		);
		fireEvent.click(screen.getByTestId("admin-setting-report-channel-add"));
		fireEvent.change(
			screen.getByTestId("admin-setting-report-channel-input-2"),
			{
				target: { value: "tcp://example.com:9531" },
			},
		);

		await waitFor(() => {
			expect(savedBody).not.toBeNull();
		});
		const payload = (savedBody as { settings: Record<string, unknown> })
			.settings;
		expect(payload.report_channels).toEqual([
			"https://primary.example.com:9528",
			"https://backup.example.com:9528",
			"tcp://example.com:9531",
		]);
	});
});
