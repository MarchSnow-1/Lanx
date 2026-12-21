// 告警规则编辑弹窗：支持多条件触发组合（AND/OR）、作用范围筛选、冷却时间与恢复通知
// Alert rule editor dialog: supports multi-condition triggers (AND/OR), scope filters, cooldown, and recovery notifications

import { Plus, Trash2 } from "lucide-react";
import type { Dispatch, SetStateAction } from "react";
import { Field } from "@/admin/components/field";
import {
	MultiSelect,
	type MultiSelectOption,
} from "@/admin/components/multi-select";
import { Button } from "@/admin/components/ui/button";
import {
	Dialog,
	DialogContent,
	DialogFooter,
	DialogHeader,
	DialogTitle,
} from "@/admin/components/ui/dialog";
import { Input } from "@/admin/components/ui/input";
import {
	Select,
	SelectContent,
	SelectItem,
	SelectTrigger,
	SelectValue,
} from "@/admin/components/ui/select";
import { Switch } from "@/admin/components/ui/switch";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import type { NotificationGroup } from "@/admin/types/admin";
import {
	type AlertRuleCondition,
	type AlertRuleConditionType,
	CONDITION_LABEL_KEYS,
	defaultParamsForRule,
	RULE_TYPES,
	type RuleLogic,
} from "./rule-helpers";

interface RuleDialogProps {
	open: boolean;
	onOpenChange: (open: boolean) => void;
	editingRuleId?: string;
	ruleName: string;
	setRuleName: (value: string) => void;
	ruleConditions: AlertRuleCondition[];
	setRuleConditions: Dispatch<SetStateAction<AlertRuleCondition[]>>;
	ruleLogic: RuleLogic;
	setRuleLogic: (value: RuleLogic) => void;
	ruleNotifGroupId: string;
	setRuleNotifGroupId: (value: string) => void;
	groups: NotificationGroup[];
	groupOptions: MultiSelectOption[];
	agentOptions: MultiSelectOption[];
	serviceOptions: MultiSelectOption[];
	ruleScopeGroups: string[];
	setRuleScopeGroups: (values: string[]) => void;
	ruleScopeAgents: string[];
	setRuleScopeAgents: (values: string[]) => void;
	ruleScopeServices: string[];
	setRuleScopeServices: (values: string[]) => void;
	ruleCooldown: string;
	setRuleCooldown: (value: string) => void;
	ruleNotifyRecovery: boolean;
	setRuleNotifyRecovery: (value: boolean) => void;
	onSave: () => Promise<void>;
}

