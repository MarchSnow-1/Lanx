// 管理后台登录态接口：读取当前会话并退出登录
// Admin session endpoints: read the current session and sign out

import type { AdminSession } from "@/admin/types/admin";
import { adminRequest, asNullableString, asRecord } from "./http";

export async function fetchAdminSession(
	signal?: AbortSignal,
): Promise<AdminSession> {
	const data = await adminRequest<Record<string, unknown>>(
		"/api/v1/auth/session",
		{
			signal,
		},
	);
	const record = asRecord(data) ?? {};
	return {
		authenticated: record.authenticated === true,
		expires_in_seconds:
			typeof record.expires_in_seconds === "number"
				? record.expires_in_seconds
				: null,
		username: asNullableString(record.username),
	};
}

export async function logoutAdmin(): Promise<void> {
	// 服务端要求 JSON Content-Type，空对象请求体同时满足该检查
	// The server requires a JSON Content-Type; an empty object body satisfies that check
	await adminRequest("/api/v1/auth/logout", { method: "POST", body: {} });
}
