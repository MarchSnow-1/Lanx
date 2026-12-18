// 机器详情对话框：拉取并展示单台节点的敏感硬件与网络信息，支持逐项一键复制
// Machine details dialog: fetches and displays sensitive hardware and network details for an agent with one-click copy per item

import { Check, ClipboardCopy } from "lucide-react";
import { useEffect, useState } from "react";
import { toast } from "sonner";
import { getAdminAgentDetail } from "@/admin/api/agents";
import {
	Dialog,
	DialogContent,
	DialogDescription,
	DialogHeader,
	DialogTitle,
} from "@/admin/components/ui/dialog";
import { adminRegionFlagCode, adminRegionLabel } from "@/admin/lib/region";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import { copyToClipboard, formatDateTime } from "@/admin/lib/utils";
import type { AdminAgent, AdminAgentDetail } from "@/admin/types/admin";

function InlineCopyIcon({ text }: { text: string }) {
	const { t } = useAdminTranslation();
	const [copied, setCopied] = useState(false);

	const handleCopy = async () => {
		const ok = await copyToClipboard(text);
		if (!ok) {
			toast.error(t("Admin.CopyFailed"));
			return;
		}
		setCopied(true);
		toast.success(t("Copied"));
		setTimeout(() => setCopied(false), 1500);
	};

	return (
		<button
			type="button"
			onClick={() => void handleCopy()}
			title={t("Copy")}
			aria-label={t("Copy")}
			className="-m-1.5 shrink-0 p-2.5 text-muted-foreground transition-colors hover:text-foreground"
		>
			{copied ? (
				<Check className="h-3.5 w-3.5 text-emerald-500" />
			) : (
				<ClipboardCopy className="h-3.5 w-3.5" />
			)}
		</button>
	);
}

function DetailRow({
	label,
	value,
	testId,
}: {
	label: string;
	value: string | null | undefined;
	testId?: string;
}) {
	const display = value?.trim() || "—";
	return (
		<div
			className="flex items-center justify-between gap-3 rounded-md border px-3 py-2 text-sm"
			data-testid={testId}
		>
			<div className="min-w-0">
				<p className="text-xs text-muted-foreground">{label}</p>
				<p className="break-all font-mono text-xs">{display}</p>
			</div>
			{value?.trim() ? <InlineCopyIcon text={value.trim()} /> : null}
		</div>
	);
}

function fallbackDetail(agent: AdminAgent): AdminAgentDetail {
	return {
		agent_id: agent.agent_id,
		hostname: agent.hostname,
		display_name: agent.display_name,
		os: agent.os,
		os_name: agent.os_name,
		os_version: agent.os_version,
		arch: agent.arch,
		cpu_model: agent.cpu_model,
		agent_version: agent.agent_version,
		region: agent.region,
		online: agent.online,
		last_seen_ms: agent.last_seen_ms,
		created_at_ms: agent.created_at_ms,
		egress_ipv4: agent.public_ip,
		egress_ipv6: null,
		interfaces: [],
	};
}

export function AgentDetailDialog({
	agent,
	open,
	onOpenChange,
}: {
	agent: AdminAgent | null;
	open: boolean;
	onOpenChange: (open: boolean) => void;
}) {
	const { t } = useAdminTranslation();
	const [detail, setDetail] = useState<AdminAgentDetail | null>(null);
	const [loading, setLoading] = useState(false);

	useEffect(() => {
		if (!open || !agent) {
			setDetail(null);
			return;
		}
		let cancelled = false;
		setLoading(true);
		setDetail(fallbackDetail(agent));
		void getAdminAgentDetail(agent.agent_id)
			.then((data) => {
				if (!cancelled) {
					setDetail(data);
				}
			})
			.catch(() => {
				// 接口不可用或未返回时保留列表行降级数据
				// Keep row fallback data when the detail endpoint is unavailable
			})
			.finally(() => {
				if (!cancelled) {
					setLoading(false);
				}
			});
		return () => {
			cancelled = true;
		};
	}, [open, agent]);

	const active = detail ?? (agent ? fallbackDetail(agent) : null);
	const osText = active
		? [active.os_name ?? active.os, active.os_version, active.arch]
				.filter(Boolean)
				.join(" ")
		: "";
	const regionText = active?.region
		? `${adminRegionFlagCode(active.region)} · ${adminRegionLabel(active.region, t)}`
		: "";

	return (
		<Dialog open={open} onOpenChange={onOpenChange}>
			<DialogContent
				className="max-h-[85vh] overflow-y-auto sm:max-w-2xl"
				data-testid="agent-detail-dialog"
			>
				<DialogHeader>
					<DialogTitle>{t("Admin.MachineDetails")}</DialogTitle>
					<DialogDescription>
						{active?.display_name ?? active?.hostname ?? active?.agent_id ?? ""}
					</DialogDescription>
				</DialogHeader>
				{active ? (
					<div className="space-y-4">
						{loading ? (
							<p className="text-xs text-muted-foreground">{t("Loading")}...</p>
						) : null}
						<div className="grid gap-2 sm:grid-cols-2">
							<DetailRow
								label={t("Admin.AgentId")}
								value={active.agent_id}
								testId="detail-agent-id"
							/>
							<DetailRow
								label={t("Hostname")}
								value={active.hostname}
								testId="detail-hostname"
							/>
							<DetailRow label={t("OS")} value={osText} testId="detail-os" />
							<DetailRow
								label={t("CPU")}
								value={active.cpu_model}
								testId="detail-cpu"
							/>
							<DetailRow
								label={t("Region")}
								value={regionText}
								testId="detail-region"
							/>
							<DetailRow
								label={t("Version")}
								value={active.agent_version}
								testId="detail-version"
							/>
							<DetailRow
								label={t("Admin.CreatedAt")}
								value={
									active.created_at_ms
										? formatDateTime(active.created_at_ms)
										: null
								}
								testId="detail-created-at"
							/>
							<DetailRow
								label={t("Admin.EgressIPv4")}
								value={active.egress_ipv4}
								testId="detail-egress-ipv4"
							/>
							<DetailRow
								label={t("Admin.EgressIPv6")}
								value={active.egress_ipv6}
								testId="detail-egress-ipv6"
							/>
						</div>
						<div className="space-y-2">
							<h3 className="text-sm font-medium">
								{t("Admin.NetworkInterfaces")}
							</h3>
							{active.interfaces.length === 0 ? (
								<p className="text-xs text-muted-foreground">
									{t("Admin.NoNetworkInterfaces")}
								</p>
							) : (
								<div className="space-y-2">
									{active.interfaces.map((nic) => (
										<div
											key={nic.name}
											className="space-y-2 rounded-md border p-3"
											data-testid={`detail-nic-${nic.name}`}
										>
											<div className="text-sm font-medium">{nic.name}</div>
											<div className="grid gap-2 sm:grid-cols-2">
												<DetailRow
													label={t("Admin.MacAddress")}
													value={nic.mac_address}
												/>
												{nic.ipv4_addrs.map((ip) => (
													<DetailRow
														key={`v4-${ip}`}
														label={t("Admin.InternalIPv4")}
														value={ip}
													/>
												))}
												{nic.ipv6_addrs.map((ip) => (
													<DetailRow
														key={`v6-${ip}`}
														label={t("Admin.InternalIPv6")}
														value={ip}
													/>
												))}
											</div>
										</div>
									))}
								</div>
							)}
						</div>
					</div>
				) : null}
			</DialogContent>
		</Dialog>
	);
}
