// 通知管理页：集成通知渠道（Bark / 自定义 Webhook）、通知组与告警规则的完整增删改查及测试发送
// Notification management page: integrates CRUD and test delivery for channels (Bark / Custom Webhook), notification groups, and alert rules

import { Copy, Pencil, Send, Trash2 } from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { toast } from "sonner";
import { fetchAdminAgents } from "@/admin/api/agents";
import { fetchAdminGroups } from "@/admin/api/groups";
import {
	deleteAlertRule,
	deleteNotificationChannel,
	deleteNotificationGroup,
	fetchAlertRules,
	fetchNotificationChannels,
	fetchNotificationGroups,
	saveAlertRule,
	saveNotificationChannel,
	saveNotificationGroup,
	testNotificationChannel,
} from "@/admin/api/notifications";
import { fetchAdminServices } from "@/admin/api/services";
import type { MultiSelectOption } from "@/admin/components/multi-select";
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
import { Switch } from "@/admin/components/ui/switch";
import {
	Table,
	TableBody,
	TableCell,
	TableHead,
	TableHeader,
	TableRow,
} from "@/admin/components/ui/table";
import {
	Tabs,
	TabsContent,
	TabsList,
	TabsTrigger,
} from "@/admin/components/ui/tabs";
import { IconButton } from "@/admin/components/xui/icon-button";
import { adminErrorMessage } from "@/admin/lib/errors";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import type {
	AlertRule,
	BarkChannelConfig,
	NotificationChannel,
	NotificationChannelKind,
	NotificationGroup,
	WebhookChannelConfig,
} from "@/admin/types/admin";
import { ChannelDialog } from "./notifications/ChannelDialog";
import { GroupDialog } from "./notifications/GroupDialog";
import { RuleDialog } from "./notifications/RuleDialog";
import {
	type AlertRuleCondition,
	type AlertRuleConditionType,
	formatRuleSummary,
	type RuleLogic,
} from "./notifications/rule-helpers";

export type NotificationTab = "channels" | "groups" | "rules";

