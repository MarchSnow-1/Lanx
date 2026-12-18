// Lanx 详情页流量面板，展示七天或三十天完整日期轴与收发流量
//
// Lanx detail traffic panel showing complete seven or thirty day axes with received and sent traffic

import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Bar, BarChart, CartesianGrid, XAxis, YAxis } from "recharts";
import { Card, CardContent } from "@/components/ui/card";
import {
	type ChartConfig,
	ChartContainer,
	ChartTooltip,
	ChartTooltipContent,
} from "@/components/ui/chart";
import { Skeleton } from "@/components/ui/skeleton";
import { useAgentTraffic } from "@/hooks/use-agent-traffic";
import {
	DEFAULT_TRAFFIC_DAY_COUNT,
	TRAFFIC_DAY_OPTIONS,
	type TrafficDays,
	trafficDateRange,
} from "@/lib/traffic";
import { cn, formatBytes } from "@/lib/utils";

// 把 UTC 日期区间展开为逐日坐标；接口缺失的日期补 0，保证 7/30 天每天都有柱子或零值
// Expand a UTC date range into daily slots and fill missing days with zero so every one of the 7/30 days appears
export function buildFullDayAxis(from: string, to: string): string[] {
	const days: string[] = [];
	const start = Date.parse(`${from}T00:00:00Z`);
	const end = Date.parse(`${to}T00:00:00Z`);
	if (!Number.isFinite(start) || !Number.isFinite(end) || end < start)
		return days;
	const count = Math.round((end - start) / 86_400_000) + 1;
	for (let index = 0; index < count; index += 1) {
		days.push(new Date(start + index * 86_400_000).toISOString().slice(0, 10));
	}
	return days;
}

export interface TrafficChartPoint {
	day: string;
	rx: number;
	tx: number;
}

export function buildTrafficChartData(
	from: string,
	to: string,
	days: Array<{ day: string; rx_bytes: number; tx_bytes: number }>,
): TrafficChartPoint[] {
	const byDay = new Map(days.map((day) => [day.day, day]));
	return buildFullDayAxis(from, to).map((day) => ({
		day,
		rx: byDay.get(day)?.rx_bytes ?? 0,
		tx: byDay.get(day)?.tx_bytes ?? 0,
	}));
}

export function TrafficPanel({ agentId }: { agentId: string }) {
	const { t } = useTranslation();
	const [days, setDays] = useState<TrafficDays>(DEFAULT_TRAFFIC_DAY_COUNT);
	const range = useMemo(() => trafficDateRange(days), [days]);
	const traffic = useAgentTraffic(agentId, days);
	const data = traffic.data;

	const chartData = useMemo(() => {
		return buildTrafficChartData(range.from, range.to, data?.days ?? []);
	}, [data?.days, range.from, range.to]);

	const chartConfig = {
		rx: { label: t("lanx.trafficRx") },
		tx: { label: t("lanx.trafficTx") },
	} satisfies ChartConfig;

	const rxTotal = data?.totals.rx_bytes ?? 0;
	const txTotal = data?.totals.tx_bytes ?? 0;

	return (
		<Card>
			<CardContent className="px-6 py-3">
				<section className="flex flex-col gap-1">
					<div className="flex flex-wrap items-start justify-between gap-2">
						<div className="min-w-0">
							<p className="font-medium text-md">{t("lanx.trafficTitle")}</p>
							<p className="text-muted-foreground text-xs">
								{t("lanx.trafficRange", {
									from: range.from,
									to: range.to,
								})}
							</p>
						</div>
						<div className="flex rounded-full bg-stone-100 p-[3px] dark:bg-stone-800">
							{TRAFFIC_DAY_OPTIONS.map((option) => (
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
									{option === 7
										? t("lanx.trafficDays7")
										: t("lanx.trafficDays30")}
								</button>
							))}
						</div>
					</div>

					<div className="mt-2 flex flex-wrap items-center gap-4 text-xs">
						<span className="flex items-center gap-1">
							<span className="inline-flex size-1.5 rounded-full bg-[hsl(var(--chart-4))]" />
							<span className="text-muted-foreground">
								{t("lanx.trafficRx")}
							</span>
							<span className="font-medium tabular-nums">
								{formatBytes(rxTotal)}
							</span>
						</span>
						<span className="flex items-center gap-1">
							<span className="inline-flex size-1.5 rounded-full bg-[hsl(var(--chart-1))]" />
							<span className="text-muted-foreground">
								{t("lanx.trafficTx")}
							</span>
							<span className="font-medium tabular-nums">
								{formatBytes(txTotal)}
							</span>
						</span>
					</div>

					{traffic.isPending ? (
						<Skeleton className="mt-2 h-[200px] w-full rounded-[5px]" />
					) : traffic.isError ? (
						<p className="text-muted-foreground flex min-h-[130px] items-center justify-center rounded-md border border-dashed px-3 text-center text-xs">
							{t("lanx.trafficError")}
						</p>
					) : (
						<ChartContainer
							config={chartConfig}
							className="aspect-auto h-[200px] w-full"
						>
							<BarChart
								accessibilityLayer
								data={chartData}
								margin={{ top: 12, left: 12, right: 12 }}
							>
								<CartesianGrid vertical={false} />
								<XAxis
									dataKey="day"
									tickLine={false}
									axisLine={false}
									tickMargin={8}
									interval={days === 7 ? 0 : "preserveStartEnd"}
									tickFormatter={(value) => String(value).slice(5)}
								/>
								<YAxis
									tickLine={false}
									axisLine={false}
									mirror={true}
									tickMargin={-10}
									width={70}
									tickFormatter={(value) => formatBytes(Number(value))}
								/>
								<ChartTooltip
									isAnimationActive={false}
									content={
										<ChartTooltipContent
											indicator="dot"
											labelFormatter={(_, payload) =>
												String(payload[0]?.payload?.day ?? "")
											}
											formatter={(value, name) => {
												const label =
													name === "rx"
														? t("lanx.trafficRx")
														: t("lanx.trafficTx");
												return (
													<div className="flex flex-1 items-center justify-between leading-none">
														<span className="text-muted-foreground">
															{label}
														</span>
														<span className="text-foreground ml-2 font-medium tabular-nums">
															{formatBytes(Number(value))}
														</span>
													</div>
												);
											}}
										/>
									}
								/>
								<Bar
									isAnimationActive={false}
									dataKey="rx"
									fill="hsl(var(--chart-4))"
									radius={[2, 2, 0, 0]}
									minPointSize={2}
								/>
								<Bar
									isAnimationActive={false}
									dataKey="tx"
									fill="hsl(var(--chart-1))"
									radius={[2, 2, 0, 0]}
									minPointSize={2}
								/>
							</BarChart>
						</ChartContainer>
					)}
				</section>
			</CardContent>
		</Card>
	);
}

export default TrafficPanel;
