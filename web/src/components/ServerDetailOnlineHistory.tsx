// Lanx 详情页在线历史组件，展示 SLA、在线区间与每日时长
//
// Lanx detail online history component showing SLA, online periods and daily durations

import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Card, CardContent } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { useOnlineHistory } from "@/hooks/use-online-history";
import { cn } from "@/lib/utils";
import type { OnlinePeriod } from "@/types/lanx-api";

// 在线历史与区间 SLA：提供 1/7/30 天选择与在线时段/每日时长信息，使用卡片与胶囊样式
// Online history and interval SLA: provide the 1/7/30-day selector plus period and daily-duration info in card and pill styles

const DAY_OPTIONS = [1, 7, 30] as const;

function formatDuration(milliseconds: number): string {
	const totalSeconds = Math.max(0, Math.floor(milliseconds / 1000));
	const days = Math.floor(totalSeconds / 86400);
	const hours = Math.floor((totalSeconds % 86400) / 3600);
	const minutes = Math.floor((totalSeconds % 3600) / 60);
	if (days > 0) return `${days}d ${hours}h ${minutes}m`;
	if (hours > 0) return `${hours}h ${minutes}m`;
	return `${minutes}m`;
}

function formatUtc(ms: number): string {
	return new Date(ms).toISOString().slice(5, 16).replace("T", " ");
}

function computeOfflinePeriods(
	windowStart: number,
	windowEnd: number,
	periods: OnlinePeriod[],
): OnlinePeriod[] {
	const sorted = [...periods].sort((a, b) => a.start_ms - b.start_ms);
	const offline: OnlinePeriod[] = [];
	let cursor = windowStart;
	for (const period of sorted) {
		const start = Math.max(windowStart, period.start_ms);
		const end = Math.min(windowEnd, period.end_ms);
		if (start > cursor) {
			offline.push({ start_ms: cursor, end_ms: start, ongoing: false });
		}
		cursor = Math.max(cursor, end);
	}
	if (cursor < windowEnd) {
		offline.push({ start_ms: cursor, end_ms: windowEnd, ongoing: false });
	}
	return offline;
}

