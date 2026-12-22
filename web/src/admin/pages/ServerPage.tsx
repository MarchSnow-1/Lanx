// 主机管理页：服务器列表布局，接 Lanx 的 Agent 列表、元数据编辑与凭据管理
// Server management page: server list layout wired to Lanx agent listing, metadata edits and credentials

import { Eraser, GripVertical, Info, Loader2, Plus } from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { toast } from "sonner";
import {
	clearAgentReports,
	createAdminAgent,
	deleteAdminAgent,
	fetchAdminAgents,
	fetchAgentInstall,
	rotateAdminAgent,
	updateAgentDisplayIndex,
} from "@/admin/api/agents";
import { AgentDetailDialog } from "@/admin/components/agent-detail-dialog";
import { AgentEditDialog } from "@/admin/components/agent-edit-dialog";
import {
	AgentTokenDialog,
	type IssuedCredentialState,
} from "@/admin/components/agent-token-dialog";
import {
	AlertDialog,
	AlertDialogAction,
	AlertDialogCancel,
	AlertDialogContent,
	AlertDialogDescription,
	AlertDialogFooter,
	AlertDialogHeader,
	AlertDialogTitle,
} from "@/admin/components/ui/alert-dialog";
import { Button, buttonVariants } from "@/admin/components/ui/button";
import { Checkbox } from "@/admin/components/ui/checkbox";
import {
	DropdownMenu,
	DropdownMenuContent,
	DropdownMenuItem,
	DropdownMenuTrigger,
} from "@/admin/components/ui/dropdown-menu";
import {
	Table,
	TableBody,
	TableCell,
	TableHead,
	TableHeader,
	TableRow,
} from "@/admin/components/ui/table";
import { IconButton } from "@/admin/components/xui/icon-button";
import { useAsyncResource } from "@/admin/hooks/useAsyncResource";
import { adminErrorMessage } from "@/admin/lib/errors";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import { cn } from "@/admin/lib/utils";
import type { AdminAgent } from "@/admin/types/admin";

// 若设置了显示名称则仅显示名称，未设置时在名称位置回退显示 ID
// Show only the display name when configured; fall back to the agent ID in that slot otherwise
function agentDisplayName(agent: AdminAgent): string {
	const name = agent.display_name?.trim();
	return name || agent.agent_id;
}

function systemLabel(agent: AdminAgent): string {
	const name = agent.os_name || agent.os || "";
	const version = agent.os_version ? ` ${agent.os_version}` : "";
	return `${name}${version}`.trim() || "-";
}

