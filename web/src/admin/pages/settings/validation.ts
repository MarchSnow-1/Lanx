// 系统设置表单校验工具与错误类型定义
// Validation helpers and error types for admin settings sections

export interface SettingsErrors {
	site_title?: string;
	site_description?: string;
	report_http_url?: string;
	report_ws_url?: string;
	report_tcp_url?: string;
	report_channels?: string;
	web_listen?: string;
	web_tls_cert?: string;
	web_tls_key?: string;
	http_tls_cert?: string;
	http_tls_key?: string;
	ws_tls_cert?: string;
	ws_tls_key?: string;
	tls_reload_interval_seconds?: string;
	http_listen?: string;
	ws_listen?: string;
	tcp_listen?: string;
	offline_missed_reports?: string;
	offline_after_seconds?: string;
}

export function isUrlWithProtocols(
	value: string,
	protocols: string[],
): boolean {
	try {
		const parsed = new URL(value);
		return protocols.includes(parsed.protocol);
	} catch {
		return false;
	}
}

export function isSocketAddr(value: string): boolean {
	const trimmed = value.trim();
	if (trimmed === "") return true;
	const match = /^(?:\[([^\]]+)\]|(\d{1,3}(?:\.\d{1,3}){3})):(\d{1,5})$/.exec(
		trimmed,
	);
	if (!match) return false;
	const port = Number(match[3]);
	if (!Number.isInteger(port) || port < 1 || port > 65535) return false;
	if (match[2]) {
		return match[2].split(".").every((octet) => {
			const n = Number(octet);
			return Number.isInteger(n) && n >= 0 && n <= 255;
		});
	}
	return Boolean(match[1]?.includes(":"));
}