export default function ServerDetailOnlineHistory({
	agent_id,
}: {
	agent_id: string;
}) {
	const { t } = useTranslation();
	const [days, setDays] = useState<number>(7);
	const query = useOnlineHistory(agent_id, days);
	const data = query.data;

	const offlineSeconds = useMemo(() => {
		if (!data) return 0;
		const windowMs = Math.max(0, data.window_end_ms - data.window_start_ms);
		return Math.max(0, windowMs - data.total_online_ms);
	}, [data]);

	const offlinePeriods = useMemo(() => {
		if (!data) return [];
		return computeOfflinePeriods(
			data.window_start_ms,
			data.window_end_ms,
			data.periods,
		);
	}, [data]);

	const dailyRows = useMemo(() => {
		if (!data) return [];
		const byDay = new Map(data.daily.map((day) => [day.day, day.online_ms]));
		const startDay = new Date(data.window_start_ms);
		const endDay = new Date(data.window_end_ms);
		const cursor = Date.UTC(
			startDay.getUTCFullYear(),
			startDay.getUTCMonth(),
			startDay.getUTCDate(),
		);
		const last = Date.UTC(
			endDay.getUTCFullYear(),
			endDay.getUTCMonth(),
			endDay.getUTCDate(),
		);
		const rows: Array<{ day: string; online_ms: number }> = [];
		for (let time = cursor; time <= last; time += 86_400_000) {
			const day = new Date(time).toISOString().slice(0, 10);
			rows.push({ day, online_ms: byDay.get(day) ?? 0 });
		}
		return rows;
	}, [data]);

	if (query.isPending) {
		return (
			<div className="flex flex-col gap-4">
				<Skeleton className="h-9 w-40 rounded-full" />
				<Skeleton className="h-[110px] w-full rounded-[5px]" />
				<Skeleton className="h-[170px] w-full rounded-[5px]" />
			</div>
		);
	}

	if (query.isError || !data) {
		return (
			<Card>
				<CardContent className="px-6 py-8 text-center">
					<p className="text-muted-foreground text-sm">
						{t("serverOnlineHistory.noData")}
					</p>
				</CardContent>
			</Card>
		);
	}

	const windowMs = Math.max(0, data.window_end_ms - data.window_start_ms);
	const sla = Number.isFinite(data.sla_percent)
		? Math.min(100, Math.max(0, data.sla_percent))
		: 0;

	return (
		<div className="flex flex-col gap-4">
			<div className="flex flex-wrap items-center justify-between gap-2">
				<div className="flex items-center gap-2">
					<span
						className={cn(
							"size-2 rounded-full",
							data.currently_online
								? "bg-green-500"
								: "bg-stone-400 dark:bg-stone-500",
						)}
					/>
					<span className="text-xs font-medium">
						{data.currently_online ? t("online") : t("offline")}
					</span>
				</div>
				<div className="flex rounded-full bg-stone-100 p-[3px] dark:bg-stone-800">
					{DAY_OPTIONS.map((option) => (
						<button
							key={option}
							type="button"
							onClick={() => setDays(option)}
							aria-pressed={days === option}
							className={cn(
								"cursor-pointer rounded-full px-2.5 py-1 text-xs font-semibold transition-colors",
								days === option
									? "bg-white text-black shadow-sm dark:bg-stone-700 dark:text-white"
									: "text-stone-500 hover:text-stone-900 dark:text-stone-400 dark:hover:text-stone-100",
							)}
						>
							{t(`serverOnlineHistory.days${option}`)}
						</button>
					))}
				</div>
			</div>

			<Card>
				<CardContent className="px-5 py-4">
					<div className="grid grid-cols-2 gap-x-4 gap-y-4 md:grid-cols-4">
						<div className="flex min-w-0 flex-col gap-1.5">
							<span className="text-muted-foreground text-xs">SLA</span>
							<span className="text-lg font-medium tracking-tight tabular-nums md:text-[22px]">
								{sla.toFixed(1)}%
							</span>
							<div className="h-1 w-20 overflow-hidden rounded-full bg-stone-100 dark:bg-stone-800">
								<div
									className="h-full rounded-full bg-green-500"
									style={{ width: `${sla}%` }}
								/>
							</div>
						</div>
						<div className="flex min-w-0 flex-col gap-1.5">
							<span className="text-muted-foreground text-xs">
								{t("serverOnlineHistory.totalOnline")}
							</span>
							<span className="text-lg font-medium tracking-tight tabular-nums md:text-[22px]">
								{formatDuration(data.total_online_ms)}
							</span>
							<span className="text-muted-foreground text-[11px] tabular-nums">
								{formatUtc(data.window_start_ms)} –{" "}
								{formatUtc(data.window_end_ms)}
							</span>
						</div>
						<div className="flex min-w-0 flex-col gap-1.5">
							<span className="text-muted-foreground text-xs">
								{t("serverOnlineHistory.totalOffline")}
							</span>
							<span className="text-lg font-medium tracking-tight tabular-nums md:text-[22px]">
								{formatDuration(offlineSeconds)}
							</span>
							<span className="text-muted-foreground text-[11px] tabular-nums">
								{data.timezone} · {formatDuration(windowMs)}
							</span>
						</div>
						<div className="flex min-w-0 flex-col gap-1.5">
							<span className="text-muted-foreground text-xs">
								{t("serverOnlineHistory.periods")}
							</span>
							<span className="text-lg font-medium tracking-tight tabular-nums md:text-[22px]">
								{data.periods.length}
							</span>
							<span className="text-muted-foreground text-[11px]">
								{t("serverOnlineHistory.dailyOnline")}
							</span>
						</div>
					</div>
				</CardContent>
			</Card>

			<Card>
				<CardContent className="px-4 py-3 sm:px-5">
					<div className="flex flex-wrap items-center justify-between gap-2">
						<p className="text-base font-medium">
							{t("serverOnlineHistory.dailyOnline")}
						</p>
						<span className="text-muted-foreground text-[11px] tabular-nums">
							0:00 – 24:00 UTC
						</span>
					</div>
					{dailyRows.length === 0 ? (
						<p className="text-muted-foreground py-8 text-center text-sm">
							{t("serverOnlineHistory.noData")}
						</p>
					) : (
						<div className="mt-3 grid grid-cols-1 gap-2 md:grid-cols-2">
							{dailyRows.map((day) => {
								const dayMs = 86_400_000;
								const percent = Math.min(
									100,
									Math.max(0, (day.online_ms / dayMs) * 100),
								);
								return (
									<div
										key={day.day}
										className="flex min-w-0 flex-col gap-2.5 rounded-lg bg-muted/40 px-2.5 py-2 dark:bg-muted/20"
									>
										<div className="flex items-baseline justify-between gap-2 text-xs">
											<span className="text-foreground tabular-nums">
												{day.day}
											</span>
											<span className="text-muted-foreground tabular-nums">
												{formatDuration(day.online_ms)}
											</span>
										</div>
										<div className="relative h-2 overflow-hidden rounded-full bg-stone-200/70 dark:bg-stone-700">
											<div
												className="h-full rounded-full bg-green-500/90"
												style={{ width: `${percent}%` }}
											/>
										</div>
									</div>
								);
							})}
						</div>
					)}
				</CardContent>
			</Card>

			<Card>
				<CardContent className="px-4 py-3 sm:px-5">
					<p className="text-base font-medium">
						{t("serverOnlineHistory.periods")}
					</p>
					{data.periods.length === 0 ? (
						<p className="text-muted-foreground py-6 text-center text-sm">
							{t("serverOnlineHistory.noData")}
						</p>
					) : (
						<div className="mt-3 flex flex-wrap gap-1.5">
							{data.periods.map((period, index) => (
								<span
									key={`${period.start_ms}-${index}`}
									className={cn(
										"inline-flex max-w-full items-center gap-1.5 rounded-[6px] px-2 py-1.5 text-xs tabular-nums",
										period.ongoing
											? "bg-green-50 text-green-700 dark:bg-green-500/10 dark:text-green-400"
											: "bg-stone-100 text-stone-600 dark:bg-stone-800 dark:text-stone-300",
									)}
								>
									{period.ongoing && (
										<span className="size-1.5 shrink-0 rounded-full bg-current" />
									)}
									{formatUtc(period.start_ms)} →{" "}
									{period.ongoing
										? t("serverOnlineHistory.ongoing")
										: formatUtc(period.end_ms)}
									<span className="text-muted-foreground">
										{formatDuration(period.end_ms - period.start_ms)}
									</span>
								</span>
							))}
						</div>
					)}
				</CardContent>
			</Card>

			<Card>
				<CardContent className="px-4 py-3 sm:px-5">
					<p className="text-base font-medium">
						{t("serverOnlineHistory.offlinePeriods")}
					</p>
					{offlinePeriods.length === 0 ? (
						<p className="text-muted-foreground py-6 text-center text-sm">
							{t("serverOnlineHistory.noData")}
						</p>
					) : (
						<div className="mt-3 flex flex-wrap gap-1.5">
							{offlinePeriods.map((period, index) => (
								<span
									key={`${period.start_ms}-${index}`}
									className="inline-flex max-w-full items-center gap-1.5 rounded-[6px] bg-stone-100 px-2 py-1.5 text-xs text-stone-600 tabular-nums dark:bg-stone-800 dark:text-stone-300"
								>
									{formatUtc(period.start_ms)} → {formatUtc(period.end_ms)}
									<span className="text-muted-foreground">
										{formatDuration(period.end_ms - period.start_ms)}
									</span>
								</span>
							))}
						</div>
					)}
					<p className="text-muted-foreground mt-3 text-[11px] tabular-nums">
						{formatUtc(data.window_start_ms)} – {formatUtc(data.window_end_ms)}{" "}
						UTC
					</p>
				</CardContent>
			</Card>
		</div>
	);
}
