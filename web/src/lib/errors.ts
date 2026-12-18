// 前台错误映射模块，把 API 失败状态转换为本地化提示而不暴露原始英文或服务端代号
//
// Dashboard error mapping module turning API failures into localized messages without exposing raw English or server codes

import {
	ApiError,
	CLIENT_ERROR_INVALID_RESPONSE,
	CLIENT_ERROR_NETWORK,
} from "@/lib/http";

type ErrorTranslator = (key: string) => string;

export function describeFrontendError(
	error: unknown,
	t: ErrorTranslator,
): string {
	if (error instanceof ApiError) {
		if (error.code === CLIENT_ERROR_NETWORK) return t("network");
		if (error.code === CLIENT_ERROR_INVALID_RESPONSE) {
			return t("invalidResponse");
		}
		if (error.status === 401) return t("unauthorized");
		if (error.status === 404) return t("notFound");
		if (error.status === 413) return t("payloadTooLarge");
		if (error.status === 429) return t("rateLimited");
		if (error.status >= 500) return t("unavailable");
		return t("generic");
	}
	return t("generic");
}
