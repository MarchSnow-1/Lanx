// DDNS 表单常量、校验工具与错误类型定义
// DDNS form constants, validation helpers, and field error types

import { hasControlCharacter } from "@/admin/lib/validation";

export const webhookURLExample =
	"https://ddns.example.com/update?hostname=#domain#&type=#record#&ip=#ip#";

export const webhookRequestBodyExample = `{
  "ip": "#ip#",
  "domain": "#domain#"
}`;

export const DDNS_METHOD_OPTIONS = [
	{ value: "1", label: "GET" },
	{ value: "2", label: "POST" },
	{ value: "3", label: "PATCH" },
	{ value: "4", label: "DELETE" },
	{ value: "5", label: "PUT" },
];

export const DDNS_REQUEST_TYPE_OPTIONS = [
	{ value: "1", label: "JSON" },
	{ value: "2", label: "Form" },
];

// 判断网卡地址是否可用于 DDNS，排除回环、链路本地与未指定地址
// Check whether an interface address can be used for DDNS, excluding loopback, link-local and unspecified addresses
export function isSelectableInterfaceAddress(
	address: string,
	version: "ipv4" | "ipv6",
): boolean {
	const trimmed = address.trim().split("%")[0];
	if (!trimmed) return false;
	if (version === "ipv4") {
		const parts = trimmed.split(".");
		if (
			parts.length !== 4 ||
			parts.some((part) => !/^\d{1,3}$/.test(part) || Number(part) > 255)
		) {
			return false;
		}
		return !(
			trimmed.startsWith("127.") ||
			trimmed.startsWith("169.254.") ||
			trimmed === "0.0.0.0"
		);
	}
	const lower = trimmed.toLowerCase();
	return !(lower === "::" || lower === "::1" || lower.startsWith("fe80:"));
}

export const MAX_NAME_LENGTH = 128;
export const MAX_DOMAINS = 256;
export const UNBOUND_AGENT_VALUE = "__none__";
export const NO_GROUP_VALUE = "__none__";

// 将提供商内部标识转换为可读名称，未知值保留原文
// Map internal provider identifiers to human-readable labels, keeping unknown values as-is
export function formatDdnsProviderLabel(
	provider: string,
	t: (key: string, options?: Record<string, unknown>) => string,
): string {
	return t(`DDNSForm.ProviderLabels.${provider}`, { defaultValue: provider });
}

// 按逗号或换行拆分域名列表并去掉空白项
// Split the comma or newline separated domain list and drop empty entries
export function splitDomains(value: string): string[] {
	return value
		.split(/[,\n]+/)
		.map((domain) => domain.trim())
		.filter(Boolean);
}

// 判断前端输入是否像合法域名，国际化域名交给服务端做 IDNA 转换
// Check whether frontend input looks like a domain; the server converts internationalised domains with IDNA
export function isValidDdnsDomain(value: string): boolean {
	const trimmed = value.trim().replace(/\.$/, "");
	if (!trimmed || trimmed.length > 253) return false;
	return trimmed.split(".").every((label) => {
		if (!label || label.length > 63) return false;
		if (label.startsWith("-") || label.endsWith("-")) return false;
		return /^[A-Za-z0-9\u00a1-\uffff-]+$/.test(label);
	});
}

// 判断 webhook 地址是否为不带用户信息的 HTTP(S) 地址
// Check whether a webhook URL is an HTTP(S) URL without user information
export function isValidWebhookUrl(value: string): boolean {
	const trimmed = value.trim();
	if (
		!trimmed ||
		hasControlCharacter(trimmed) ||
		/\s/.test(trimmed) ||
		!(trimmed.startsWith("http://") || trimmed.startsWith("https://"))
	) {
		return false;
	}
	try {
		const parsed = new URL(trimmed.replace(/#/g, "%23"));
		return (
			(parsed.protocol === "http:" || parsed.protocol === "https:") &&
			!parsed.username &&
			!parsed.password
		);
	} catch {
		return false;
	}
}

function parseJsonObject(value: string): Record<string, unknown> | null {
	try {
		const parsed: unknown = JSON.parse(value);
		if (
			typeof parsed !== "object" ||
			parsed === null ||
			Array.isArray(parsed)
		) {
			return null;
		}
		return parsed as Record<string, unknown>;
	} catch {
		return null;
	}
}

export function isValidHeadersJson(value: string): boolean {
	const parsed = parseJsonObject(value);
	if (!parsed) return false;
	if (Object.keys(parsed).length > 64) return false;
	return Object.entries(parsed).every(
		([name, headerValue]) =>
			name.length > 0 &&
			name.length <= 128 &&
			/^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/.test(name) &&
			typeof headerValue === "string" &&
			headerValue.length <= 2048 &&
			!headerValue.includes("\r") &&
			!headerValue.includes("\n") &&
			!headerValue.includes("\0"),
	);
}

export function isValidBodyJson(value: string, requestType: number): boolean {
	const parsed = parseJsonObject(value);
	if (!parsed) return false;
	if (requestType !== 2) return true;
	if (Object.keys(parsed).length > 64) return false;
	return Object.values(parsed).every(
		(entry) => typeof entry === "string" && entry.length <= 2048,
	);
}

export interface DdnsFieldErrors {
	name?: string;
	provider?: string;
	domains?: string;
	maxRetries?: string;
	accessId?: string;
	accessSecret?: string;
	webhookUrl?: string;
	webhookHeaders?: string;
	webhookRequestBody?: string;
}
