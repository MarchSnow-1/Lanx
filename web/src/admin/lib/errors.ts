// 管理后台错误本地化：按错误码映射到三语提示，未知错误回退到本地化通用文案
// Admin error localization: map error codes to three-language messages and fall back to a localized generic text for unknown errors

import { AdminApiError } from "@/admin/api/http";
import adminI18n from "@/admin/lib/i18n";

const ERROR_KEYS: Readonly<Record<string, string>> = {
	network_error: "Admin.Error.network",
	invalid_response: "Admin.Error.invalidResponse",
	unauthorized: "Admin.Error.unauthorized",
	rate_limited: "Admin.Error.rateLimited",
	bad_request: "Admin.Error.badRequest",
	not_found: "Admin.Error.notFound",
	method_not_allowed: "Admin.Error.methodNotAllowed",
	payload_too_large: "Admin.Error.payloadTooLarge",
	internal_error: "Admin.Error.internal",
	auth_not_configured: "Admin.Error.notConfigured",
	invalid_credentials: "Admin.Error.invalidCredentials",
	at_least_one_factor_required: "Admin.Security.PolicyAtLeastOne",
	cannot_delete_last_required_passkey: "Admin.Security.PasskeyRequiredKeepOne",
	token_unavailable: "Admin.Error.tokenUnavailable",
	duplicate_display_name: "Admin.Error.duplicateDisplayName",
	insecure_listen_not_allowed: "Admin.Error.insecureListenNotAllowed",
	listen_bind_failed: "Admin.Error.listenBindFailed",
	web_tls_pair_required: "Admin.Error.webTlsPairRequired",
	restart_unavailable: "Admin.Error.restartUnavailable",
};

// 返回用于展示的翻译键；原始 message 与 code 只保留在 AdminApiError 中供调试
// Return the translation key for display; the raw message and code stay in AdminApiError for debugging only
export function adminErrorKey(error: unknown): string {
	if (error instanceof AdminApiError) {
		return ERROR_KEYS[error.code] ?? "Admin.Error.generic";
	}
	return "Admin.Error.generic";
}

// 返回当前管理端语言下的本地化文案；错误实例缺失时回退通用文案，不把服务端返回的原文或错误码直接展示给用户
// Return the localized text in the current admin language; fall back to the generic text when the error instance is absent, and do not show raw server text or error codes
export function adminErrorMessage(error: unknown): string {
	return String(adminI18n.t(adminErrorKey(error)));
}
