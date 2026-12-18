// 管理后台个人信息接口：读取当前管理员用户名与修改用户名/密码
// Admin profile endpoints: read the current administrator username and update username/password

import type { AdminProfile, AdminProfileUpdate } from "@/admin/types/admin";
import { adminRequest, asRecord, asString } from "./http";

function normalizeProfile(value: unknown): AdminProfile {
	const record = asRecord(value) ?? {};
	const profile = asRecord(record.profile) ?? record;
	const username = asString(profile.username);
	if (!username) throw new Error("Invalid profile response");
	return { username };
}

export async function fetchAdminProfile(
	signal?: AbortSignal,
): Promise<AdminProfile> {
	const data = await adminRequest<Record<string, unknown>>(
		"/api/v1/admin/profile",
		{ signal },
	);
	return normalizeProfile(data);
}

export async function updateAdminProfile(
	input: AdminProfileUpdate,
): Promise<AdminProfile> {
	const data = await adminRequest<Record<string, unknown>>(
		"/api/v1/admin/profile",
		{ method: "POST", body: input },
	);
	return normalizeProfile(data);
}
