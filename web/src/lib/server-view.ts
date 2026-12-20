// 服务器视图映射模块，把 Lanx API 响应转换为前台展示模型
//
// Server view mapping module converting Lanx API responses into dashboard display models

import type {
	DashboardHost,
	DashboardStatus,
	NezhaAPISafe,
	ServerApi,
	ServerDataWithTimestamp,
} from "@/lib/drivers/types";
import type {
	AgentReport,
	AgentSummary,
	Metrics,
	PublicAgentDetail,
	PublicAgentSummary,
} from "@/types/lanx-api";

// 把 Lanx 响应转换成 NezhaDash 组件使用的视图结构；所有展示字段均来自接口，不在组件内重算业务数据
// Convert Lanx responses into the view structures used by NezhaDash components; display fields come from the API rather than business recomputation in components

interface Metadata {
	agent_id: string;
	hostname: string;
	os: string;
	arch: string;
	agent_version: string;
	os_name: string | null;
	os_version: string | null;
	cpu_model: string | null;
	region: string | null;
	public_ip: string | null;
	display_name: string | null;
	tags: string[];
	group_name: string | null;
	display_index: number;
	hide_for_guest: boolean;
	note: string | null;
	public_note: string | null;
}

function metadataFromAgent(agent: AgentSummary): Metadata {
	return {
		agent_id: agent.agent_id,
		hostname: agent.hostname,
		os: agent.os,
		arch: agent.arch,
		agent_version: agent.agent_version ?? "",
		os_name: agent.os_name ?? null,
		os_version: agent.os_version ?? null,
		cpu_model: agent.cpu_model ?? null,
		region: agent.region ?? null,
		public_ip: agent.public_ip ?? null,
		display_name: agent.display_name ?? null,
		tags: Array.isArray(agent.tags) ? agent.tags : [],
		group_name: agent.group_name ?? null,
		display_index: agent.display_index ?? 0,
		hide_for_guest: agent.hide_for_guest ?? false,
		note: agent.note ?? null,
		public_note: agent.public_note ?? null,
	};
}

function metadataFromPublic(agent: PublicAgentSummary): Metadata {
	return {
		agent_id: agent.agent_id,
		hostname: agent.hostname,
		os: agent.os,
		arch: agent.arch,
		agent_version: agent.agent_version ?? "",
		os_name: agent.os_name ?? null,
		os_version: agent.os_version ?? null,
		cpu_model: agent.cpu_model ?? null,
		region: agent.region ?? null,
		public_ip: agent.public_ip ?? null,
		display_name: agent.display_name ?? null,
		tags: Array.isArray(agent.tags) ? agent.tags : [],
		group_name: agent.group_name ?? null,
		display_index: agent.display_index ?? 0,
		hide_for_guest: false,
		note: null,
		public_note: agent.public_note ?? null,
	};
}

function sumDisk(metrics: Metrics | null, field: "total_bytes" | "used_bytes") {
	return (metrics?.disks ?? []).reduce(
		(sum, disk) => sum + (disk[field] ?? 0),
		0,
	);
}

function isVirtualOrLoopbackInterface(name: string): boolean {
	const lower = name.trim().toLowerCase();
	return (
		lower === "lo" ||
		lower.startsWith("lo:") ||
		lower.includes("loopback") ||
		lower.startsWith("veth") ||
		lower.startsWith("docker") ||
		lower.startsWith("br-") ||
		lower.startsWith("virbr") ||
		lower.startsWith("vmnet") ||
		lower.startsWith("tun") ||
		lower.startsWith("tap") ||
		lower.startsWith("utun") ||
		lower.startsWith("wg") ||
		lower.includes("tailscale") ||
		lower.includes("wintun") ||
		lower.includes("clash") ||
		lower.includes("mihomo") ||
		lower.includes("sing-box") ||
		lower.includes("zerotier") ||
		lower.includes("vethernet") ||
		lower.includes("hyper-v") ||
		lower.includes("wsl") ||
		lower.includes("teredo") ||
		lower.includes("isatap") ||
		lower.includes("flannel") ||
		lower.includes("cni") ||
		lower.includes("kube") ||
		lower.includes("virtual") ||
		lower.includes("npcap") ||
		lower.includes("meta") ||
		lower.includes("vpn")
	);
}