export default function NotificationPage({
	defaultTab = "channels",
}: {
	defaultTab?: NotificationTab;
}) {
	const { t } = useAdminTranslation();
	const [activeTab, setActiveTab] = useState<NotificationTab>(defaultTab);
	const [channels, setChannels] = useState<NotificationChannel[]>([]);
	const [groups, setGroups] = useState<NotificationGroup[]>([]);
	const [rules, setRules] = useState<AlertRule[]>([]);
	const [agentOptions, setAgentOptions] = useState<MultiSelectOption[]>([]);
	const [groupOptions, setGroupOptions] = useState<MultiSelectOption[]>([]);
	const [serviceOptions, setServiceOptions] = useState<MultiSelectOption[]>([]);
	const [testingId, setTestingId] = useState<string | null>(null);
	const [selected, setSelected] = useState<Set<string>>(new Set());
	const [deleteTargets, setDeleteTargets] = useState<string[] | null>(null);
	const [bulkDeleting, setBulkDeleting] = useState(false);

	// 渠道弹窗状态
	// Channel dialog state
	const [channelOpen, setChannelOpen] = useState(false);
	const [editingChannelId, setEditingChannelId] = useState<
		string | undefined
	>();
	const [channelName, setChannelName] = useState("");
	const [channelKind, setChannelKind] =
		useState<NotificationChannelKind>("bark");
	const [channelEnabled, setChannelEnabled] = useState(true);
	const [barkUrl, setBarkUrl] = useState("https://api.day.app");
	const [barkDeviceKey, setBarkDeviceKey] = useState("");
	const [barkSound, setBarkSound] = useState("");
	const [barkGroup, setBarkGroup] = useState("");
	const [barkIcon, setBarkIcon] = useState("");
	const [barkLevel, setBarkLevel] = useState("active");
	const [webhookUrl, setWebhookUrl] = useState("");
	const [webhookMethod, setWebhookMethod] = useState<"POST" | "GET" | "PUT">(
		"POST",
	);
	const [webhookHeaders, setWebhookHeaders] = useState("{}");
	const [webhookBody, setWebhookBody] = useState(
		'{"title":"{{title}}","message":"{{message}}"}',
	);

	// 通知组弹窗状态
	// Notification group dialog state
	const [groupOpen, setGroupOpen] = useState(false);
	const [editingGroupId, setEditingGroupId] = useState<string | undefined>();
	const [groupName, setGroupName] = useState("");
	const [groupChannelIds, setGroupChannelIds] = useState<string[]>([]);

	// 告警规则弹窗状态
	// Alert rule dialog state
	const [ruleOpen, setRuleOpen] = useState(false);
	const [editingRuleId, setEditingRuleId] = useState<string | undefined>();
	const [ruleName, setRuleName] = useState("");
	const [ruleEnabled, setRuleEnabled] = useState(true);
	const [ruleLogic, setRuleLogic] = useState<RuleLogic>("and");
	const [ruleConditions, setRuleConditions] = useState<AlertRuleCondition[]>([
		{ rule_type: "agent_offline", params: {} },
	]);
	const [ruleScopeGroups, setRuleScopeGroups] = useState<string[]>([]);
	const [ruleScopeAgents, setRuleScopeAgents] = useState<string[]>([]);
	const [ruleScopeServices, setRuleScopeServices] = useState<string[]>([]);
	const [ruleNotifGroupId, setRuleNotifGroupId] = useState("");
	const [ruleCooldown, setRuleCooldown] = useState("300");
	const [ruleNotifyRecovery, setRuleNotifyRecovery] = useState(true);

	useEffect(() => {
		setActiveTab(defaultTab);
	}, [defaultTab]);

	const reloadAll = useCallback(async () => {
		try {
			const [ch, gr, ru, agents, serverGroups, services] = await Promise.all([
				fetchNotificationChannels(),
				fetchNotificationGroups(),
				fetchAlertRules(),
				fetchAdminAgents().catch(() => []),
				fetchAdminGroups().catch(() => []),
				fetchAdminServices().catch(() => []),
			]);
			setChannels(ch);
			setGroups(gr);
			setRules(ru);
			setAgentOptions(
				agents.map((a) => ({
					value: a.agent_id,
					label: a.display_name || a.hostname || a.agent_id,
				})),
			);
			setGroupOptions(
				serverGroups.map((g) => ({ value: g.name, label: g.name })),
			);
			setServiceOptions(services.map((s) => ({ value: s.id, label: s.name })));
		} catch {
			toast.error(t("Admin.LoadFailed"));
		}
	}, [t]);

	useEffect(() => {
		void reloadAll();
	}, [reloadAll]);

	const activeIds = useMemo(
		() =>
			activeTab === "channels"
				? channels.map((channel) => channel.id)
				: activeTab === "groups"
					? groups.map((group) => group.id)
					: rules.map((rule) => rule.id),
		[activeTab, channels, groups, rules],
	);
	const allSelected =
		activeIds.length > 0 && selected.size === activeIds.length;
	const someSelected = selected.size > 0 && !allSelected;

	useEffect(() => {
		setSelected((current) => {
			const available = new Set(activeIds);
			let changed = false;
			const next = new Set<string>();
			for (const id of current) {
				if (available.has(id)) next.add(id);
				else changed = true;
			}
			return changed ? next : current;
		});
	}, [activeIds]);

	const toggleAll = (checked: boolean | "indeterminate") => {
		if (checked === true) {
			setSelected(new Set(activeIds));
		} else {
			setSelected(new Set());
		}
	};

	const toggleOne = (id: string, checked: boolean | "indeterminate") => {
		setSelected((current) => {
			const next = new Set(current);
			if (checked === true) next.add(id);
			else next.delete(id);
			return next;
		});
	};

	const requestBulkDelete = () => {
		if (selected.size < 1) {
			toast(t("Error"), { description: t("Results.NoRowsAreSelected") });
			return;
		}
		setDeleteTargets([...selected]);
	};

	const handleBulkDelete = async () => {
		if (!deleteTargets || bulkDeleting) return;
		setBulkDeleting(true);
		let failed = false;
		for (const id of deleteTargets) {
			try {
				if (activeTab === "channels") {
					await deleteNotificationChannel(id);
				} else if (activeTab === "groups") {
					await deleteNotificationGroup(id);
				} else {
					await deleteAlertRule(id);
				}
				setSelected((current) => {
					const next = new Set(current);
					next.delete(id);
					return next;
				});
			} catch (caught) {
				failed = true;
				toast(t("Error"), {
					description: adminErrorMessage(caught),
				});
			}
		}
		setBulkDeleting(false);
		setDeleteTargets(null);
		if (!failed) toast(t("Success"));
		await reloadAll();
	};

	const openNewChannel = () => {
		setEditingChannelId(undefined);
		setChannelName("");
		setChannelKind("bark");
		setChannelEnabled(true);
		setBarkUrl("https://api.day.app");
		setBarkDeviceKey("");
		setBarkSound("");
		setBarkGroup("");
		setBarkIcon("");
		setBarkLevel("active");
		setWebhookUrl("");
		setWebhookMethod("POST");
		setWebhookHeaders("{}");
		setWebhookBody('{"title":"{{title}}","message":"{{message}}"}');
		setChannelOpen(true);
	};

	const openEditChannel = (ch: NotificationChannel) => {
		setEditingChannelId(ch.id);
		setChannelName(ch.name);
		setChannelKind(ch.kind);
		setChannelEnabled(ch.enabled);
		if (ch.kind === "bark") {
			const cfg = ch.config as BarkChannelConfig;
			setBarkUrl(cfg.url ?? "https://api.day.app");
			setBarkDeviceKey(cfg.device_key ?? "");
			setBarkSound(cfg.sound ?? "");
			setBarkGroup(cfg.group ?? "");
			setBarkIcon(cfg.icon ?? "");
			setBarkLevel(cfg.level ?? "active");
		} else {
			const cfg = ch.config as WebhookChannelConfig;
			setWebhookUrl(cfg.url ?? "");
			setWebhookMethod(cfg.method ?? "POST");
			setWebhookHeaders(JSON.stringify(cfg.headers ?? {}, null, 2));
			setWebhookBody(cfg.body_template ?? "");
		}
		setChannelOpen(true);
	};

	const handleSaveChannel = async () => {
		if (!channelName.trim()) {
			toast.error(t("Admin.NameRequired"));
			return;
		}
		let config: BarkChannelConfig | WebhookChannelConfig;
		if (channelKind === "bark") {
			config = {
				url: barkUrl.trim() || "https://api.day.app",
				device_key: barkDeviceKey.trim(),
				sound: barkSound.trim() || undefined,
				group: barkGroup.trim() || undefined,
				icon: barkIcon.trim() || undefined,
				level: barkLevel.trim() || undefined,
			};
		} else {
			let parsedHeaders: Record<string, string> = {};
			try {
				parsedHeaders = webhookHeaders.trim()
					? (JSON.parse(webhookHeaders) as Record<string, string>)
					: {};
			} catch {
				toast.error(t("Admin.InvalidJson"));
				return;
			}
			config = {
				url: webhookUrl.trim(),
				method: webhookMethod,
				headers: parsedHeaders,
				body_template: webhookBody,
			};
		}
		try {
			await saveNotificationChannel({
				id: editingChannelId,
				name: channelName.trim(),
				kind: channelKind,
				enabled: channelEnabled,
				config,
			});
			setChannelOpen(false);
			toast.success(t("Admin.Saved"));
			await reloadAll();
		} catch {
			toast.error(t("Admin.SaveFailed"));
		}
	};

	const handleTestChannel = async (id: string) => {
		setTestingId(id);
		try {
			const res = await testNotificationChannel(id);
			if (res.ok) {
				const message =
					res.message && res.message.trim().toLowerCase() !== "ok"
						? res.message
						: t("Admin.TestSendSuccess");
				toast.success(message);
			} else {
				toast.error(res.message || t("Admin.TestSendFailed"));
			}
		} catch {
			toast.error(t("Admin.TestSendFailed"));
		} finally {
			setTestingId(null);
		}
	};

	const openNewGroup = () => {
		setEditingGroupId(undefined);
		setGroupName("");
		setGroupChannelIds([]);
		setGroupOpen(true);
	};

	const copyName = (name: string) => `${name} (copy)`;

	const handleCopyChannel = async (channel: NotificationChannel) => {
		try {
			await saveNotificationChannel({
				name: copyName(channel.name),
				kind: channel.kind,
				enabled: channel.enabled,
				config: channel.config,
			});
			toast.success(t("Admin.Saved"));
			await reloadAll();
		} catch {
			toast.error(t("Admin.SaveFailed"));
		}
	};

	const handleCopyGroup = async (group: NotificationGroup) => {
		try {
			await saveNotificationGroup({
				name: copyName(group.name),
				channel_ids: group.channel_ids,
			});
			toast.success(t("Admin.Saved"));
			await reloadAll();
		} catch {
			toast.error(t("Admin.SaveFailed"));
		}
	};

	const openEditGroup = (group: NotificationGroup) => {
		setEditingGroupId(group.id);
		setGroupName(group.name);
		setGroupChannelIds(group.channel_ids);
		setGroupOpen(true);
	};

	const handleSaveGroup = async () => {
		if (!groupName.trim()) {
			toast.error(t("Admin.NameRequired"));
			return;
		}
		try {
			await saveNotificationGroup({
				id: editingGroupId,
				name: groupName.trim(),
				channel_ids: groupChannelIds,
			});
			setGroupOpen(false);
			toast.success(t("Admin.Saved"));
			await reloadAll();
		} catch {
			toast.error(t("Admin.SaveFailed"));
		}
	};

	const openNewRule = () => {
		setEditingRuleId(undefined);
		setRuleName("");
		setRuleEnabled(true);
		setRuleLogic("and");
		setRuleConditions([{ rule_type: "agent_offline", params: {} }]);
		setRuleScopeGroups([]);
		setRuleScopeAgents([]);
		setRuleScopeServices([]);
		setRuleNotifGroupId(groups[0]?.id ?? "");
		setRuleCooldown("300");
		setRuleNotifyRecovery(true);
		setRuleOpen(true);
	};

	const openEditRule = (rule: AlertRule) => {
		setEditingRuleId(rule.id);
		setRuleName(rule.name);
		setRuleEnabled(rule.enabled);
		if (
			rule.rule_type === "composite" &&
			Array.isArray(rule.params?.conditions) &&
			rule.params.conditions.length > 0
		) {
			setRuleLogic(rule.params.logic === "or" ? "or" : "and");
			setRuleConditions(
				(rule.params.conditions as AlertRuleCondition[]).map((c) => ({
					rule_type: c.rule_type,
					params: { ...(c.params ?? {}) },
				})),
			);
		} else {
			setRuleLogic("and");
			setRuleConditions([
				{
					rule_type: rule.rule_type as AlertRuleConditionType,
					params: { ...(rule.params ?? {}) },
				},
			]);
		}
		setRuleScopeGroups(rule.scope_groups ?? []);
		setRuleScopeAgents(rule.scope_agents ?? []);
		setRuleScopeServices(rule.scope_services ?? []);
		setRuleNotifGroupId(rule.notification_group_id);
		setRuleCooldown(String(rule.cooldown_seconds ?? 300));
		setRuleNotifyRecovery(rule.notify_recovery);
		setRuleOpen(true);
	};

	const handleSaveRule = async () => {
		if (!ruleName.trim()) {
			toast.error(t("Admin.NameRequired"));
			return;
		}
		try {
			await saveAlertRule({
				id: editingRuleId,
				name: ruleName.trim(),
				enabled: ruleEnabled,
				rule_type: "composite",
				params: {
					logic: ruleLogic,
					conditions: ruleConditions,
				},
				scope_groups: ruleScopeGroups,
				scope_agents: ruleScopeAgents,
				scope_services: ruleScopeServices,
				notification_group_id: ruleNotifGroupId,
				cooldown_seconds: Math.max(0, Number(ruleCooldown) || 0),
				notify_recovery: ruleNotifyRecovery,
			});
			setRuleOpen(false);
			toast.success(t("Admin.Saved"));
			await reloadAll();
		} catch {
			toast.error(t("Admin.SaveFailed"));
		}
	};

	const handleToggleChannelEnabled = async (
		ch: NotificationChannel,
		enabled: boolean,
	) => {
		try {
			await saveNotificationChannel({
				id: ch.id,
				name: ch.name,
				kind: ch.kind,
				enabled,
				config: ch.config,
			});
			await reloadAll();
		} catch {
			toast.error(t("Admin.SaveFailed"));
		}
	};

	const handleToggleRuleEnabled = async (ru: AlertRule, enabled: boolean) => {
		try {
			await saveAlertRule({
				id: ru.id,
				name: ru.name,
				enabled,
				rule_type: ru.rule_type,
				params: ru.params,
				scope_groups: ru.scope_groups,
				scope_agents: ru.scope_agents,
				scope_services: ru.scope_services,
				notification_group_id: ru.notification_group_id,
				cooldown_seconds: ru.cooldown_seconds,
				notify_recovery: ru.notify_recovery,
			});
			await reloadAll();
		} catch {
			toast.error(t("Admin.SaveFailed"));
		}
	};

	const channelOptions: MultiSelectOption[] = channels.map((c) => ({
		value: c.id,
		label: `${c.name} (${c.kind})`,
	}));

	return (
		<div className="px-3">
			<Tabs
				value={activeTab}
				onValueChange={(v) => {
					setActiveTab(v as NotificationTab);
					setSelected(new Set());
					setDeleteTargets(null);
				}}
			>
				<div className="mt-6 mb-4 flex flex-wrap items-center justify-between gap-3">
					<TabsList>
						<TabsTrigger value="channels" data-testid="notif-tab-channels">
							{t("Admin.NotificationChannels")}
						</TabsTrigger>
						<TabsTrigger value="groups" data-testid="notif-tab-groups">
							{t("Admin.NotificationGroups")}
						</TabsTrigger>
						<TabsTrigger value="rules" data-testid="notif-tab-rules">
							{t("AlertRule")}
						</TabsTrigger>
					</TabsList>
					<div className="flex gap-2 flex-wrap shrink-0">
						<IconButton
							variant="destructive"
							icon="trash"
							className="text-white"
							aria-label={t("Delete")}
							data-testid="notification-bulk-delete"
							onClick={requestBulkDelete}
						/>
						{activeTab === "channels" && (
							<IconButton
								icon="plus"
								aria-label={t("Admin.AddChannel")}
								title={t("Admin.AddChannel")}
								data-testid="add-channel-btn"
								onClick={openNewChannel}
							/>
						)}
						{activeTab === "groups" && (
							<IconButton
								icon="plus"
								aria-label={t("Admin.AddNotificationGroup")}
								title={t("Admin.AddNotificationGroup")}
								data-testid="add-notif-group-btn"
								onClick={openNewGroup}
							/>
						)}
						{activeTab === "rules" && (
							<IconButton
								icon="plus"
								aria-label={t("Admin.AddAlertRule")}
								title={t("Admin.AddAlertRule")}
								data-testid="add-alert-rule-btn"
								onClick={openNewRule}
							/>
						)}
					</div>
				</div>

				<TabsContent value="channels" className="space-y-4">
					<div className="rounded-md border">
						<Table>
							<TableHeader>
								<TableRow>
									<TableHead className="text-sm">
										<Checkbox
											checked={
												allSelected
													? true
													: someSelected
														? "indeterminate"
														: false
											}
											onCheckedChange={toggleAll}
											aria-label={t("Admin.SelectAll")}
										/>
									</TableHead>
									<TableHead>{t("Name")}</TableHead>
									<TableHead>{t("Type")}</TableHead>
									<TableHead>{t("Enable")}</TableHead>
									<TableHead className="text-right">{t("Actions")}</TableHead>
								</TableRow>
							</TableHeader>
							<TableBody>
								{channels.length === 0 ? (
									<TableRow>
										<TableCell colSpan={5} className="h-20 text-center">
											{t("NoResults")}
										</TableCell>
									</TableRow>
								) : (
									channels.map((ch) => (
										<TableRow
											key={ch.id}
											data-state={selected.has(ch.id) && "selected"}
											data-testid={`channel-row-${ch.id}`}
										>
											<TableCell>
												<Checkbox
													checked={selected.has(ch.id)}
													onCheckedChange={(checked) =>
														toggleOne(ch.id, checked)
													}
													aria-label={t("Admin.SelectRow")}
												/>
											</TableCell>
											<TableCell className="font-medium">{ch.name}</TableCell>
											<TableCell className="uppercase">{ch.kind}</TableCell>
											<TableCell>
												<Switch
													checked={ch.enabled}
													onCheckedChange={(checked) =>
														void handleToggleChannelEnabled(ch, checked)
													}
													data-testid={`channel-enable-${ch.id}`}
												/>
											</TableCell>
											<TableCell className="text-right">
												<div className="flex justify-end gap-1">
													<Button
														type="button"
														variant="outline"
														size="sm"
														disabled={testingId === ch.id}
														data-testid={`test-channel-${ch.id}`}
														onClick={() => void handleTestChannel(ch.id)}
													>
														<Send className="mr-1 h-3.5 w-3.5" />
														{t("Admin.TestSend")}
													</Button>
													<Button
														type="button"
														variant="ghost"
														size="icon"
														aria-label={t("Admin.Copy")}
														title={t("Admin.Copy")}
														data-testid={`copy-channel-${ch.id}`}
														onClick={() => void handleCopyChannel(ch)}
													>
														<Copy className="h-4 w-4" />
													</Button>
													<Button
														type="button"
														variant="ghost"
														size="icon"
														onClick={() => openEditChannel(ch)}
													>
														<Pencil className="h-4 w-4" />
													</Button>
													<Button
														type="button"
														variant="ghost"
														size="icon"
														onClick={() =>
															void deleteNotificationChannel(ch.id).then(
																reloadAll,
															)
														}
													>
														<Trash2 className="h-4 w-4" />
													</Button>
												</div>
											</TableCell>
										</TableRow>
									))
								)}
							</TableBody>
						</Table>
					</div>
				</TabsContent>

				<TabsContent value="groups" className="space-y-4">
					<div className="rounded-md border">
						<Table>
							<TableHeader>
								<TableRow>
									<TableHead className="text-sm">
										<Checkbox
											checked={
												allSelected
													? true
													: someSelected
														? "indeterminate"
														: false
											}
											onCheckedChange={toggleAll}
											aria-label={t("Admin.SelectAll")}
										/>
									</TableHead>
									<TableHead>{t("Name")}</TableHead>
									<TableHead>{t("Admin.NotificationChannels")}</TableHead>
									<TableHead className="text-right">{t("Actions")}</TableHead>
								</TableRow>
							</TableHeader>
							<TableBody>
								{groups.length === 0 ? (
									<TableRow>
										<TableCell colSpan={4} className="h-20 text-center">
											{t("NoResults")}
										</TableCell>
									</TableRow>
								) : (
									groups.map((gr) => (
										<TableRow
											key={gr.id}
											data-state={selected.has(gr.id) && "selected"}
											data-testid={`group-row-${gr.id}`}
										>
											<TableCell>
												<Checkbox
													checked={selected.has(gr.id)}
													onCheckedChange={(checked) =>
														toggleOne(gr.id, checked)
													}
													aria-label={t("Admin.SelectRow")}
												/>
											</TableCell>
											<TableCell className="font-medium">{gr.name}</TableCell>
											<TableCell>{gr.channel_ids.length}</TableCell>
											<TableCell className="text-right">
												<div className="flex justify-end gap-1">
													<Button
														type="button"
														variant="ghost"
														size="icon"
														aria-label={t("Admin.Copy")}
														title={t("Admin.Copy")}
														data-testid={`copy-notif-group-${gr.id}`}
														onClick={() => void handleCopyGroup(gr)}
													>
														<Copy className="h-4 w-4" />
													</Button>
													<Button
														type="button"
														variant="ghost"
														size="icon"
														onClick={() => openEditGroup(gr)}
													>
														<Pencil className="h-4 w-4" />
													</Button>
													<Button
														type="button"
														variant="ghost"
														size="icon"
														onClick={() =>
															void deleteNotificationGroup(gr.id).then(
																reloadAll,
															)
														}
													>
														<Trash2 className="h-4 w-4" />
													</Button>
												</div>
											</TableCell>
										</TableRow>
									))
								)}
							</TableBody>
						</Table>
					</div>
				</TabsContent>

				<TabsContent value="rules" className="space-y-4">
					<div className="rounded-md border">
						<Table>
							<TableHeader>
								<TableRow>
									<TableHead className="text-sm">
										<Checkbox
											checked={
												allSelected
													? true
													: someSelected
														? "indeterminate"
														: false
											}
											onCheckedChange={toggleAll}
											aria-label={t("Admin.SelectAll")}
										/>
									</TableHead>
									<TableHead>{t("Name")}</TableHead>
									<TableHead>{t("Type")}</TableHead>
									<TableHead>{t("Enable")}</TableHead>
									<TableHead className="text-right">{t("Actions")}</TableHead>
								</TableRow>
							</TableHeader>
							<TableBody>
								{rules.length === 0 ? (
									<TableRow>
										<TableCell colSpan={5} className="h-20 text-center">
											{t("NoResults")}
										</TableCell>
									</TableRow>
								) : (
									rules.map((ru) => (
										<TableRow
											key={ru.id}
											data-state={selected.has(ru.id) && "selected"}
											data-testid={`rule-row-${ru.id}`}
										>
											<TableCell>
												<Checkbox
													checked={selected.has(ru.id)}
													onCheckedChange={(checked) =>
														toggleOne(ru.id, checked)
													}
													aria-label={t("Admin.SelectRow")}
												/>
											</TableCell>
											<TableCell className="font-medium">{ru.name}</TableCell>
											<TableCell className="text-xs text-muted-foreground">
												{formatRuleSummary(ru, t)}
											</TableCell>
											<TableCell>
												<Switch
													checked={ru.enabled}
													onCheckedChange={(checked) =>
														void handleToggleRuleEnabled(ru, checked)
													}
													data-testid={`rule-enable-${ru.id}`}
												/>
											</TableCell>
											<TableCell className="text-right">
												<div className="flex justify-end gap-1">
													<Button
														type="button"
														variant="ghost"
														size="icon"
														onClick={() => openEditRule(ru)}
													>
														<Pencil className="h-4 w-4" />
													</Button>
													<Button
														type="button"
														variant="ghost"
														size="icon"
														onClick={() =>
															void deleteAlertRule(ru.id).then(reloadAll)
														}
													>
														<Trash2 className="h-4 w-4" />
													</Button>
												</div>
											</TableCell>
										</TableRow>
									))
								)}
							</TableBody>
						</Table>
					</div>
				</TabsContent>
			</Tabs>

			<AlertDialog
				open={deleteTargets !== null}
				onOpenChange={(next) => {
					if (!next) setDeleteTargets(null);
				}}
			>
				<AlertDialogContent className="sm:max-w-lg">
					<AlertDialogHeader>
						<AlertDialogTitle>{t("ConfirmDeletion")}</AlertDialogTitle>
						<AlertDialogDescription>
							{t("Results.ThisOperationIsUnrecoverable")}
						</AlertDialogDescription>
					</AlertDialogHeader>
					<AlertDialogFooter>
						<AlertDialogCancel>{t("Close")}</AlertDialogCancel>
						<AlertDialogAction
							data-testid="notification-bulk-delete-confirm"
							disabled={bulkDeleting}
							className={buttonVariants({
								variant: "destructive",
								className: "text-white",
							})}
							onClick={(event) => {
								event.preventDefault();
								void handleBulkDelete();
							}}
						>
							{t("Confirm")}
						</AlertDialogAction>
					</AlertDialogFooter>
				</AlertDialogContent>
			</AlertDialog>

			<ChannelDialog
				open={channelOpen}
				onOpenChange={setChannelOpen}
				editingChannelId={editingChannelId}
				channelName={channelName}
				setChannelName={setChannelName}
				channelKind={channelKind}
				setChannelKind={setChannelKind}
				barkUrl={barkUrl}
				setBarkUrl={setBarkUrl}
				barkDeviceKey={barkDeviceKey}
				setBarkDeviceKey={setBarkDeviceKey}
				barkSound={barkSound}
				setBarkSound={setBarkSound}
				barkGroup={barkGroup}
				setBarkGroup={setBarkGroup}
				barkIcon={barkIcon}
				setBarkIcon={setBarkIcon}
				barkLevel={barkLevel}
				setBarkLevel={setBarkLevel}
				webhookUrl={webhookUrl}
				setWebhookUrl={setWebhookUrl}
				webhookMethod={webhookMethod}
				setWebhookMethod={setWebhookMethod}
				webhookHeaders={webhookHeaders}
				setWebhookHeaders={setWebhookHeaders}
				webhookBody={webhookBody}
				setWebhookBody={setWebhookBody}
				onSave={handleSaveChannel}
			/>

			<GroupDialog
				open={groupOpen}
				onOpenChange={setGroupOpen}
				editingGroupId={editingGroupId}
				groupName={groupName}
				setGroupName={setGroupName}
				groupChannelIds={groupChannelIds}
				setGroupChannelIds={setGroupChannelIds}
				channelOptions={channelOptions}
				onSave={handleSaveGroup}
			/>

			<RuleDialog
				open={ruleOpen}
				onOpenChange={setRuleOpen}
				editingRuleId={editingRuleId}
				ruleName={ruleName}
				setRuleName={setRuleName}
				ruleConditions={ruleConditions}
				setRuleConditions={setRuleConditions}
				ruleLogic={ruleLogic}
				setRuleLogic={setRuleLogic}
				ruleNotifGroupId={ruleNotifGroupId}
				setRuleNotifGroupId={setRuleNotifGroupId}
				groups={groups}
				groupOptions={groupOptions}
				agentOptions={agentOptions}
				serviceOptions={serviceOptions}
				ruleScopeGroups={ruleScopeGroups}
				setRuleScopeGroups={setRuleScopeGroups}
				ruleScopeAgents={ruleScopeAgents}
				setRuleScopeAgents={setRuleScopeAgents}
				ruleScopeServices={ruleScopeServices}
				setRuleScopeServices={setRuleScopeServices}
				ruleCooldown={ruleCooldown}
				setRuleCooldown={setRuleCooldown}
				ruleNotifyRecovery={ruleNotifyRecovery}
				setRuleNotifyRecovery={setRuleNotifyRecovery}
				onSave={handleSaveRule}
			/>
		</div>
	);
}
