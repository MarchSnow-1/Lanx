// 管理后台通知与告警规则接口：渠道、通知组与告警规则的增删改查及测试发送
// Admin notification and alert rule endpoints: CRUD for channels, notification groups, alert rules, and test delivery

import type {
	AlertRule,
	NotificationChannel,
	NotificationGroup,
} from "@/admin/types/admin";
import { adminRequest, asRecord } from "./http";

export async function fetchNotificationChannels(): Promise<
	NotificationChannel[]
> {
	const data = await adminRequest<{ channels?: NotificationChannel[] }>(
		"/api/v1/admin/notifications/channels",
		{ method: "GET" },
	);
	return Array.isArray(data?.channels) ? data.channels : [];
}

export async function saveNotificationChannel(
	input: Omit<NotificationChannel, "id" | "created_at_ms" | "updated_at_ms"> & {
		id?: string;
	},
): Promise<NotificationChannel> {
	const data = await adminRequest<{ channel?: NotificationChannel }>(
		"/api/v1/admin/notifications/channels",
		{ method: "POST", body: input },
	);
	const record = asRecord(data);
	return (record?.channel ?? data) as NotificationChannel;
}

export async function deleteNotificationChannel(id: string): Promise<void> {
	await adminRequest(
		`/api/v1/admin/notifications/channels/${encodeURIComponent(id)}`,
		{ method: "DELETE" },
	);
}

export async function testNotificationChannel(
	id: string,
): Promise<{ ok: boolean; status?: number; message?: string }> {
	const data = await adminRequest<{
		ok?: boolean;
		status?: number;
		message?: string;
	}>(`/api/v1/admin/notifications/channels/${encodeURIComponent(id)}/test`, {
		method: "POST",
		body: {},
	});
	return {
		ok: Boolean(data?.ok),
		status: data?.status,
		message: data?.message,
	};
}

export async function fetchNotificationGroups(): Promise<NotificationGroup[]> {
	const data = await adminRequest<{ groups?: NotificationGroup[] }>(
		"/api/v1/admin/notifications/groups",
		{ method: "GET" },
	);
	return Array.isArray(data?.groups) ? data.groups : [];
}

export async function saveNotificationGroup(
	input: Omit<NotificationGroup, "id" | "created_at_ms" | "updated_at_ms"> & {
		id?: string;
	},
): Promise<NotificationGroup> {
	const data = await adminRequest<{ group?: NotificationGroup }>(
		"/api/v1/admin/notifications/groups",
		{ method: "POST", body: input },
	);
	const record = asRecord(data);
	return (record?.group ?? data) as NotificationGroup;
}

export async function deleteNotificationGroup(id: string): Promise<void> {
	await adminRequest(
		`/api/v1/admin/notifications/groups/${encodeURIComponent(id)}`,
		{ method: "DELETE" },
	);
}

export async function fetchAlertRules(): Promise<AlertRule[]> {
	const data = await adminRequest<{ rules?: AlertRule[] }>(
		"/api/v1/admin/notifications/rules",
		{ method: "GET" },
	);
	return Array.isArray(data?.rules) ? data.rules : [];
}

export async function saveAlertRule(
	input: Omit<AlertRule, "id" | "created_at_ms" | "updated_at_ms"> & {
		id?: string;
	},
): Promise<AlertRule> {
	const data = await adminRequest<{ rule?: AlertRule }>(
		"/api/v1/admin/notifications/rules",
		{ method: "POST", body: input },
	);
	const record = asRecord(data);
	return (record?.rule ?? data) as AlertRule;
}

export async function deleteAlertRule(id: string): Promise<void> {
	await adminRequest(
		`/api/v1/admin/notifications/rules/${encodeURIComponent(id)}`,
		{ method: "DELETE" },
	);
}