function sumNetwork(
	metrics: Metrics | null,
	field: "rx_bytes" | "tx_bytes" | "rx_bytes_per_sec" | "tx_bytes_per_sec",
) {
	const all = metrics?.networks ?? [];
	const physical = all.filter(
		(network) => !isVirtualOrLoopbackInterface(network.interface),
	);
	const active = physical.length > 0 ? physical : all;
	return active.reduce((sum, network) => sum + (network[field] ?? 0), 0);
}

function tagList(meta: Metadata): string[] {
	return [
		...new Set(
			[meta.group_name, ...meta.tags].filter((tag): tag is string =>
				Boolean(tag),
			),
		),
	];
}

function buildHost(meta: Metadata, metrics: Metrics | null): DashboardHost {
	const uptime = metrics?.uptime_seconds ?? 0;
	const lastSeenMs = 0;
	// 以接口上报时间或当前时间推导启动时刻，仅用于 Boot Time 展示
	// Derive boot time from the report timestamp or current time for Boot Time display only
	const boot = Math.floor((lastSeenMs || Date.now()) / 1000 - uptime);
	return {
		Platform: meta.os_name || meta.os || "",
		PlatformVersion: meta.os_version || "",
		CPU: meta.cpu_model ? [meta.cpu_model] : [],
		MemTotal: metrics?.memory.total_bytes ?? 0,
		DiskTotal: sumDisk(metrics, "total_bytes"),
		SwapTotal: metrics?.memory.swap_total_bytes ?? 0,
		Arch: meta.arch,
		BootTime: Math.max(0, boot),
		CountryCode: meta.region || "",
		Version: meta.agent_version,
	};
}

function buildStatus(metrics: Metrics | null): DashboardStatus {
	return {
		CPU: metrics?.cpu.usage_percent ?? 0,
		MemUsed: metrics?.memory.used_bytes ?? 0,
		SwapUsed: metrics?.memory.swap_used_bytes ?? 0,
		DiskUsed: sumDisk(metrics, "used_bytes"),
		NetInTransfer: sumNetwork(metrics, "rx_bytes"),
		NetOutTransfer: sumNetwork(metrics, "tx_bytes"),
		NetInSpeed: sumNetwork(metrics, "rx_bytes_per_sec"),
		NetOutSpeed: sumNetwork(metrics, "tx_bytes_per_sec"),
		Uptime: metrics?.uptime_seconds ?? 0,
		Load1: metrics?.load?.one ?? null,
		Load5: metrics?.load?.five ?? null,
		Load15: metrics?.load?.fifteen ?? null,
		TcpConnCount: metrics?.connections?.tcp ?? 0,
		UdpConnCount: metrics?.connections?.udp ?? 0,
		ProcessCount: metrics?.processes?.total ?? 0,
	};
}

function assemble(
	meta: Metadata,
	metrics: Metrics | null,
	online: boolean,
	lastSeenMs: number,
	bootAnchorMs: number,
): NezhaAPISafe {
	const tags = tagList(meta);
	const host = buildHost(meta, metrics);
	if (host.BootTime <= 0 || bootAnchorMs > 0) {
		host.BootTime = Math.max(
			0,
			Math.floor(
				(bootAnchorMs || lastSeenMs || Date.now()) / 1000 -
					(metrics?.uptime_seconds ?? 0),
			),
		);
	}
	return {
		id: meta.agent_id,
		name: meta.display_name || meta.hostname || meta.agent_id,
		tag: tags[0] ?? "",
		tags,
		group_name: meta.group_name,
		last_active: Math.floor(lastSeenMs / 1000),
		online_status: online,
		display_index: meta.display_index,
		hide_for_guest: meta.hide_for_guest,
		public_ip: meta.public_ip,
		note: meta.note,
		public_note: meta.public_note,
		host,
		status: buildStatus(metrics),
	};
}

export function dashboardServerFromAgent(agent: AgentSummary): NezhaAPISafe {
	const meta = metadataFromAgent(agent);
	const report = agent.latest;
	return assemble(
		meta,
		report?.metrics ?? null,
		agent.online,
		agent.last_seen_ms,
		report?.timestamp_ms ?? agent.last_seen_ms,
	);
}

