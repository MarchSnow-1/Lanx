// 告警规则类型常量、默认参数与摘要格式化辅助函数
// Alert rule condition constants, default parameters, and summary formatting helpers

import type { AlertRule, AlertRuleType } from "@/admin/types/admin";

export type AlertRuleConditionType = Exclude<AlertRuleType, "composite">;
export type RuleLogic = "and" | "or";

export interface AlertRuleCondition {
	rule_type: AlertRuleConditionType;
	params: Record<string, unknown>;
}

export const RULE_TYPES: readonly AlertRuleConditionType[] = [
	"agent_offline",
	"cpu_usage",
	"memory_usage",
	"disk_usage",
	"load_average",
	"agent_sla",
	"service_down",
	"service_sla",
	"service_packet_loss",
	"egress_ip_change",
];

export const CONDITION_LABEL_KEYS: Record<AlertRuleConditionType, string> = {
	agent_offline: "Admin.RuleTypeAgentOffline",
	cpu_usage: "Admin.RuleTypeCpuUsage",
	memory_usage: "Admin.RuleTypeMemoryUsage",
	disk_usage: "Admin.RuleTypeDiskUsage",
	load_average: "Admin.RuleTypeLoadAverage",
	agent_sla: "Admin.RuleTypeAgentSla",
	service_down: "Admin.RuleTypeServiceDown",
	service_sla: "Admin.RuleTypeServiceSla",
	service_packet_loss: "Admin.RuleTypeServicePacketLoss",
	egress_ip_change: "Admin.RuleTypeEgressIpChange",
};

export function defaultParamsForRule(
	ruleType: AlertRuleConditionType,
): Record<string, unknown> {
	switch (ruleType) {
		case "cpu_usage":
		case "memory_usage":
		case "disk_usage":
			return { threshold: 90 };
		case "load_average":
			return { threshold: 5, period: "1m" };
		case "agent_sla":
			return { window_days: 1, threshold: 99 };
		case "service_down":
			return { consecutive_failures: 1 };
		case "service_sla":
			return { window_hours: 24, threshold: 99 };
		case "service_packet_loss":
			return { window_minutes: 10, threshold: 20 };
		case "egress_ip_change":
			return { ip_family: "any" };
		default:
			return {};
	}
}

export function formatConditionSummary(
	cond: AlertRuleCondition,
	t: (key: string) => string,
): string {
	const label = t(CONDITION_LABEL_KEYS[cond.rule_type] ?? cond.rule_type);
	const p = cond.params ?? {};
	switch (cond.rule_type) {
		case "cpu_usage":
		case "memory_usage":
		case "disk_usage":
			return `${label}: ${Number(p.threshold ?? 90)}%`;
		case "load_average":
			return `${label}: ${Number(p.threshold ?? 5)} (${String(p.period ?? "1m")})`;
		case "agent_sla":
			return `${label}: ${Number(p.threshold ?? 99)}% (${Number(p.window_days ?? 1)}d)`;
		case "service_down":
			return `${label} (${Number(p.consecutive_failures ?? 1)}x)`;
		case "service_sla":
			return `${label}: ${Number(p.threshold ?? 99)}% (${Number(p.window_hours ?? 24)}h)`;
		case "service_packet_loss":
			return `${label}: ${Number(p.threshold ?? 20)}% (${Number(p.window_minutes ?? 10)}m)`;
		case "egress_ip_change":
			return `${label} (${String(p.ip_family ?? "any")})`;
		default:
			return label;
	}
}

export function formatRuleSummary(
	rule: AlertRule,
	t: (key: string) => string,
): string {
	if (
		rule.rule_type === "composite" &&
		Array.isArray(rule.params?.conditions) &&
		rule.params.conditions.length > 0
	) {
		const joiner = rule.params.logic === "or" ? " OR " : " AND ";
		return (rule.params.conditions as AlertRuleCondition[])
			.map((c) => formatConditionSummary(c, t))
			.join(joiner);
	}
	return formatConditionSummary(
		{
			rule_type: rule.rule_type as AlertRuleConditionType,
			params: rule.params ?? {},
		},
		t,
	);
}
