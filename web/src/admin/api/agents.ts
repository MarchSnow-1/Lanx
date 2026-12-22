// 管理后台 Agent 接口：列表、元数据更新与凭据生命周期
// Admin agent endpoints: listing, metadata updates and credential lifecycle

import type {
	AdminAgent,
	AdminAgentDetail,
	AdminAgentInterface,
	AgentMetadata,
	AgentMetadataInput,
	IssuedAgentCredential,
} from "@/admin/types/admin";
import {
	adminRequest,
	asBoolean,
	asNullableString,
	asNumber,
	asRecord,
	asString,
	asStringArray,
} from "./http";

function normalizeTags(value: unknown): string[] {
	if (Array.isArray(value)) return asStringArray(value);
	if (typeof value === "string" && value.trim() !== "") {
		try {
			const parsed: unknown = JSON.parse(value);
			if (Array.isArray(parsed)) return asStringArray(parsed);
		} catch {
			return value
				.split(",")
				.map((tag) => tag.trim())
				.filter(Boolean);
		}
	}
	return [];
}

export function normalizeAgent(value: unknown): AdminAgent | null {
	const record = asRecord(value);
	if (!record) return null;
	const agentId = asString(record.agent_id);
	if (!agentId) return null;
	const source = asString(record.source, "webui");
	return {
		agent_id: agentId,
		source,
		online: asBoolean(record.online),
		last_seen_ms:
			typeof record.last_seen_ms === "number" ? record.last_seen_ms : null,
		hostname: asNullableString(record.hostname),
		os: asNullableString(record.os),
		arch: asNullableString(record.arch),
		agent_version: asNullableString(record.agent_version),
		created_at_ms:
			typeof record.created_at_ms === "number"
				? record.created_at_ms
				: typeof record.created_ms === "number"
					? record.created_ms
					: null,
		region: asNullableString(record.region),
		os_name: asNullableString(record.os_name),
		os_version: asNullableString(record.os_version),
		cpu_model: asNullableString(record.cpu_model),
		public_ip: asNullableString(record.public_ip),
		display_name: asNullableString(record.display_name),
		tags: normalizeTags(record.tags ?? record.tags_json),
		group_name: asNullableString(record.group_name),
		display_index: asNumber(record.display_index, 0),
		hide_for_guest: asBoolean(record.hide_for_guest),
		note: asNullableString(record.note),
		public_note: asNullableString(record.public_note),
		enable_ddns: asBoolean(record.enable_ddns),
		ddns_profiles: asStringArray(record.ddns_profiles),
		report_interval_seconds:
			typeof record.report_interval_seconds === "number"
				? record.report_interval_seconds
				: null,
	};
}

export async function fetchAdminAgents(
	signal?: AbortSignal,
): Promise<AdminAgent[]> {
	const data = await adminRequest<Record<string, unknown>>(
		"/api/v1/admin/agents",
		{ signal },
	);
	const record = asRecord(data) ?? {};
	if (!Array.isArray(record.agents)) {
		throw new Error("Invalid agents response");
	}
	const agents: AdminAgent[] = [];
	for (const item of record.agents) {
		const agent = normalizeAgent(item);
		if (agent) agents.push(agent);
	}
	return agents;
}

function normalizeMetadata(value: unknown): Partial<AgentMetadata> {
	const record = asRecord(value);
	if (!record) return {};
	return {
		display_name: asNullableString(record.display_name),
		tags: normalizeTags(record.tags),
		group_name: asNullableString(record.group_name),
		display_index: asNumber(record.display_index, 0),
		hide_for_guest: asBoolean(record.hide_for_guest),
		note: asNullableString(record.note),
		public_note: asNullableString(record.public_note),
		region: asNullableString(record.region),
		enable_ddns: asBoolean(record.enable_ddns),
		ddns_profiles: asStringArray(record.ddns_profiles),
		report_interval_seconds:
			typeof record.report_interval_seconds === "number"
				? record.report_interval_seconds
				: null,
		updated_ms:
			typeof record.updated_ms === "number" ? record.updated_ms : undefined,
	};
}

export async function updateAgentMetadata(
	agentId: string,
	input: AgentMetadataInput,
): Promise<Partial<AgentMetadata>> {
	const data = await adminRequest<Record<string, unknown>>(
		`/api/v1/admin/agents/${encodeURIComponent(agentId)}/metadata`,
		{ method: "POST", body: input },
	);
	const record = asRecord(data) ?? {};
	return normalizeMetadata(record.metadata ?? record);
}

// 局部更新节点昵称，服务端保留未传入的其他元数据字段
// Partially update the agent nickname while the server keeps other metadata fields unchanged
export async function updateAgentDisplayName(
	agentId: string,
	displayName: string | null,
): Promise<void> {
	await adminRequest(
		`/api/v1/admin/agents/${encodeURIComponent(agentId)}/metadata`,
		{ method: "POST", body: { display_name: displayName } },
	);
}

