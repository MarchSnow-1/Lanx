// 管理后台 DDNS 接口：配置列表、provider 列表、保存与批量删除
// Admin DDNS endpoints: profile list, provider list, save and batch delete

import type { DdnsProfile, DdnsProfileInput } from "@/admin/types/admin";
import {
	adminRequest,
	asBoolean,
	asNumber,
	asRecord,
	asString,
	asStringArray,
} from "./http";

export function normalizeDdnsProfile(value: unknown): DdnsProfile | null {
	const record = asRecord(value);
	if (!record) return null;
	const id = asString(record.id);
	if (!id) return null;
	return {
		id,
		name: asString(record.name),
		provider: asString(record.provider, "dummy"),
		enable_ipv4: asBoolean(record.enable_ipv4),
		enable_ipv6: asBoolean(record.enable_ipv6),
		max_retries: asNumber(record.max_retries, 3),
		domains: asStringArray(record.domains),
		access_id: asString(record.access_id),
		access_secret: asString(record.access_secret),
		webhook_url: asString(record.webhook_url),
		webhook_method: asNumber(record.webhook_method, 1),
		webhook_request_type: asNumber(record.webhook_request_type, 1),
		webhook_request_body: asString(record.webhook_request_body),
		webhook_headers: asString(record.webhook_headers),
		ipv4_source: asString(record.ipv4_source, "egress"),
		ipv4_interface: asString(record.ipv4_interface),
		ipv6_source: asString(record.ipv6_source, "egress"),
		ipv6_interface: asString(record.ipv6_interface),
		notification_group_id: asString(record.notification_group_id),
		notify_on_success: asBoolean(record.notify_on_success),
		notify_on_failure:
			record.notify_on_failure === undefined
				? true
				: asBoolean(record.notify_on_failure),
		created_ms:
			typeof record.created_ms === "number" ? record.created_ms : undefined,
		updated_ms:
			typeof record.updated_ms === "number" ? record.updated_ms : undefined,
	};
}

export async function fetchDdnsProfiles(
	signal?: AbortSignal,
): Promise<DdnsProfile[]> {
	const data = await adminRequest<Record<string, unknown>>(
		"/api/v1/admin/ddns",
		{ signal },
	);
	const record = asRecord(data) ?? {};
	if (!Array.isArray(record.profiles)) {
		throw new Error("Invalid DDNS profiles response");
	}
	const profiles: DdnsProfile[] = [];
	for (const item of record.profiles) {
		const profile = normalizeDdnsProfile(item);
		if (profile) profiles.push(profile);
	}
	return profiles;
}

export async function fetchDdnsProviders(
	signal?: AbortSignal,
): Promise<string[]> {
	const data = await adminRequest<Record<string, unknown>>(
		"/api/v1/admin/ddns/providers",
		{ signal },
	);
	const record = asRecord(data) ?? {};
	if (!Array.isArray(record.providers)) {
		throw new Error("Invalid DDNS providers response");
	}
	return asStringArray(record.providers);
}

export async function saveDdnsProfile(
	input: DdnsProfileInput,
): Promise<DdnsProfile | null> {
	const data = await adminRequest<Record<string, unknown>>(
		"/api/v1/admin/ddns",
		{
			method: "POST",
			body: input,
		},
	);
	const record = asRecord(data) ?? {};
	return normalizeDdnsProfile(record.profile ?? record);
}

export async function deleteDdnsProfiles(ids: string[]): Promise<void> {
	await adminRequest("/api/v1/admin/ddns/batch-delete", {
		method: "POST",
		body: { ids },
	});
}
