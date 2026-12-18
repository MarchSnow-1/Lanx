// 管理后台分组接口：列表查询、创建/更新与删除，响应统一归一到 {name, agents, count}
// Admin group endpoints: list, create/update and delete, normalized to {name, agents, count} responses

import type { AdminGroup, AdminGroupInput } from "@/admin/types/admin";
import {
	adminRequest,
	asNumber,
	asRecord,
	asString,
	asStringArray,
} from "./http";

export function normalizeGroup(value: unknown): AdminGroup | null {
	const record = asRecord(value);
	if (!record) return null;
	const name = asString(record.name);
	if (!name) return null;
	const agents = asStringArray(record.agents);
	return {
		name,
		agents,
		count: asNumber(record.count, agents.length),
	};
}

function normalizeGroupList(value: unknown): AdminGroup[] {
	const record = asRecord(value) ?? {};
	if (!Array.isArray(record.groups)) {
		throw new Error("Invalid groups response");
	}
	const groups: AdminGroup[] = [];
	for (const item of record.groups) {
		const group = normalizeGroup(item);
		if (group) groups.push(group);
	}
	return groups;
}

export async function fetchAdminGroups(
	signal?: AbortSignal,
): Promise<AdminGroup[]> {
	const data = await adminRequest<Record<string, unknown>>(
		"/api/v1/admin/groups",
		{ signal },
	);
	return normalizeGroupList(data);
}

export async function saveAdminGroup(
	input: AdminGroupInput,
): Promise<AdminGroup[]> {
	const data = await adminRequest<Record<string, unknown>>(
		"/api/v1/admin/groups",
		{ method: "POST", body: input },
	);
	return normalizeGroupList(data);
}

export async function deleteAdminGroup(name: string): Promise<AdminGroup[]> {
	const data = await adminRequest<Record<string, unknown>>(
		"/api/v1/admin/groups/delete",
		{ method: "POST", body: { name } },
	);
	return normalizeGroupList(data);
}
