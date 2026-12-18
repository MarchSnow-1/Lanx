// 轮询间隔与页面可见性感知辅助，统一下拉刷新节奏
//
// Polling interval and visibility awareness helper for a consistent refresh cadence

import getEnv from "@/lib/env-entry";

// 轮询间隔：读取运行时配置，缺省或非法值回退到调用方提供的默认毫秒数
// Polling interval: read runtime config and fall back to the caller's default milliseconds when absent or invalid
export function getClientPollingInterval(fallback: number): number {
	const configured = Number.parseInt(
		getEnv("NEXT_PUBLIC_NezhaFetchInterval") || "",
		10,
	);
	if (!Number.isFinite(configured) || configured < 1000 || configured > 60000) {
		return fallback;
	}
	return configured;
}
