// 管理后台 API 请求封装：同源 Session Cookie、JSON 外壳校验与 401 通知
// Admin API request wrapper: same-origin session cookie, JSON envelope checks and 401 notification

export const ADMIN_UNAUTHORIZED_EVENT = "lanx-admin-unauthorized";

export class AdminApiError extends Error {
	constructor(
		message: string,
		public readonly status: number,
		public readonly code: string,
	) {
		super(message);
		this.name = "AdminApiError";
	}
}

function parseErrorCode(data: unknown): string {
	if (
		typeof data === "object" &&
		data !== null &&
		"error" in data &&
		typeof (data as { error: unknown }).error === "string"
	) {
		return (data as { error: string }).error;
	}
	return "internal_error";
}

export async function adminRequest<T = unknown>(
	path: string,
	init?: { method?: string; body?: unknown; signal?: AbortSignal },
): Promise<T> {
	const method = init?.method ?? "GET";
	const hasBody = init?.body !== undefined;
	let response: Response;
	try {
		response = await fetch(path, {
			method,
			credentials: "same-origin",
			cache: "no-store",
			signal: init?.signal,
			headers: {
				Accept: "application/json",
				...(hasBody ? { "Content-Type": "application/json" } : {}),
			},
			body: hasBody ? JSON.stringify(init?.body) : undefined,
		});
	} catch (error) {
		if (error instanceof DOMException && error.name === "AbortError") {
			throw error;
		}
		throw new AdminApiError("Network request failed", 0, "network_error");
	}
	let data: unknown = null;
	try {
		const text = await response.text();
		data = text === "" ? null : JSON.parse(text);
	} catch {
		data = null;
	}
	if (!response.ok) {
		const code = parseErrorCode(data);
		if (response.status === 401) {
			window.dispatchEvent(new Event(ADMIN_UNAUTHORIZED_EVENT));
		}
		throw new AdminApiError(code, response.status, code);
	}
	if (
		typeof data !== "object" ||
		data === null ||
		!("ok" in data) ||
		(data as { ok: unknown }).ok !== true
	) {
		throw new AdminApiError(
			"Invalid API response",
			response.status,
			"invalid_response",
		);
	}
	return data as T;
}

export function asRecord(value: unknown): Record<string, unknown> | null {
	return typeof value === "object" && value !== null && !Array.isArray(value)
		? (value as Record<string, unknown>)
		: null;
}

export function asString(value: unknown, fallback = ""): string {
	return typeof value === "string" ? value : fallback;
}

export function asNullableString(value: unknown): string | null {
	return typeof value === "string" ? value : null;
}

export function asBoolean(value: unknown, fallback = false): boolean {
	if (typeof value === "boolean") return value;
	if (typeof value === "string") return value === "true" || value === "1";
	return fallback;
}

export function asNumber(value: unknown, fallback = 0): number {
	if (typeof value === "number" && Number.isFinite(value)) return value;
	if (typeof value === "string" && value.trim() !== "") {
		const parsed = Number(value);
		if (Number.isFinite(parsed)) return parsed;
	}
	return fallback;
}

export function asStringArray(value: unknown): string[] {
	if (!Array.isArray(value)) return [];
	return value.filter((item): item is string => typeof item === "string");
}