export function RuleDialog({
	open,
	onOpenChange,
	editingRuleId,
	ruleName,
	setRuleName,
	ruleConditions,
	setRuleConditions,
	ruleLogic,
	setRuleLogic,
	ruleNotifGroupId,
	setRuleNotifGroupId,
	groups,
	groupOptions,
	agentOptions,
	serviceOptions,
	ruleScopeGroups,
	setRuleScopeGroups,
	ruleScopeAgents,
	setRuleScopeAgents,
	ruleScopeServices,
	setRuleScopeServices,
	ruleCooldown,
	setRuleCooldown,
	ruleNotifyRecovery,
	setRuleNotifyRecovery,
	onSave,
}: RuleDialogProps) {
	const { t } = useAdminTranslation();

	const updateConditionParam = (idx: number, key: string, value: unknown) => {
		setRuleConditions((prev) =>
			prev.map((item, i) =>
				i === idx
					? { ...item, params: { ...item.params, [key]: value } }
					: item,
			),
		);
	};

	return (
		<Dialog open={open} onOpenChange={onOpenChange}>
			<DialogContent className="max-h-[85vh] overflow-y-auto sm:max-w-xl">
				<DialogHeader>
					<DialogTitle>
						{editingRuleId ? t("Admin.EditAlertRule") : t("Admin.AddAlertRule")}
					</DialogTitle>
				</DialogHeader>
				<div className="space-y-4">
					<Field label={t("Name")}>
						<Input
							value={ruleName}
							onChange={(e) => setRuleName(e.target.value)}
							data-testid="rule-name-input"
						/>
					</Field>
					<section className="space-y-2">
						<p className="text-sm font-medium">
							{t("Admin.RuleTriggerHeading")}
						</p>
						<div className="overflow-hidden rounded-xl border bg-card shadow-sm">
							<div className="divide-y">
								{ruleConditions.map((cond, idx) => (
									<div
										key={idx}
										className="flex flex-wrap items-center gap-2 p-3"
										data-testid={`rule-condition-row-${idx}`}
									>
										<Select
											value={cond.rule_type}
											onValueChange={(v) => {
												const nextType = v as AlertRuleConditionType;
												setRuleConditions((prev) =>
													prev.map((item, i) =>
														i === idx
															? {
																	rule_type: nextType,
																	params: defaultParamsForRule(nextType),
																}
															: item,
													),
												);
											}}
										>
											<SelectTrigger
												className="w-full sm:w-[200px]"
												data-testid={`rule-condition-type-${idx}`}
											>
												<SelectValue />
											</SelectTrigger>
											<SelectContent>
												{RULE_TYPES.map((rt) => (
													<SelectItem key={rt} value={rt}>
														{t(CONDITION_LABEL_KEYS[rt])}
													</SelectItem>
												))}
											</SelectContent>
										</Select>
										{(cond.rule_type === "cpu_usage" ||
											cond.rule_type === "memory_usage" ||
											cond.rule_type === "disk_usage") && (
											<div className="flex items-center gap-1.5">
												<Input
													type="number"
													className="w-24"
													placeholder={t("Admin.ParamThreshold")}
													value={Number(cond.params.threshold ?? 90)}
													onChange={(e) =>
														updateConditionParam(
															idx,
															"threshold",
															Number(e.target.value),
														)
													}
												/>
												<span className="text-xs text-muted-foreground">%</span>
											</div>
										)}
										{cond.rule_type === "load_average" && (
											<>
												<Input
													type="number"
													className="w-24"
													placeholder={t("Admin.ParamThreshold")}
													value={Number(cond.params.threshold ?? 5)}
													onChange={(e) =>
														updateConditionParam(
															idx,
															"threshold",
															Number(e.target.value),
														)
													}
												/>
												<div className="flex items-center gap-1.5">
													<span className="text-xs text-muted-foreground">
														{t("Admin.ParamPeriod")}
													</span>
													<Select
														value={String(cond.params.period ?? "1m")}
														onValueChange={(v) =>
															updateConditionParam(idx, "period", v)
														}
													>
														<SelectTrigger className="w-20">
															<SelectValue />
														</SelectTrigger>
														<SelectContent>
															<SelectItem value="1m">1m</SelectItem>
															<SelectItem value="5m">5m</SelectItem>
															<SelectItem value="15m">15m</SelectItem>
														</SelectContent>
													</Select>
												</div>
											</>
										)}
										{cond.rule_type === "agent_sla" && (
											<>
												<div className="flex items-center gap-1.5">
													<Input
														type="number"
														className="w-24"
														placeholder={t("Admin.ParamThreshold")}
														value={Number(cond.params.threshold ?? 99)}
														onChange={(e) =>
															updateConditionParam(
																idx,
																"threshold",
																Number(e.target.value),
															)
														}
													/>
													<span className="text-xs text-muted-foreground">
														%
													</span>
												</div>
												<div className="flex items-center gap-1.5">
													<span className="text-xs text-muted-foreground">
														{t("Admin.ParamWindowLabel")}
													</span>
													<Select
														value={String(cond.params.window_days ?? 1)}
														onValueChange={(v) =>
															updateConditionParam(
																idx,
																"window_days",
																Number(v),
															)
														}
													>
														<SelectTrigger className="w-24">
															<SelectValue />
														</SelectTrigger>
														<SelectContent>
															<SelectItem value="1">
																1{t("Admin.UnitDay")}
															</SelectItem>
															<SelectItem value="7">
																7{t("Admin.UnitDay")}
															</SelectItem>
															<SelectItem value="30">
																30{t("Admin.UnitDay")}
															</SelectItem>
														</SelectContent>
													</Select>
												</div>
											</>
										)}
										{cond.rule_type === "service_down" && (
											<div className="flex items-center gap-1.5">
												<span className="text-xs text-muted-foreground">
													{t("Admin.ParamConsecutiveFailures")}
												</span>
												<Input
													type="number"
													className="w-24"
													placeholder={t("Admin.ParamConsecutiveFailures")}
													value={Number(cond.params.consecutive_failures ?? 1)}
													onChange={(e) =>
														updateConditionParam(
															idx,
															"consecutive_failures",
															Number(e.target.value),
														)
													}
												/>
												<span className="text-xs text-muted-foreground">
													{t("Admin.UnitTimes")}
												</span>
											</div>
										)}
										{cond.rule_type === "service_sla" && (
											<>
												<div className="flex items-center gap-1.5">
													<Input
														type="number"
														className="w-24"
														placeholder={t("Admin.ParamThreshold")}
														value={Number(cond.params.threshold ?? 99)}
														onChange={(e) =>
															updateConditionParam(
																idx,
																"threshold",
																Number(e.target.value),
															)
														}
													/>
													<span className="text-xs text-muted-foreground">
														%
													</span>
												</div>
												<div className="flex items-center gap-1.5">
													<span className="text-xs text-muted-foreground">
														{t("Admin.ParamWindowLabel")}
													</span>
													<Input
														type="number"
														className="w-24"
														placeholder={t("Admin.ParamWindowHours")}
														value={Number(cond.params.window_hours ?? 24)}
														onChange={(e) =>
															updateConditionParam(
																idx,
																"window_hours",
																Number(e.target.value),
															)
														}
													/>
													<span className="text-xs text-muted-foreground">
														{t("Admin.UnitHour")}
													</span>
												</div>
											</>
										)}
										{cond.rule_type === "service_packet_loss" && (
											<>
												<div className="flex items-center gap-1.5">
													<Input
														type="number"
														className="w-24"
														placeholder={t("Admin.ParamThreshold")}
														value={Number(cond.params.threshold ?? 20)}
														onChange={(e) =>
															updateConditionParam(
																idx,
																"threshold",
																Number(e.target.value),
															)
														}
													/>
													<span className="text-xs text-muted-foreground">
														%
													</span>
												</div>
												<div className="flex items-center gap-1.5">
													<span className="text-xs text-muted-foreground">
														{t("Admin.ParamWindowLabel")}
													</span>
													<Input
														type="number"
														className="w-24"
														placeholder={t("Admin.ParamWindowMinutes")}
														value={Number(cond.params.window_minutes ?? 10)}
														onChange={(e) =>
															updateConditionParam(
																idx,
																"window_minutes",
																Number(e.target.value),
															)
														}
													/>
													<span className="text-xs text-muted-foreground">
														{t("Admin.UnitMinute")}
													</span>
												</div>
											</>
										)}
										{cond.rule_type === "egress_ip_change" && (
											<div className="flex items-center gap-1.5">
												<span className="text-xs text-muted-foreground">
													{t("Admin.ParamIpFamily")}
												</span>
												<Select
													value={String(cond.params.ip_family ?? "any")}
													onValueChange={(v) =>
														updateConditionParam(idx, "ip_family", v)
													}
												>
													<SelectTrigger className="w-24">
														<SelectValue />
													</SelectTrigger>
													<SelectContent>
														<SelectItem value="any">
															{t("Admin.ParamIpFamilyAny")}
														</SelectItem>
														<SelectItem value="ipv4">IPv4</SelectItem>
														<SelectItem value="ipv6">IPv6</SelectItem>
													</SelectContent>
												</Select>
											</div>
										)}
										<Button
											type="button"
											variant="ghost"
											size="icon"
											className="ml-auto"
											disabled={ruleConditions.length <= 1}
											data-testid={`remove-condition-${idx}`}
											onClick={() =>
												setRuleConditions((prev) =>
													prev.filter((_, i) => i !== idx),
												)
											}
										>
											<Trash2 className="h-4 w-4" />
										</Button>
									</div>
								))}
							</div>
							<Button
								type="button"
								variant="ghost"
								size="sm"
								data-testid="add-condition-btn"
								className="w-full rounded-none border-t text-emerald-600 hover:bg-emerald-50 hover:text-emerald-700 dark:text-emerald-400 dark:hover:bg-emerald-950/40"
								onClick={() =>
									setRuleConditions((prev) => [
										...prev,
										{ rule_type: "agent_offline", params: {} },
									])
								}
							>
								<Plus className="mr-1 h-3.5 w-3.5" />
								{t("Admin.RuleAddTrigger")}
							</Button>
						</div>
					</section>
					{ruleConditions.length > 1 && (
						<div className="flex items-center gap-2">
							<span className="text-sm text-muted-foreground">
								{t("Admin.RuleLogicPrefix")}
							</span>
							<Select
								value={ruleLogic}
								onValueChange={(v) => setRuleLogic(v as RuleLogic)}
							>
								<SelectTrigger
									className="h-8 w-auto min-w-[170px] rounded-full border-emerald-500/40 px-3 text-xs text-emerald-700 dark:text-emerald-300"
									data-testid="rule-logic-select"
								>
									<SelectValue />
								</SelectTrigger>
								<SelectContent>
									<SelectItem value="and">{t("Admin.RuleLogicAnd")}</SelectItem>
									<SelectItem value="or">{t("Admin.RuleLogicOr")}</SelectItem>
								</SelectContent>
							</Select>
						</div>
					)}
					<section className="space-y-2">
						<p className="text-sm font-medium">
							{t("Admin.RuleActionHeading")}
						</p>
						<div className="space-y-3 rounded-xl border bg-card p-3 shadow-sm">
							<Field label={t("Admin.NotificationGroup")}>
								<Select
									value={ruleNotifGroupId}
									onValueChange={setRuleNotifGroupId}
								>
									<SelectTrigger data-testid="rule-notif-group-select">
										<SelectValue />
									</SelectTrigger>
									<SelectContent>
										{groups.map((g) => (
											<SelectItem key={g.id} value={g.id}>
												{g.name}
											</SelectItem>
										))}
									</SelectContent>
								</Select>
							</Field>
							<Field label={t("Admin.ScopeGroups")}>
								<MultiSelect
									options={groupOptions}
									selected={ruleScopeGroups}
									onValueChange={setRuleScopeGroups}
									placeholder={t("All")}
								/>
							</Field>
							<Field label={t("Admin.ScopeAgents")}>
								<MultiSelect
									options={agentOptions}
									selected={ruleScopeAgents}
									onValueChange={setRuleScopeAgents}
									placeholder={t("All")}
								/>
							</Field>
							<Field label={t("Admin.ScopeServices")}>
								<MultiSelect
									options={serviceOptions}
									selected={ruleScopeServices}
									onValueChange={setRuleScopeServices}
									placeholder={t("All")}
								/>
							</Field>
							<Field label={t("Admin.CooldownSeconds")}>
								<Input
									type="number"
									value={ruleCooldown}
									onChange={(e) => setRuleCooldown(e.target.value)}
								/>
							</Field>
							<div className="flex items-center justify-between">
								<span className="text-sm">{t("Admin.NotifyRecovery")}</span>
								<Switch
									checked={ruleNotifyRecovery}
									onCheckedChange={setRuleNotifyRecovery}
								/>
							</div>
						</div>
					</section>
				</div>
				<DialogFooter>
					<Button
						className="rounded-full bg-emerald-600 text-white hover:bg-emerald-700 dark:bg-emerald-600 dark:text-white dark:hover:bg-emerald-500"
						onClick={() => void onSave()}
						data-testid="save-rule-btn"
					>
						{editingRuleId ? t("Confirm") : t("Admin.RuleCreate")}
					</Button>
				</DialogFooter>
			</DialogContent>
		</Dialog>
	);
}
