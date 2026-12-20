// Agent 凭据弹窗：展示 token、agent.toml 与一键安装脚本，创建、轮换和获取安装链接共用
// Agent credential dialog: shows the token, agent.toml and one-line install scripts for create, rotate and install-link flows

import { ArrowDown, ArrowUp, Check, Copy, Loader2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { toast } from "sonner";
import { updateAgentDisplayName } from "@/admin/api/agents";
import { useAdminSettings } from "@/admin/hooks/useSettings";
import {
	type AgentInstallOs,
	buildAgentInstallCommand,
} from "@/admin/lib/agent-install";
import { buildAgentToml, needsAllowInsecure } from "@/admin/lib/agent-toml";
import { adminErrorMessage } from "@/admin/lib/errors";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import { copyToClipboard } from "@/admin/lib/utils";
import { hasControlCharacter, utf8ByteLength } from "@/admin/lib/validation";
import type { IssuedAgentCredential } from "@/admin/types/admin";
import { Button } from "./ui/button";
import { Checkbox } from "./ui/checkbox";
import {
	Dialog,
	DialogContent,
	DialogDescription,
	DialogHeader,
	DialogTitle,
} from "./ui/dialog";
import { Input } from "./ui/input";
import { Label } from "./ui/label";
import { ScrollArea } from "./ui/scroll-area";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "./ui/tabs";

export interface IssuedCredentialState {
	mode: "created" | "rotated" | "install";
	credential: IssuedAgentCredential;
}

const INSTALL_OS: readonly AgentInstallOs[] = ["linux", "macos", "windows"];

type ChannelKind = "http" | "ws" | "tcp";

interface ReportChannelItem {
	id: ChannelKind;
	label: string;
	enabled: boolean;
	url: string;
	placeholder: string;
}

function deriveWsOrigin(origin: string): string {
	if (!origin) return "";
	if (origin.startsWith("https://")) {
		return `wss://${origin.slice("https://".length)}`;
	}
	if (origin.startsWith("http://")) {
		return `ws://${origin.slice("http://".length)}`;
	}
	return "";
}

export function AgentTokenDialog({
	issued,
	onClose,
	onAgentUpdated,
}: {
	issued: IssuedCredentialState | null;
	onClose: () => void;
	onAgentUpdated?: () => void;
}) {
	const { t, i18n } = useAdminTranslation();
	const { settings } = useAdminSettings();
	const [copied, setCopied] = useState<string | null>(null);
	const [failed, setFailed] = useState(false);
	const [os, setOs] = useState<AgentInstallOs>("linux");
	const [autoUpdate, setAutoUpdate] = useState(true);
	const [allowInsecure, setAllowInsecure] = useState(false);
	const [channels, setChannels] = useState<ReportChannelItem[]>([]);
	const [nickname, setNickname] = useState("");
	const [nicknameSaving, setNicknameSaving] = useState(false);
	const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
	const origin = typeof window === "undefined" ? "" : window.location.origin;

	useEffect(
		() => () => {
			if (timer.current) clearTimeout(timer.current);
		},
		[],
	);

	useEffect(() => {
		if (!issued) {
			setCopied(null);
			setFailed(false);
			setNickname("");
			setNicknameSaving(false);
			return;
		}
		setCopied(null);
		setFailed(false);
		setNickname("");
		setNicknameSaving(false);
		setOs("linux");
		setAutoUpdate(true);
		const httpUrl = settings.report_http_url.trim() || origin;
		const wsUrl = settings.report_ws_url.trim() || deriveWsOrigin(origin);
		const tcpUrl = settings.report_tcp_url.trim();
		const initialChannels: ReportChannelItem[] = [
			{
				id: "http",
				label: "HTTP/HTTPS",
				enabled: true,
				url: httpUrl,
				placeholder: "https://example.com:9528",
			},
			{
				id: "ws",
				label: "WS/WSS",
				enabled: Boolean(settings.report_ws_url.trim()),
				url: wsUrl,
				placeholder: "wss://example.com:9528",
			},
			{
				id: "tcp",
				label: "TCP",
				enabled: Boolean(tcpUrl),
				url: tcpUrl,
				placeholder: "tcp://example.com:9531",
			},
		];
		setChannels(initialChannels);
		const initialTargets = initialChannels
			.filter((item) => item.enabled && item.url.trim().length > 0)
			.map((item) => item.url.trim());
		setAllowInsecure(initialTargets.some((url) => needsAllowInsecure(url)));
	}, [
		issued,
		origin,
		settings.report_http_url,
		settings.report_ws_url,
		settings.report_tcp_url,
	]);

	const enabledCount = channels.filter((item) => item.enabled).length;
	const activeServers = channels
		.filter((item) => item.enabled && item.url.trim().length > 0)
		.map((item) => item.url.trim());
	const effectiveServers = activeServers.length > 0 ? activeServers : [origin];

	const toggleChannel = (id: ChannelKind, checked: boolean) => {
		if (!checked && enabledCount <= 1) return;
		setChannels((current) =>
			current.map((item) =>
				item.id === id ? { ...item, enabled: checked } : item,
			),
		);
	};

	const updateChannelUrl = (id: ChannelKind, url: string) => {
		setChannels((current) =>
			current.map((item) => (item.id === id ? { ...item, url } : item)),
		);
	};

	const moveChannel = (index: number, delta: -1 | 1) => {
		if (!channels[index]?.enabled) return;
		const target = index + delta;
		if (target < 0 || target >= channels.length) return;
		setChannels((current) => {
			const next = [...current];
			const [moved] = next.splice(index, 1);
			next.splice(target, 0, moved);
			return next;
		});
	};

	const snippet = issued
		? buildAgentToml({
				agentId: issued.credential.agent_id,
				token: issued.credential.token,
				servers: effectiveServers,
				allowInsecure,
			})
		: "";
	const installCommands: Record<AgentInstallOs, string> = {
		linux: "",
		macos: "",
		windows: "",
	};
	if (issued) {
		for (const value of INSTALL_OS) {
			installCommands[value] = buildAgentInstallCommand(value, {
				servers: effectiveServers,
				agentId: issued.credential.agent_id,
				token: issued.credential.token,
				lang: i18n.resolvedLanguage ?? i18n.language,
				autoUpdate,
				allowInsecure,
			});
		}
	}
	const title =
		issued?.mode === "created"
			? t("Admin.AgentCreated")
			: issued?.mode === "rotated"
				? t("Admin.AgentRotated")
				: t("Admin.AgentInstallTitle");

	const handleCopy = async (target: string, text: string) => {
		setFailed(false);
		const ok = await copyToClipboard(text);
		if (!ok) {
			setCopied(null);
			setFailed(true);
			return;
		}
		setCopied(target);
		if (timer.current) clearTimeout(timer.current);
		timer.current = setTimeout(() => setCopied(null), 2000);
	};

	const handleSaveNickname = async () => {
		if (!issued || issued.mode !== "created" || nicknameSaving) return;
		const trimmed = nickname.trim();
		if (utf8ByteLength(trimmed) > 128 || hasControlCharacter(trimmed)) {
			toast.error(t("Validation.InvalidForm"));
			return;
		}
		setNicknameSaving(true);
		try {
			await updateAgentDisplayName(issued.credential.agent_id, trimmed || null);
			setNickname(trimmed);
			toast.success(t("Admin.Saved"));
			onAgentUpdated?.();
		} catch (caught) {
			toast.error(adminErrorMessage(caught));
		} finally {
			setNicknameSaving(false);
		}
	};

	return (
		<Dialog
			open={issued !== null}
			onOpenChange={(next) => {
				if (!next) onClose();
			}}
		>
			<DialogContent className="sm:max-w-2xl">
				{issued ? (
					<>
						<DialogHeader>
							<DialogTitle>{title}</DialogTitle>
							<DialogDescription className="break-all">
								{t("Admin.AgentID")}:{" "}
								<span className="font-mono text-xs">
									{issued.credential.agent_id}
								</span>
							</DialogDescription>
						</DialogHeader>
						<ScrollArea className="max-h-[calc(100dvh-13rem)] pr-3">
							<div className="space-y-4">
								{issued.mode === "created" && (
									<div className="space-y-1.5">
										<Label htmlFor="admin-agent-nickname">
											{t("Admin.AgentNickname")}
										</Label>
										<div className="flex items-center gap-2">
											<Input
												id="admin-agent-nickname"
												data-testid="admin-agent-nickname"
												value={nickname}
												placeholder={t("Admin.PlaceholderServerName")}
												disabled={nicknameSaving}
												maxLength={128}
												onChange={(event) => setNickname(event.target.value)}
											/>
											<Button
												type="button"
												size="sm"
												disabled={nicknameSaving}
												data-testid="admin-agent-nickname-save"
												onClick={() => void handleSaveNickname()}
											>
												{nicknameSaving ? (
													<Loader2
														className="size-4 animate-spin"
														aria-hidden="true"
													/>
												) : (
													t("Admin.Save")
												)}
											</Button>
										</div>
									</div>
								)}
								<div className="space-y-1.5">
									<Label>{t("Admin.TokenLabel")}</Label>
									<div className="relative">
										<code
											data-testid="admin-issued-token"
											className="block w-full break-all rounded-md border bg-muted px-3 py-2 pr-11 font-mono text-xs"
										>
											{issued.credential.token}
										</code>
										<Button
											type="button"
											variant="ghost"
											size="icon"
											aria-label={t("Admin.Copy")}
											title={t("Admin.Copy")}
											className="absolute top-1 right-1 size-7 text-muted-foreground hover:bg-background/80 hover:text-foreground"
											onClick={() =>
												void handleCopy("token", issued.credential.token)
											}
										>
											{copied === "token" ? (
												<Check className="size-3.5" aria-hidden="true" />
											) : (
												<Copy className="size-3.5" aria-hidden="true" />
											)}
										</Button>
									</div>
								</div>
								<div className="space-y-2" data-testid="admin-install-channels">
									<Label>{t("Admin.ConnectionChannels")}</Label>
									<div className="space-y-2 rounded-md border p-2.5">
										{channels.map((channel, index) => (
											<div
												key={channel.id}
												className="flex flex-wrap items-center gap-2"
											>
												<div className="flex w-28 shrink-0 items-center gap-2">
													<Checkbox
														id={`channel-${channel.id}`}
														data-testid={`admin-channel-toggle-${channel.id}`}
														checked={channel.enabled}
														disabled={channel.enabled && enabledCount <= 1}
														onCheckedChange={(value) =>
															toggleChannel(channel.id, value === true)
														}
													/>
													<Label
														htmlFor={`channel-${channel.id}`}
														className="text-xs font-medium"
													>
														{channel.label}
													</Label>
												</div>
												<Input
													className="h-8 min-w-44 flex-1 font-mono text-xs"
													data-testid={`admin-channel-url-${channel.id}`}
													placeholder={channel.placeholder}
													value={channel.url}
													onChange={(event) =>
														updateChannelUrl(channel.id, event.target.value)
													}
												/>
												<div className="flex shrink-0 items-center gap-1">
													<Button
														type="button"
														variant="outline"
														size="icon"
														className="size-8"
														data-testid={`admin-channel-up-${channel.id}`}
														aria-label={t("Admin.MoveUp")}
														disabled={!channel.enabled || index === 0}
														onClick={() => moveChannel(index, -1)}
													>
														<ArrowUp className="size-3.5" aria-hidden="true" />
													</Button>
													<Button
														type="button"
														variant="outline"
														size="icon"
														className="size-8"
														data-testid={`admin-channel-down-${channel.id}`}
														aria-label={t("Admin.MoveDown")}
														disabled={
															!channel.enabled || index === channels.length - 1
														}
														onClick={() => moveChannel(index, 1)}
													>
														<ArrowDown
															className="size-3.5"
															aria-hidden="true"
														/>
													</Button>
												</div>
											</div>
										))}
									</div>
								</div>
								<div className="space-y-1.5">
									<Label>{t("Admin.InstallScript")}</Label>
									<div className="flex flex-wrap items-center gap-x-4 gap-y-2">
										<div className="flex items-center gap-2">
											<Checkbox
												id="admin-install-auto-update"
												data-testid="admin-install-auto-update"
												checked={autoUpdate}
												onCheckedChange={(value) =>
													setAutoUpdate(value === true)
												}
											/>
											<Label
												htmlFor="admin-install-auto-update"
												className="text-xs font-normal text-muted-foreground"
											>
												{t("Admin.AutoUpdate")}
											</Label>
										</div>
										<div className="flex items-center gap-2">
											<Checkbox
												id="admin-install-allow-insecure"
												data-testid="admin-install-allow-insecure"
												checked={allowInsecure}
												onCheckedChange={(value) =>
													setAllowInsecure(value === true)
												}
											/>
											<Label
												htmlFor="admin-install-allow-insecure"
												className="text-xs font-normal text-muted-foreground"
											>
												{t("Admin.AllowInsecure")}
											</Label>
										</div>
									</div>
									<Tabs
										value={os}
										onValueChange={(value) => {
											if (
												value === "linux" ||
												value === "macos" ||
												value === "windows"
											) {
												setOs(value);
											}
										}}
									>
										<TabsList className="grid w-full grid-cols-3">
											<TabsTrigger
												value="linux"
												data-testid="admin-install-tab-linux"
											>
												Linux
											</TabsTrigger>
											<TabsTrigger
												value="macos"
												data-testid="admin-install-tab-macos"
											>
												macOS
											</TabsTrigger>
											<TabsTrigger
												value="windows"
												data-testid="admin-install-tab-windows"
											>
												Windows
											</TabsTrigger>
										</TabsList>
										{INSTALL_OS.map((value) => (
											<TabsContent key={value} value={value}>
												<div className="relative">
													<pre className="max-h-40 overflow-auto whitespace-pre-wrap break-all rounded-md border bg-muted p-3 pr-11 text-xs leading-relaxed">
														<code
															data-testid={`admin-install-command-${value}`}
														>
															{installCommands[value]}
														</code>
													</pre>
													<Button
														type="button"
														variant="ghost"
														size="icon"
														data-testid="admin-install-copy"
														aria-label={t("Admin.CopyScript")}
														title={t("Admin.CopyScript")}
														className="absolute top-1.5 right-1.5 size-7 text-muted-foreground hover:bg-background/80 hover:text-foreground"
														onClick={() =>
															void handleCopy(
																`script-${value}`,
																installCommands[value],
															)
														}
													>
														{copied === `script-${value}` ? (
															<Check className="size-3.5" aria-hidden="true" />
														) : (
															<Copy className="size-3.5" aria-hidden="true" />
														)}
													</Button>
												</div>
											</TabsContent>
										))}
									</Tabs>
								</div>
								<div className="space-y-1.5">
									<Label>{t("Admin.AgentConfigLabel")}</Label>
									<div className="relative">
										<pre className="max-h-56 overflow-auto rounded-md border bg-muted p-3 pr-11 text-xs leading-relaxed">
											<code data-testid="admin-agent-toml">{snippet}</code>
										</pre>
										<Button
											type="button"
											variant="ghost"
											size="icon"
											aria-label={t("Admin.CopySnippet")}
											title={t("Admin.CopySnippet")}
											className="absolute top-1.5 right-1.5 size-7 text-muted-foreground hover:bg-background/80 hover:text-foreground"
											onClick={() => void handleCopy("snippet", snippet)}
										>
											{copied === "snippet" ? (
												<Check className="size-3.5" aria-hidden="true" />
											) : (
												<Copy className="size-3.5" aria-hidden="true" />
											)}
										</Button>
									</div>
								</div>
								<p
									role="status"
									aria-live="polite"
									className="min-h-4 text-xs text-muted-foreground"
								>
									{failed
										? t("Admin.CopyFailed")
										: copied
											? t("Admin.Copied")
											: null}
								</p>
							</div>
						</ScrollArea>
					</>
				) : null}
			</DialogContent>
		</Dialog>
	);
}