export function dashboardServerFromPublic(
	agent: PublicAgentSummary,
): NezhaAPISafe {
	const meta = metadataFromPublic(agent);
	const metrics: Metrics = {
		cpu: { usage_percent: agent.cpu_percent ?? 0 },
		memory: {
			total_bytes: agent.memory_total_bytes ?? 0,
			used_bytes: agent.memory_used_bytes ?? 0,
			available_bytes: Math.max(
				0,
				(agent.memory_total_bytes ?? 0) - (agent.memory_used_bytes ?? 0),
			),
			swap_total_bytes: agent.swap_total_bytes ?? 0,
			swap_used_bytes: agent.swap_used_bytes ?? 0,
		},
		disks: [
			{
				name: "example-disk",
				total_bytes: agent.disk_total_bytes ?? 0,
				used_bytes: agent.disk_used_bytes ?? 0,
				available_bytes: Math.max(
					0,
					(agent.disk_total_bytes ?? 0) - (agent.disk_used_bytes ?? 0),
				),
				read_bytes_per_sec: 0,
				write_bytes_per_sec: 0,
			},
		],
		networks: [
			{
				interface: "example0",
				rx_bytes: agent.net_rx_bytes ?? 0,
				tx_bytes: agent.net_tx_bytes ?? 0,
				rx_bytes_per_sec: agent.net_rx_bytes_per_sec ?? 0,
				tx_bytes_per_sec: agent.net_tx_bytes_per_sec ?? 0,
			},
		],
		load: agent.load,
		uptime_seconds: agent.uptime_seconds ?? 0,
	};
	return assemble(
		meta,
		metrics,
		agent.online,
		agent.last_seen_ms,
		agent.last_seen_ms,
	);
}

export function dashboardServerFromPublicDetail(
	detail: PublicAgentDetail,
): NezhaAPISafe {
	const meta = metadataFromPublic(detail.agent);
	return assemble(
		meta,
		detail.agent.latest.metrics,
		detail.agent.online,
		detail.agent.last_seen_ms,
		detail.agent.latest.timestamp_ms,
	);
}

export function dashboardServerFromReport(
	base: NezhaAPISafe,
	report: AgentReport,
): NezhaAPISafe {
	const meta: Metadata = {
		agent_id: base.id,
		hostname: base.name,
		os: base.host.Platform,
		arch: base.host.Arch,
		agent_version: base.host.Version,
		os_name: report.os_name ?? null,
		os_version: report.os_version ?? null,
		cpu_model: report.cpu_model ?? base.host.CPU[0] ?? null,
		region: report.region ?? base.host.CountryCode ?? null,
		public_ip: report.public_ip ?? base.public_ip,
		display_name: base.name,
		tags: base.tags,
		group_name: base.group_name,
		display_index: base.display_index,
		hide_for_guest: base.hide_for_guest,
		note: base.note,
		public_note: base.public_note,
	};
	return assemble(
		meta,
		report.metrics,
		base.online_status,
		report.timestamp_ms,
		report.timestamp_ms,
	);
}

export function buildServerApi(servers: NezhaAPISafe[]): ServerApi {
	const data: ServerApi = {
		live_servers: 0,
		offline_servers: 0,
		total_out_bandwidth: 0,
		total_in_bandwidth: 0,
		total_out_speed: 0,
		total_in_speed: 0,
		result: servers,
	};
	for (const server of servers) {
		if (server.online_status) {
			data.live_servers += 1;
			data.total_out_bandwidth += server.status.NetOutTransfer;
			data.total_in_bandwidth += server.status.NetInTransfer;
			data.total_out_speed += server.status.NetOutSpeed;
			data.total_in_speed += server.status.NetInSpeed;
		} else {
			data.offline_servers += 1;
		}
	}
	return data;
}

export function historyFromReports(
	base: NezhaAPISafe,
	reports: AgentReport[],
): ServerDataWithTimestamp[] {
	return reports.map((report) => {
		const view = dashboardServerFromReport(base, report);
		return {
			timestamp: report.timestamp_ms,
			data: {
				live_servers: view.online_status ? 1 : 0,
				offline_servers: view.online_status ? 0 : 1,
				total_out_bandwidth: view.status.NetOutTransfer,
				total_in_bandwidth: view.status.NetInTransfer,
				total_out_speed: view.status.NetOutSpeed,
				total_in_speed: view.status.NetInSpeed,
				result: [view],
			},
		};
	});
}
