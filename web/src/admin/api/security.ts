// 管理后台安全与多因素认证接口：登录认证策略、TOTP 动态口令与 Passkey 通行密钥管理
// Admin security and MFA endpoints: login authentication policy, TOTP two-factor auth, and Passkey management

import { adminRequest, asRecord, asString } from "./http";

export interface SecurityPolicy {
	require_password: boolean;
	require_totp: boolean;
	require_passkey: boolean;
}

export interface PasskeyInfo {
	id: string;
	name: string;
	created_at: string;
}

export interface SecurityStatus {
	policy: SecurityPolicy;
	totp_enabled: boolean;
	passkeys: PasskeyInfo[];
}

export interface TotpSetupResponse {
	secret: string;
	otpauth_uri: string;
}

export interface PasskeyRegisterStartResponse {
	challenge: string;
	rp: {
		id: string;
		name: string;
	};
	user: {
		id: string;
		name: string;
		displayName: string;
	};
	pubKeyCredParams: Array<{
		type: "public-key";
		alg: number;
	}>;
	timeout?: number;
	excludeCredentials?: Array<{
		id: string;
		type: "public-key";
		transports?: AuthenticatorTransport[];
	}>;
	authenticatorSelection?: AuthenticatorSelectionCriteria;
	attestation?: AttestationConveyancePreference;
}

export interface PasskeyRegisterFinishInput {
	name: string;
	client_data_json: string;
	attestation_object: string;
}

export function base64urlToBuffer(base64url: string): ArrayBuffer {
	const padding = "=".repeat((4 - (base64url.length % 4)) % 4);
	const base64 = (base64url + padding).replace(/-/g, "+").replace(/_/g, "/");
	const binary = atob(base64);
	const bytes = new Uint8Array(binary.length);
	for (let i = 0; i < binary.length; i++) {
		bytes[i] = binary.charCodeAt(i);
	}
	return bytes.buffer;
}

export function bufferToBase64url(buffer: ArrayBuffer): string {
	const bytes = new Uint8Array(buffer);
	let binary = "";
	for (let i = 0; i < bytes.byteLength; i++) {
		binary += String.fromCharCode(bytes[i]);
	}
	return btoa(binary)
		.replace(/\+/g, "-")
		.replace(/\//g, "_")
		.replace(/=+$/, "");
}

function normalizeSecurityStatus(value: unknown): SecurityStatus {
	const record = asRecord(value) ?? {};
	const policyRecord =
		asRecord(record.auth_policy) ?? asRecord(record.policy) ?? {};
	const passkeysRaw = Array.isArray(record.passkeys) ? record.passkeys : [];
	const passkeys: PasskeyInfo[] = passkeysRaw
		.map((item) => {
			const r = asRecord(item);
			if (!r) return null;
			const id = asString(r.id);
			if (!id) return null;
			const createdAt =
				asString(r.created_at) ||
				(typeof r.created_at_ms === "number"
					? new Date(r.created_at_ms).toISOString()
					: "");
			return {
				id,
				name: asString(r.name) ?? "",
				created_at: createdAt,
			};
		})
		.filter((item): item is PasskeyInfo => item !== null);

	return {
		policy: {
			require_password: Boolean(policyRecord.require_password ?? true),
			require_totp: Boolean(policyRecord.require_totp ?? false),
			require_passkey: Boolean(policyRecord.require_passkey ?? false),
		},
		totp_enabled: Boolean(record.totp_enabled ?? false),
		passkeys,
	};
}

export async function fetchSecurityStatus(
	signal?: AbortSignal,
): Promise<SecurityStatus> {
	const data = await adminRequest<Record<string, unknown>>(
		"/api/v1/admin/security",
		{ signal },
	);
	return normalizeSecurityStatus(data);
}

export async function updateSecurityPolicy(
	policy: SecurityPolicy,
): Promise<SecurityPolicy> {
	const data = await adminRequest<Record<string, unknown>>(
		"/api/v1/admin/security/policy",
		{ method: "POST", body: policy },
	);
	const record = asRecord(data) ?? {};
	const p = asRecord(record.auth_policy) ?? asRecord(record.policy) ?? record;
	return {
		require_password: Boolean(p.require_password ?? policy.require_password),
		require_totp: Boolean(p.require_totp ?? policy.require_totp),
		require_passkey: Boolean(p.require_passkey ?? policy.require_passkey),
	};
}

export async function setupTotp(): Promise<TotpSetupResponse> {
	const data = await adminRequest<Record<string, unknown>>(
		"/api/v1/admin/security/totp/setup",
		{ method: "POST" },
	);
	const record = asRecord(data) ?? {};
	return {
		secret: asString(record.secret) ?? "",
		otpauth_uri:
			asString(record.otpauth_uri) ??
			asString(record.otpauth_url) ??
			asString(record.uri) ??
			"",
	};
}

export async function enableTotp(code: string): Promise<void> {
	await adminRequest("/api/v1/admin/security/totp/enable", {
		method: "POST",
		body: { code },
	});
}

export async function disableTotp(password: string): Promise<void> {
	await adminRequest("/api/v1/admin/security/totp/disable", {
		method: "POST",
		body: { password },
	});
}

export async function startPasskeyRegistration(
	name: string,
): Promise<PasskeyRegisterStartResponse> {
	const data = await adminRequest<Record<string, unknown>>(
		"/api/v1/admin/security/passkey/register/start",
		{ method: "POST", body: { name } },
	);
	const record = asRecord(data) ?? {};
	const pk =
		asRecord(record.publicKey) ?? asRecord(record.public_key) ?? record;
	return pk as unknown as PasskeyRegisterStartResponse;
}

export async function finishPasskeyRegistration(
	input: PasskeyRegisterFinishInput,
): Promise<PasskeyInfo> {
	const data = await adminRequest<Record<string, unknown>>(
		"/api/v1/admin/security/passkey/register/finish",
		{ method: "POST", body: input },
	);
	const record = asRecord(data) ?? {};
	const pk = asRecord(record.passkey) ?? record;
	return {
		id: asString(pk.id) ?? "",
		name: asString(pk.name) ?? input.name,
		created_at: asString(pk.created_at) ?? new Date().toISOString(),
	};
}

export async function deletePasskey(id: string): Promise<void> {
	await adminRequest(
		`/api/v1/admin/security/passkey/${encodeURIComponent(id)}`,
		{ method: "DELETE" },
	);
}
