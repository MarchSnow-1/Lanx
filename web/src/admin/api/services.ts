// 管理后台服务监控接口：目标列表与增删改
// Admin service monitoring endpoints: target list and create/update/delete

import type {
	AdminService,
	ServiceInput,
	ServiceKind,
} from "@/admin/types/admin";
import {
	adminRequest,
	asBoolean,
	asNumber,
	asRecord,
	asString,
	asStringArray,
} from "./http";

const SERVICE_KINDS: readonly ServiceKind[] = ["http", "https", "tcp", "icmp"];

export function isServiceKind(value: unknown): value is ServiceKind {
	return (
		typeof value === "string" &&
		(SERVICE_KINDS as readonly string[]).includes(value)
	);
}

export function normalizeService(value: unknown): AdminService | null {
	const record = asRecord(value);
	if (!record) return null;
	const id = asString(record.id);
	if (!id) return null;
	const kind = isServiceKind(record.kind) ? record.kind : "http";
	return {
		id,
		name: asString(record.name),
		kind,
		target: asString(record.target),
		interval_seconds: asNumber(record.interval_seconds, 60),
		timeout_ms: asNumber(record.timeout_ms, 3000),
		enabled: asBoolean(record.enabled, true),
		groups: asStringArray(record.groups),
		agents: asStringArray(record.agents),
		created_ms:
			typeof record.created_ms === "number" ? record.created_ms : undefined,
		updated_ms:
			typeof record.updated_ms === "number" ? record.updated_ms : undefined,
	};
}

export async function fetchAdminServices(
	signal?: AbortSignal,
): Promise<AdminService[]> {
	const data = await adminRequest<Record<string, unknown>>(
		"/api/v1/admin/services",
		{ signal },
	);
	const record = asRecord(data) ?? {};
	if (!Array.isArray(record.services)) {
		throw new Error("Invalid services response");
	}
	const services: AdminService[] = [];
	for (const item of record.services) {
		const service = normalizeService(item);
		if (service) services.push(service);
	}
	return services;
}

export async function saveAdminService(
	input: ServiceInput,
): Promise<AdminService | null> {
	const data = await adminRequest<Record<string, unknown>>(
		"/api/v1/admin/services",
		{
			method: "POST",
			body: input,
		},
	);
	const record = asRecord(data) ?? {};
	return normalizeService(record.service ?? record);
}

export async function deleteAdminService(serviceId: string): Promise<void> {
	await adminRequest(
		`/api/v1/admin/services/${encodeURIComponent(serviceId)}/delete`,
		{ method: "POST", body: {} },
	);
}

export async function clearServiceHistory(serviceId?: string): Promise<number> {
	const data = await adminRequest<Record<string, unknown>>(
		"/api/v1/admin/history/services/clear",
		{
			method: "POST",
			body: serviceId ? { service_id: serviceId } : {},
		},
	);
	return asNumber(asRecord(data)?.deleted, 0);
}