// 局部更新显示权重，服务端保留未传入的其他元数据字段
// Partially update display weight while the server keeps all other metadata fields unchanged
export async function updateAgentDisplayIndex(
	agentId: string,
	displayIndex: number,
): Promise<void> {
	await adminRequest(
		`/api/v1/admin/agents/${encodeURIComponent(agentId)}/metadata`,
		{ method: "POST", body: { display_index: displayIndex } },
	);
}

// 局部更新节点的 DDNS 配置绑定，同时按绑定数量自动维护 enable_ddns
// Partially update an agent's DDNS profile bindings and derive enable_ddns from whether any profile is bound
export async function updateAgentDdnsBinding(
	agentId: string,
	ddnsProfiles: string[],
): Promise<void> {
	await adminRequest(
		`/api/v1/admin/agents/${encodeURIComponent(agentId)}/metadata`,
		{
			method: "POST",
			body: {
				enable_ddns: ddnsProfiles.length > 0,
				ddns_profiles: ddnsProfiles,
			},
		},
	);
}

function normalizeCredential(value: unknown): IssuedAgentCredential {
	const record = asRecord(value);
	if (!record) throw new Error("Invalid credential response");
	const agentId = asString(record.agent_id);
	const token = asString(record.token);
	if (!agentId || !token) throw new Error("Invalid credential response");
	return { agent_id: agentId, token };
}

export async function createAdminAgent(): Promise<IssuedAgentCredential> {
	const data = await adminRequest<Record<string, unknown>>(
		"/api/v1/admin/agents",
		{ method: "POST", body: {} },
	);
	return normalizeCredential(data);
}

export async function rotateAdminAgent(
	agentId: string,
): Promise<IssuedAgentCredential> {
	const data = await adminRequest<Record<string, unknown>>(
		`/api/v1/admin/agents/${encodeURIComponent(agentId)}/rotate`,
		{ method: "POST", body: {} },
	);
	return normalizeCredential(data);
}

export async function deleteAdminAgent(agentId: string): Promise<void> {
	await adminRequest(
		`/api/v1/admin/agents/${encodeURIComponent(agentId)}/delete`,
		{ method: "POST", body: {} },
	);
}

export async function fetchAgentInstall(
	agentId: string,
): Promise<IssuedAgentCredential> {
	const data = await adminRequest<Record<string, unknown>>(
		`/api/v1/admin/agents/${encodeURIComponent(agentId)}/install`,
		{ method: "GET" },
	);
	return normalizeCredential(data);
}

function normalizeInterface(value: unknown): AdminAgentInterface | null {
	const record = asRecord(value);
	if (!record) return null;
	const name = asString(record.name);
	if (!name) return null;
	return {
		name,
		mac_address: asNullableString(record.mac_address),
		ipv4_addrs: asStringArray(record.ipv4_addrs),
		ipv6_addrs: asStringArray(record.ipv6_addrs),
		rx_bytes: asNumber(record.rx_bytes, 0),
		tx_bytes: asNumber(record.tx_bytes, 0),
	};
}

export async function getAdminAgentDetail(
	agentId: string,
): Promise<AdminAgentDetail> {
	const data = await adminRequest<Record<string, unknown>>(
		`/api/v1/admin/agents/${encodeURIComponent(agentId)}/detail`,
		{ method: "GET" },
	);
	const root = asRecord(data) ?? {};
	const record = asRecord(root.agent) ?? root;
	const rawInterfaces = Array.isArray(record.interfaces)
		? record.interfaces
		: [];
	return {
		agent_id: asString(record.agent_id) || agentId,
		hostname: asNullableString(record.hostname),
		display_name: asNullableString(record.display_name),
		os: asNullableString(record.os),
		os_name: asNullableString(record.os_name),
		os_version: asNullableString(record.os_version),
		arch: asNullableString(record.arch),
		cpu_model: asNullableString(record.cpu_model),
		agent_version: asNullableString(record.agent_version),
		region: asNullableString(record.region),
		online: asBoolean(record.online, false),
		last_seen_ms:
			typeof record.last_seen_ms === "number" ? record.last_seen_ms : null,
		created_at_ms:
			typeof record.created_at_ms === "number" ? record.created_at_ms : null,
		egress_ipv4: asNullableString(record.egress_ipv4),
		egress_ipv6: asNullableString(record.egress_ipv6),
		interfaces: rawInterfaces
			.map(normalizeInterface)
			.filter((item): item is AdminAgentInterface => item !== null),
	};
}

export async function clearAgentReports(agentId?: string): Promise<number> {
	const data = await adminRequest<Record<string, unknown>>(
		"/api/v1/admin/history/reports/clear",
		{
			method: "POST",
			body: agentId ? { agent_id: agentId } : {},
		},
	);
	return asNumber(asRecord(data)?.deleted, 0);
}