export default function ServerPage() {
	const { t } = useAdminTranslation();
	const loader = useCallback(
		(signal: AbortSignal) => fetchAdminAgents(signal),
		[],
	);
	const { data, loading, error, refresh } = useAsyncResource(loader);
	const allAgents = useMemo(() => data ?? [], [data]);
	const [filter, setFilter] = useState("");
	const [weightOverrides, setWeightOverrides] = useState<Map<
		string,
		number
	> | null>(null);
	const [dragArmedId, setDragArmedId] = useState<string | null>(null);
	const [draggingId, setDraggingId] = useState<string | null>(null);
	const [dragOverId, setDragOverId] = useState<string | null>(null);
	const [reordering, setReordering] = useState(false);

	// 动态刷新：每 5 秒静默重载列表，拖拽或保存权重期间暂停避免跳行
	// Dynamic refresh: silently reload the list every 5s, skipping ticks while dragging or saving weights
	useEffect(() => {
		const timer = window.setInterval(() => {
			if (!draggingId && !reordering) refresh();
		}, 5000);
		return () => window.clearInterval(timer);
	}, [refresh, draggingId, reordering]);

	useEffect(() => {
		if (!dragArmedId) return;
		const reset = () => setDragArmedId(null);
		window.addEventListener("pointerup", reset);
		return () => window.removeEventListener("pointerup", reset);
	}, [dragArmedId]);

	const filterOptions = useMemo(() => {
		const groups = new Set<string>();
		const tags = new Set<string>();
		for (const a of allAgents) {
			if (a.group_name) groups.add(a.group_name);
			for (const tag of a.tags) tags.add(tag);
		}
		return { groups: [...groups].sort(), tags: [...tags].sort() };
	}, [allAgents]);

	const effectiveWeight = useCallback(
		(agent: AdminAgent) =>
			weightOverrides?.get(agent.agent_id) ?? agent.display_index ?? 0,
		[weightOverrides],
	);

	const agents = useMemo(() => {
		const list = allAgents.filter((a) => {
			if (!filter) return true;
			if (filter.startsWith("g:")) return a.group_name === filter.slice(2);
			return a.tags.includes(filter.slice(2));
		});
		const created = (a: AdminAgent) => a.created_at_ms ?? 0;
		return [...list].sort((a, b) => {
			let r = effectiveWeight(b) - effectiveWeight(a);
			if (r === 0) r = created(a) - created(b);
			if (r === 0) r = a.agent_id.localeCompare(b.agent_id);
			return r;
		});
	}, [allAgents, filter, effectiveWeight]);
	const canDrag = !filter && !reordering;
	const [selected, setSelected] = useState<Set<string>>(new Set());
	const [creating, setCreating] = useState(false);
	const [issued, setIssued] = useState<IssuedCredentialState | null>(null);
	const [pendingRotate, setPendingRotate] = useState<AdminAgent | null>(null);
	const [pendingDelete, setPendingDelete] = useState<AdminAgent | null>(null);
	const [clearHistoryOpen, setClearHistoryOpen] = useState(false);
	const [detailAgent, setDetailAgent] = useState<AdminAgent | null>(null);
	const [installingAgentId, setInstallingAgentId] = useState<string | null>(
		null,
	);
	const [actionPending, setActionPending] = useState(false);

	useEffect(() => {
		if (!error) return;
		toast(t("Error"), {
			description: adminErrorMessage(error),
		});
	}, [error, t]);

	// 列表刷新后移除已经不存在的勾选项，避免批量操作落到旧主键上
	// Drop selected ids that no longer exist after a refresh so bulk actions target only current agents
	useEffect(() => {
		setSelected((current) => {
			const available = new Set(agents.map((agent) => agent.agent_id));
			let changed = false;
			const next = new Set<string>();
			for (const id of current) {
				if (available.has(id)) next.add(id);
				else changed = true;
			}
			return changed ? next : current;
		});
	}, [agents]);

	const allSelected = agents.length > 0 && selected.size === agents.length;
	const someSelected = selected.size > 0 && !allSelected;

	const toggleAll = (checked: boolean | "indeterminate") => {
		if (checked === true) {
			setSelected(new Set(agents.map((agent) => agent.agent_id)));
		} else {
			setSelected(new Set());
		}
	};

	const toggleOne = (agentId: string, checked: boolean | "indeterminate") => {
		setSelected((current) => {
			const next = new Set(current);
			if (checked === true) next.add(agentId);
			else next.delete(agentId);
			return next;
		});
	};

	const clearDragState = () => {
		setDragArmedId(null);
		setDraggingId(null);
		setDragOverId(null);
	};

	const handleDropOn = async (targetId: string) => {
		const sourceId = draggingId;
		clearDragState();
		if (!canDrag || !sourceId || sourceId === targetId) return;
		const fromIndex = agents.findIndex((item) => item.agent_id === sourceId);
		const toIndex = agents.findIndex((item) => item.agent_id === targetId);
		if (fromIndex < 0 || toIndex < 0) return;
		const nextOrder = [...agents];
		const [moved] = nextOrder.splice(fromIndex, 1);
		nextOrder.splice(toIndex, 0, moved);

		const nextWeights = new Map<string, number>();
		const changed: Array<{ agentId: string; displayIndex: number }> = [];
		const total = nextOrder.length;
		for (let i = 0; i < total; i += 1) {
			const agent = nextOrder[i];
			const weight = total - i;
			nextWeights.set(agent.agent_id, weight);
			if ((agent.display_index ?? 0) !== weight) {
				changed.push({ agentId: agent.agent_id, displayIndex: weight });
			}
		}
		if (changed.length === 0) return;
		setWeightOverrides(nextWeights);
		setReordering(true);
		try {
			await Promise.all(
				changed.map((item) =>
					updateAgentDisplayIndex(item.agentId, item.displayIndex),
				),
			);
			toast.success(t("Admin.OrderSaved"));
			setWeightOverrides(null);
			refresh();
		} catch (caught) {
			setWeightOverrides(null);
			toast(t("Error"), {
				description: adminErrorMessage(caught),
			});
		} finally {
			setReordering(false);
		}
	};

	const handleCreate = async () => {
		if (creating) return;
		setCreating(true);
		try {
			const credential = await createAdminAgent();
			setIssued({ mode: "created", credential });
			toast(t("Admin.AgentCreated"));
			refresh();
		} catch (caught) {
			toast(t("Error"), {
				description: adminErrorMessage(caught),
			});
		} finally {
			setCreating(false);
		}
	};

	const handleRotate = async () => {
		if (!pendingRotate || actionPending) return;
		setActionPending(true);
		try {
			const credential = await rotateAdminAgent(pendingRotate.agent_id);
			setIssued({ mode: "rotated", credential });
			toast(t("Admin.AgentRotated"));
			refresh();
		} catch (caught) {
			toast(t("Error"), {
				description: adminErrorMessage(caught),
			});
		} finally {
			setActionPending(false);
			setPendingRotate(null);
		}
	};

	const handleClearHistory = async () => {
		if (actionPending) return;
		setActionPending(true);
		try {
			const deleted = await clearAgentReports();
			toast(t("Admin.ServerHistoryCleared", { count: deleted }));
		} catch (caught) {
			toast(t("Error"), {
				description: adminErrorMessage(caught),
			});
		} finally {
			setActionPending(false);
			setClearHistoryOpen(false);
		}
	};

	const handleDelete = async () => {
		if (!pendingDelete || actionPending) return;
		setActionPending(true);
		try {
			await deleteAdminAgent(pendingDelete.agent_id);
			toast(t("Admin.AgentDeleted"));
			setSelected((current) => {
				const next = new Set(current);
				next.delete(pendingDelete.agent_id);
				return next;
			});
			refresh();
		} catch (caught) {
			toast(t("Error"), {
				description: adminErrorMessage(caught),
			});
		} finally {
			setActionPending(false);
			setPendingDelete(null);
		}
	};

	const handleInstall = async (agent: AdminAgent) => {
		if (installingAgentId) return;
		setInstallingAgentId(agent.agent_id);
		try {
			const credential = await fetchAgentInstall(agent.agent_id);
			setIssued({ mode: "install", credential });
		} catch (caught) {
			toast(t("Error"), {
				description: adminErrorMessage(caught),
			});
		} finally {
			setInstallingAgentId(null);
		}
	};

	return (
		<div className="px-3">
			<div className="flex flex-col sm:flex-row sm:items-center justify-between w-full gap-3 mt-6 mb-4">
				<h1 className="text-3xl font-bold tracking-tight">{t("Server")}</h1>
				<div className="flex gap-2 flex-wrap shrink-0 items-center">
					<select
						data-testid="admin-agent-filter"
						aria-label="Filter"
						value={filter}
						onChange={(e) => setFilter(e.target.value)}
						className={`h-10 rounded-lg border bg-transparent px-3 text-sm outline-none focus-visible:ring-1 focus-visible:ring-ring ${filter ? "" : "text-muted-foreground"}`}
					>
						<option value="">{t("Admin.AllGroupsTags")}</option>
						{filterOptions.groups.map((g) => (
							<option key={`g:${g}`} value={`g:${g}`}>
								{t("Admin.Group")}: {g}
							</option>
						))}
						{filterOptions.tags.map((g) => (
							<option key={`t:${g}`} value={`t:${g}`}>
								{t("Admin.Tags")}: {g}
							</option>
						))}
					</select>
					<Button
						type="button"
						variant="outline"
						data-testid="admin-clear-server-history"
						disabled={actionPending}
						onClick={() => setClearHistoryOpen(true)}
						className="h-10 rounded-lg"
					>
						<Eraser aria-hidden="true" />
						<span>{t("Admin.ClearServerHistory")}</span>
					</Button>
					<Button
						type="button"
						data-testid="admin-create-agent"
						disabled={creating}
						onClick={() => void handleCreate()}
						className="shadow-[inset_0_1px_0_rgba(255,255,255,0.2)] bg-blue-700 text-white hover:bg-blue-600 dark:hover:bg-blue-800 rounded-lg"
					>
						{creating ? (
							<Loader2 className="animate-spin" aria-hidden="true" />
						) : (
							<Plus aria-hidden="true" />
						)}
						<span>{t("Admin.CreateAgent")}</span>
					</Button>
				</div>
			</div>
			<div className="rounded-md border overflow-x-auto">
				<Table className="min-w-[1440px]" data-testid="admin-agents-table">
					<TableHeader className="sticky top-0 bg-background z-10">
						<TableRow>
							<TableHead
								className="w-8 px-2"
								aria-label={t("Admin.DragToReorder")}
							/>
							<TableHead className="text-sm">
								<Checkbox
									checked={
										allSelected ? true : someSelected ? "indeterminate" : false
									}
									onCheckedChange={toggleAll}
									aria-label={t("Admin.SelectAll")}
								/>
							</TableHead>
							<TableHead className="whitespace-nowrap text-sm">
								{t("Name")}
							</TableHead>
							<TableHead className="whitespace-nowrap text-sm">
								{t("Admin.Status")}
							</TableHead>
							<TableHead className="whitespace-nowrap text-sm">
								{t("Admin.Group")}
							</TableHead>
							<TableHead className="whitespace-nowrap text-sm">
								{t("Admin.Tags")}
							</TableHead>
							<TableHead className="whitespace-nowrap text-sm">
								{t("Admin.Region")}
							</TableHead>
							<TableHead className="whitespace-nowrap text-sm">IP</TableHead>
							<TableHead className="whitespace-nowrap text-sm">
								{t("Admin.OS")}
							</TableHead>
							<TableHead className="whitespace-nowrap text-sm">
								{t("Admin.CPU")}
							</TableHead>
							<TableHead className="whitespace-nowrap text-sm">
								{t("Admin.AgentVersion")}
							</TableHead>
							<TableHead className="whitespace-nowrap text-sm">
								{t("HideForGuest")}
							</TableHead>
							<TableHead className="whitespace-nowrap text-sm">
								{t("Admin.PrivateNote")}
							</TableHead>
							<TableHead className="whitespace-nowrap text-sm">
								{t("Admin.PublicNoteLabel")}
							</TableHead>
							<TableHead className="whitespace-nowrap text-sm">
								{t("Actions")}
							</TableHead>
						</TableRow>
					</TableHeader>
					<TableBody>
						{loading && agents.length === 0 ? (
							<TableRow>
								<TableCell colSpan={15} className="h-24 text-center">
									{t("Loading")}...
								</TableCell>
							</TableRow>
						) : agents.length ? (
							agents.map((agent) => (
								<TableRow
									key={agent.agent_id}
									data-state={selected.has(agent.agent_id) && "selected"}
									data-testid={`admin-agent-row-${agent.agent_id}`}
									draggable={canDrag && dragArmedId === agent.agent_id}
									onDragStart={(event) => {
										if (!canDrag) {
											event.preventDefault();
											return;
										}
										setDraggingId(agent.agent_id);
										event.dataTransfer?.setData("text/plain", agent.agent_id);
										if (event.dataTransfer) {
											event.dataTransfer.effectAllowed = "move";
										}
									}}
									onDragOver={(event) => {
										if (
											!canDrag ||
											!draggingId ||
											draggingId === agent.agent_id
										) {
											return;
										}
										event.preventDefault();
										if (event.dataTransfer) {
											event.dataTransfer.dropEffect = "move";
										}
										if (dragOverId !== agent.agent_id) {
											setDragOverId(agent.agent_id);
										}
									}}
									onDrop={(event) => {
										if (!canDrag || !draggingId) return;
										event.preventDefault();
										void handleDropOn(agent.agent_id);
									}}
									onDragEnd={clearDragState}
									className={cn(
										draggingId === agent.agent_id && "opacity-50",
										dragOverId === agent.agent_id &&
											draggingId !== agent.agent_id &&
											"border-t-2 border-t-primary bg-accent/40",
									)}
								>
									<TableCell className="w-8 px-2">
										<button
											type="button"
											data-testid={`admin-agent-drag-${agent.agent_id}`}
											aria-label={t("Admin.DragToReorder")}
											title={
												canDrag
													? t("Admin.DragToReorder")
													: t("Admin.DragDisabledHint")
											}
											disabled={!canDrag}
											onPointerDown={() => {
												if (canDrag) setDragArmedId(agent.agent_id);
											}}
											className={cn(
												"inline-flex size-6 items-center justify-center rounded text-muted-foreground transition-colors",
												canDrag
													? "cursor-grab hover:bg-muted hover:text-foreground active:cursor-grabbing"
													: "cursor-not-allowed opacity-40",
											)}
										>
											<GripVertical className="size-4" aria-hidden="true" />
										</button>
									</TableCell>
									<TableCell className="text-xsm">
										<Checkbox
											checked={selected.has(agent.agent_id)}
											onCheckedChange={(checked) =>
												toggleOne(agent.agent_id, checked)
											}
											aria-label={t("Admin.SelectRow")}
										/>
									</TableCell>
									<TableCell className="text-xsm">
										<div className="max-w-24 whitespace-normal break-words">
											{agentDisplayName(agent)}
										</div>
									</TableCell>
									<TableCell className="whitespace-nowrap text-xsm">
										{agent.online ? t("Admin.Online") : t("Admin.Offline")}
									</TableCell>
									<TableCell className="text-xsm">
										<div className="max-w-24 whitespace-normal break-words">
											{agent.group_name || "-"}
										</div>
									</TableCell>
									<TableCell className="text-xsm">
										<div className="max-w-32 whitespace-normal break-words">
											{agent.tags.length ? agent.tags.join(", ") : "-"}
										</div>
									</TableCell>
									<TableCell className="whitespace-nowrap text-xsm">
										{agent.region?.trim() || "-"}
									</TableCell>
									<TableCell className="text-xsm">
										<div className="max-w-28 whitespace-normal break-words">
											{agent.public_ip || "-"}
										</div>
									</TableCell>
									<TableCell className="text-xsm">
										<div className="max-w-32 whitespace-normal break-words">
											{systemLabel(agent)}
										</div>
									</TableCell>
									<TableCell className="text-xsm">
										<div className="max-w-32 whitespace-normal break-words">
											{agent.cpu_model || "-"}
										</div>
									</TableCell>
									<TableCell className="whitespace-nowrap text-xsm">
										{agent.agent_version || t("Unknown")}
									</TableCell>
									<TableCell className="whitespace-nowrap text-xsm">
										{agent.hide_for_guest ? t("Admin.Yes") : t("Admin.No")}
									</TableCell>
									<TableCell className="text-xsm">
										<div className="max-w-28 whitespace-normal break-words">
											{agent.note || "-"}
										</div>
									</TableCell>
									<TableCell className="text-xsm">
										<div className="max-w-28 whitespace-normal break-words">
											{agent.public_note || "-"}
										</div>
									</TableCell>
									<TableCell className="text-xsm">
										<div className="flex items-center gap-1">
											<AgentEditDialog agent={agent} onSaved={refresh} />
											{/* 非模态菜单避免与随后打开的模态确认框争抢 body 的 pointer-events */}
											{/* A non-modal menu avoids fighting the modal confirmation dialog over body pointer-events */}
											<DropdownMenu modal={false}>
												<DropdownMenuTrigger asChild>
													<IconButton
														icon="more"
														variant="ghost"
														aria-label={t("Admin.MoreActions")}
													/>
												</DropdownMenuTrigger>
												<DropdownMenuContent align="end">
													<DropdownMenuItem
														onSelect={() => setPendingRotate(agent)}
													>
														{t("Admin.RotateCredential")}
													</DropdownMenuItem>
													<DropdownMenuItem
														disabled={installingAgentId === agent.agent_id}
														onSelect={() => void handleInstall(agent)}
													>
														{t("Admin.GetInstallLink")}
													</DropdownMenuItem>
													<DropdownMenuItem
														onSelect={() => setPendingDelete(agent)}
													>
														{t("Admin.DeleteAgent")}
													</DropdownMenuItem>
												</DropdownMenuContent>
											</DropdownMenu>
											<Button
												type="button"
												variant="ghost"
												size="icon"
												data-testid={`agent-detail-${agent.agent_id}`}
												aria-label={t("Admin.MachineDetails")}
												onClick={() => setDetailAgent(agent)}
											>
												<Info className="h-4 w-4" />
											</Button>
										</div>
									</TableCell>
								</TableRow>
							))
						) : (
							<TableRow>
								<TableCell colSpan={15} className="h-24 text-center">
									{t("NoResults")}
								</TableCell>
							</TableRow>
						)}
					</TableBody>
				</Table>
			</div>
			<AgentTokenDialog
				issued={issued}
				onClose={() => setIssued(null)}
				onAgentUpdated={refresh}
			/>
			<AgentDetailDialog
				agent={detailAgent}
				open={detailAgent !== null}
				onOpenChange={(next) => {
					if (!next) setDetailAgent(null);
				}}
			/>
			<AlertDialog
				open={pendingRotate !== null}
				onOpenChange={(next) => {
					if (!next) setPendingRotate(null);
				}}
			>
				<AlertDialogContent className="sm:max-w-lg">
					<AlertDialogHeader>
						<AlertDialogTitle>{t("Admin.RotateCredential")}</AlertDialogTitle>
						<AlertDialogDescription>
							{t("Admin.ConfirmRotate")}
						</AlertDialogDescription>
					</AlertDialogHeader>
					<AlertDialogFooter>
						<AlertDialogCancel>{t("Close")}</AlertDialogCancel>
						<AlertDialogAction
							className={buttonVariants({
								variant: "destructive",
								className: "text-white",
							})}
							onClick={(event) => {
								event.preventDefault();
								void handleRotate();
							}}
						>
							{t("Confirm")}
						</AlertDialogAction>
					</AlertDialogFooter>
				</AlertDialogContent>
			</AlertDialog>
			<AlertDialog
				open={pendingDelete !== null}
				onOpenChange={(next) => {
					if (!next) setPendingDelete(null);
				}}
			>
				<AlertDialogContent className="sm:max-w-lg">
					<AlertDialogHeader>
						<AlertDialogTitle>{t("Admin.DeleteAgent")}</AlertDialogTitle>
						<AlertDialogDescription>
							{t("Admin.ConfirmDeleteAgent")}
						</AlertDialogDescription>
					</AlertDialogHeader>
					<AlertDialogFooter>
						<AlertDialogCancel>{t("Close")}</AlertDialogCancel>
						<AlertDialogAction
							className={buttonVariants({
								variant: "destructive",
								className: "text-white",
							})}
							onClick={(event) => {
								event.preventDefault();
								void handleDelete();
							}}
						>
							{t("Confirm")}
						</AlertDialogAction>
					</AlertDialogFooter>
				</AlertDialogContent>
			</AlertDialog>
			<AlertDialog open={clearHistoryOpen} onOpenChange={setClearHistoryOpen}>
				<AlertDialogContent className="sm:max-w-lg">
					<AlertDialogHeader>
						<AlertDialogTitle>{t("Admin.ClearServerHistory")}</AlertDialogTitle>
						<AlertDialogDescription>
							{t("Admin.ConfirmClearServerHistory")}
						</AlertDialogDescription>
					</AlertDialogHeader>
					<AlertDialogFooter>
						<AlertDialogCancel>{t("Close")}</AlertDialogCancel>
						<AlertDialogAction
							data-testid="admin-clear-server-history-confirm"
							className={buttonVariants({
								variant: "destructive",
								className: "text-white",
							})}
							onClick={(event) => {
								event.preventDefault();
								void handleClearHistory();
							}}
						>
							{t("Confirm")}
						</AlertDialogAction>
					</AlertDialogFooter>
				</AlertDialogContent>
			</AlertDialog>
		</div>
	);
}
