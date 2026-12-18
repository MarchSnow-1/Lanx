// 流量查询的日期范围工具：按 UTC 日历日计算 from/to，默认 30 天（含今天）
// Traffic query date helpers: compute from/to by UTC calendar day, defaulting to 30 days including today

export const TRAFFIC_DAY_OPTIONS = [7, 30] as const;
export type TrafficDays = (typeof TRAFFIC_DAY_OPTIONS)[number];
export const DEFAULT_TRAFFIC_DAY_COUNT: TrafficDays = 30;

function pad2(value: number): string {
	return String(value).padStart(2, "0");
}

export function utcDayString(date: Date): string {
	return `${date.getUTCFullYear()}-${pad2(date.getUTCMonth() + 1)}-${pad2(date.getUTCDate())}`;
}

export function trafficDateRange(
	days: number = DEFAULT_TRAFFIC_DAY_COUNT,
	nowMs: number = Date.now(),
): { from: string; to: string } {
	const safeDays = Number.isFinite(days) ? Math.max(1, Math.floor(days)) : 30;
	const now = new Date(nowMs);
	const toUtcMs = Date.UTC(
		now.getUTCFullYear(),
		now.getUTCMonth(),
		now.getUTCDate(),
	);
	const from = new Date(toUtcMs - (safeDays - 1) * 86_400_000);
	return { from: utcDayString(from), to: utcDayString(new Date(toUtcMs)) };
}
