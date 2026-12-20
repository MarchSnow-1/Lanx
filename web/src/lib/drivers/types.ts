// NezhaDash 组件消费的前台视图结构，由 Lanx API 响应在数据层适配生成
// Dashboard view structures consumed by NezhaDash components, built from Lanx API responses in the data layer
export interface DashboardHost {
	Platform: string;
	PlatformVersion: string;
	CPU: string[];
	MemTotal: number;
	DiskTotal: number;
	SwapTotal: number;
	Arch: string;
	BootTime: number;
	CountryCode: string;
	Version: string;
}

export interface DashboardStatus {
	CPU: number;
	MemUsed: number;
	SwapUsed: number;
	DiskUsed: number;
	NetInTransfer: number;
	NetOutTransfer: number;
	NetInSpeed: number;
	NetOutSpeed: number;
	Uptime: number;
	Load1: number | null;
	Load5: number | null;
	Load15: number | null;
	TcpConnCount: number;
	UdpConnCount: number;
	ProcessCount: number;
}

export type NezhaAPISafe = {
	id: string;
	name: string;
	tag: string;
	tags: string[];
	group_name: string | null;
	last_active: number;
	online_status: boolean;
	display_index: number;
	hide_for_guest: boolean;
	public_ip: string | null;
	note: string | null;
	public_note: string | null;
	host: DashboardHost;
	status: DashboardStatus;
};

export interface ServerApi {
	live_servers: number;
	offline_servers: number;
	total_out_bandwidth: number;
	total_in_bandwidth: number;
	total_out_speed: number;
	total_in_speed: number;
	result: NezhaAPISafe[];
}

export interface ServerDataWithTimestamp {
	timestamp: number;
	data: ServerApi;
}
