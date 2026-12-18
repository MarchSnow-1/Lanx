// Lanx API 请求封装：同源 fetch、JSON 外壳校验与固定错误代号
// Lanx API request wrapper: same-origin fetch, JSON envelope checks and fixed error codes

// 客户端本地错误代号，与服务端返回的固定代号分开命名
// Client-only error codes, kept apart from the fixed server error codes
export const CLIENT_ERROR_NETWORK = "network_error";
export const CLIENT_ERROR_INVALID_RESPONSE = "invalid_response";

export class ApiError extends Error {
	constructor(
		message: string,
		public readonly status: number,
		public readonly info: unknown,
		public readonly code: string = "internal_error",
	) {
		super(message);
		this.name = "ApiError";
	}
}

export function isUnauthorizedError(error: unknown): boolean {
	return error instanceof ApiError && error.status === 401;
}

export type ApiRequestOptions = Pick<RequestInit, "signal">;

/**
 * 发送同源请求并解析 Lanx 的 JSON 外壳；非 2xx 或外壳不是 `{ok:true,...}` 时抛出 ApiError
 * Send a same-origin request and unwrap the Lanx JSON envelope; throw ApiError on non-2xx or a non-`{ok:true}` body
 */
export async function requestJson<T>(
	url: string,
	init?: RequestInit,
	httpErrorMessage?: string | ((response: Response) => string),
): Promise<T> {
	let response: Response;
	try {
		response = await fetch(url, {
			method: init?.method ?? "GET",
			credentials: "same-origin",
			cache: "no-store",
			...init,
			headers: {
				Accept: "application/json",
				...(init?.body !== undefined
					? { "Content-Type": "application/json" }
					: {}),
			},
		});
	} catch {
		throw new ApiError(
			"Network request failed",
			0,
			undefined,
			CLIENT_ERROR_NETWORK,
		);
	}

	const failureMessage =
		typeof httpErrorMessage === "function"
			? httpErrorMessage(response)
			: httpErrorMessage;

	let data: unknown;
	try {
		data = await response.json();
	} catch {
		data = null;
	}

	if (!response.ok) {
		const code =
			typeof data === "object" &&
			data !== null &&
			"error" in data &&
			typeof data.error === "string" &&
			data.error.length > 0
				? data.error
				: "internal_error";
		throw new ApiError(
			failureMessage || code || `HTTP ${response.status}`,
			response.status,
			data,
			code,
		);
	}
	if (
		typeof data !== "object" ||
		data === null ||
		!("ok" in data) ||
		data.ok !== true
	) {
		throw new ApiError(
			"Invalid API response",
			response.status,
			data,
			CLIENT_ERROR_INVALID_RESPONSE,
		);
	}
	return data as T;
}
