// 服务延迟图表组件，复用 NezhaDash 网络延迟卡片的头部统计与折线区域图
//
// Service latency chart component reusing the NezhaDash network latency card header statistics and line/area graph

import { useId, useMemo, useState } from "react";
import {
	Area,
	CartesianGrid,
	ComposedChart,
	Line,
	XAxis,
	YAxis,
} from "recharts";
import {
	Card,
	CardContent,
	CardDescription,
	CardHeader,
	CardTitle,
} from "@/components/ui/card";
import {
	type ChartConfig,
	ChartContainer,
	ChartLegend,
	ChartLegendContent,
	ChartTooltip,
	ChartTooltipContent,
} from "@/components/ui/chart";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { useTranslations } from "@/lib/use-translations";
import { formatTime } from "@/lib/utils";

// 单个服务在所选服务器上的分钟级延迟与失败率序列
// Per-service per-minute latency and failure-rate series for the selected server
export interface NetworkLatencyPoint {
	created_at: number;
	avg_delay: number | null;
	failure_rate: number | null;
}

export interface NetworkLatencySeries {
	name: string;
	points: NetworkLatencyPoint[];
	currentDelay: number | null;
}

interface ResultItem {
	created_at: number;
	[key: string]: number | null;
}

const DEFAULT_CHART = "All";
const PEAK_WINDOW_SIZE = 11;
const PEAK_ALPHA = 0.3;

function getColorByIndex(index: number): string {
	return `hsl(var(--chart-${(index % 10) + 1}))`;
}

function getMedian(values: number[]): number {
	const sorted = [...values].sort((a, b) => a - b);
	const middle = Math.floor(sorted.length / 2);
	return sorted.length % 2
		? sorted[middle]
		: (sorted[middle - 1] + sorted[middle]) / 2;
}

function smoothValues(values: number[]): number | null {
	if (values.length === 0) return null;
	const median = getMedian(values);
	const deviations = values.map((value) => Math.abs(value - median));
	const medianDeviation = getMedian(deviations) * 1.4826;
	const validValues = values.filter(
		(value) =>
			Math.abs(value - median) <= 3 * medianDeviation && value <= median * 3,
	);
	if (validValues.length === 0) return median;
	let ewma = validValues[0];
	for (let index = 1; index < validValues.length; index += 1) {
		ewma = PEAK_ALPHA * validValues[index] + (1 - PEAK_ALPHA) * ewma;
	}
	return ewma;
}

function formatTimeTick(value: number): string {
	const date = new Date(value);
	const hours = String(date.getHours()).padStart(2, "0");
	const minutes = String(date.getMinutes()).padStart(2, "0");
	return `${hours}:${minutes}`;
}

export function NetworkLatencyChart({
	serverName,
	series,
}: {
	serverName: string;
	series: NetworkLatencySeries[];
}) {
	const t = useTranslations("NetworkChart");
	const peakId = useId();
	const [activeChart, setActiveChart] = useState(DEFAULT_CHART);
	const [isPeakEnabled, setIsPeakEnabled] = useState(false);

	const chartDataKey = useMemo(() => series.map((item) => item.name), [series]);
	const chartData = useMemo(
		() =>
			Object.fromEntries(
				series.map((item) => [item.name, item.points]),
			) as Record<string, NetworkLatencyPoint[]>,
		[series],
	);
	const formattedData = useMemo(() => {
		const merged = new Map<number, ResultItem>();
		for (const item of series) {
			for (const point of item.points) {
				const row = merged.get(point.created_at) ?? {
					created_at: point.created_at,
				};
				row[item.name] = point.avg_delay;
				merged.set(point.created_at, row);
			}
		}
		return [...merged.values()].sort((a, b) => a.created_at - b.created_at);
	}, [series]);
	const chartConfig = useMemo(() => {
		const config: ChartConfig = {
			avg_delay: { label: t("avg_delay"), color: "hsl(var(--chart-1))" },
			failure_rate: {
				label: t("failure_rate"),
				color: "hsl(45, 100%, 60%)",
			},
		};
		series.forEach((item, index) => {
			config[item.name] = {
				label: item.name,
				color: getColorByIndex(index),
			};
		});
		return config;
	}, [series, t]);

	const chartStats = useMemo(() => {
		const stats: Record<string, { minDelay: number; maxDelay: number }> = {};
		for (const item of series) {
			const delays = item.points
				.map((point) => point.avg_delay)
				.filter((value): value is number => value !== null);
			stats[item.name] =
				delays.length > 0
					? { minDelay: Math.min(...delays), maxDelay: Math.max(...delays) }
					: { minDelay: 0, maxDelay: 0 };
		}
		return stats;
	}, [series]);

	const processedData = useMemo(() => {
		const base: ResultItem[] =
			activeChart === DEFAULT_CHART
				? formattedData
				: (chartData[activeChart] ?? []).map((point) => ({
						created_at: point.created_at,
						avg_delay: point.avg_delay,
						failure_rate: point.failure_rate,
					}));
		if (!isPeakEnabled) return base;

		const ewmaHistory: Record<string, number> = {};
		return base.map((point, index) => {
			if (index < PEAK_WINDOW_SIZE - 1) return point;
			const window = base.slice(index - PEAK_WINDOW_SIZE + 1, index + 1);
			const smoothed: ResultItem = { ...point };
			if (activeChart === DEFAULT_CHART) {
				for (const key of chartDataKey) {
					const values = window
						.map((entry) => entry[key])
						.filter((value): value is number => typeof value === "number");
					const processed = smoothValues(values);
					if (processed === null) continue;
					ewmaHistory[key] =
						(ewmaHistory[key] ?? processed) * (1 - PEAK_ALPHA) +
						PEAK_ALPHA * processed;
					smoothed[key] = ewmaHistory[key];
				}
			} else {
				const values = window
					.map((entry) => entry.avg_delay)
					.filter((value): value is number => typeof value === "number");
				const processed = smoothValues(values);
				if (processed !== null) {
					ewmaHistory.avg_delay =
						(ewmaHistory.avg_delay ?? processed) * (1 - PEAK_ALPHA) +
						PEAK_ALPHA * processed;
					smoothed.avg_delay = ewmaHistory.avg_delay;
				}
			}
			return smoothed;
		});
	}, [activeChart, chartData, chartDataKey, formattedData, isPeakEnabled]);

	const ticks = useMemo(() => {
		if (processedData.length < 2) {
			return processedData.map((item) => item.created_at);
		}
		const first = processedData[0].created_at;
		const last = processedData[processedData.length - 1].created_at;
		const stepHours = last - first > 12 * 60 * 60 * 1000 ? 4 : 1;
		const minuteOffset = new Date(first).getMinutes();
		return processedData
			.filter((item, index, array) => {
				if (index === 0 || index === array.length - 1) return true;
				const date = new Date(item.created_at);
				return (
					date.getMinutes() === minuteOffset &&
					date.getHours() % stepHours === 0
				);
			})
			.map((item) => item.created_at);
	}, [processedData]);

	const chartButtons = series.map((item) => {
		const stats = chartStats[item.name] ?? { minDelay: 0, maxDelay: 0 };
		const losses = item.points
			.map((point) => point.failure_rate)
			.filter((value): value is number => value !== null);
		const avgLoss =
			losses.length > 0
				? losses.reduce((sum, value) => sum + value, 0) / losses.length
				: 0;
		return (
			<button
				type="button"
				key={item.name}
				data-active={activeChart === item.name}
				className="relative z-30 flex grow basis-0 cursor-pointer flex-col justify-center gap-1 border-neutral-200 border-b px-6 py-4 text-left data-[active=true]:bg-muted/50 sm:border-t-0 sm:border-l dark:border-neutral-800"
				onClick={() =>
					setActiveChart((previous) =>
						previous === item.name ? DEFAULT_CHART : item.name,
					)
				}
			>
				<span className="whitespace-nowrap text-muted-foreground text-xs">
					{item.name}
				</span>
				<div className="flex flex-col gap-0.5">
					<span className="font-bold text-md leading-none sm:text-lg">
						{(item.currentDelay ?? 0).toFixed(2)}ms
					</span>
					<div className="flex items-center gap-2 text-[10px]">
						<span className="text-green-500">↓{stats.minDelay.toFixed(0)}</span>
						<span className="text-red-500">↑{stats.maxDelay.toFixed(0)}</span>
						<span className="text-muted-foreground">{avgLoss.toFixed(2)}%</span>
					</div>
				</div>
			</button>
		);
	});

	return (
		<Card>
			<CardHeader className="flex flex-col items-stretch space-y-0 overflow-hidden rounded-t-lg p-0 sm:flex-row">
				<div className="flex flex-none flex-col justify-center gap-1 border-b px-6 py-4">
					<CardTitle className="flex flex-none items-center gap-0.5 text-md">
						{serverName}
					</CardTitle>
					<div className="flex items-center justify-between">
						<CardDescription className="mr-2 text-xs">
							{chartDataKey.length} {t("ServerMonitorCount")}
						</CardDescription>
						<div className="flex items-center space-x-2">
							<Switch
								id={peakId}
								checked={isPeakEnabled}
								onCheckedChange={setIsPeakEnabled}
							/>
							<Label className="text-xs" htmlFor={peakId}>
								{t("peak_cut")}
							</Label>
						</div>
					</div>
				</div>
				<div className="flex w-full flex-wrap">{chartButtons}</div>
			</CardHeader>
			<CardContent className="py-4 pr-2 pl-0 sm:pt-6 sm:pr-6 sm:pb-6 sm:pl-2">
				<ChartContainer
					config={chartConfig}
					className="aspect-auto h-[250px] w-full"
				>
					<ComposedChart
						accessibilityLayer
						data={processedData}
						margin={{ left: 12, right: 12 }}
					>
						<CartesianGrid vertical={false} />
						<XAxis
							dataKey="created_at"
							tickLine={true}
							tickSize={3}
							axisLine={false}
							tickMargin={8}
							minTickGap={80}
							ticks={ticks}
							tickFormatter={formatTimeTick}
						/>
						<YAxis
							yAxisId="delay"
							tickLine={false}
							axisLine={false}
							tickMargin={15}
							minTickGap={20}
							tickFormatter={(value) => `${value}ms`}
						/>
						{activeChart !== DEFAULT_CHART && (
							<YAxis
								yAxisId="failure-rate"
								orientation="right"
								tickLine={false}
								axisLine={false}
								tickMargin={15}
								minTickGap={20}
								tickFormatter={(value) => `${value}%`}
							/>
						)}
						<ChartTooltip
							isAnimationActive={false}
							content={
								<ChartTooltipContent
									indicator="line"
									labelKey="created_at"
									labelFormatter={(_, payload) =>
										formatTime(payload[0].payload.created_at)
									}
									formatter={(value, name) => {
										let formattedValue: string;
										let label: string;
										if (name === "failure_rate") {
											formattedValue = `${Number(value).toFixed(2)}%`;
											label = t("failure_rate");
										} else if (name === "avg_delay") {
											formattedValue = `${Number(value).toFixed(2)}ms`;
											label = t("avg_delay");
										} else {
											formattedValue = `${Number(value).toFixed(2)}ms`;
											label = name;
										}
										return (
											<div className="flex flex-1 items-center justify-between leading-none">
												<span className="text-muted-foreground">{label}</span>
												<span className="ml-2 font-medium text-foreground tabular-nums">
													{formattedValue}
												</span>
											</div>
										);
									}}
								/>
							}
						/>
						{activeChart === DEFAULT_CHART && (
							<ChartLegend
								content={(props: any) => (
									<ChartLegendContent
										payload={props.payload}
										verticalAlign={props.verticalAlign}
									/>
								)}
							/>
						)}
						{activeChart === DEFAULT_CHART ? (
							chartDataKey.map((key, index) => (
								<Line
									key={key}
									isAnimationActive={false}
									strokeWidth={1}
									type="linear"
									dot={false}
									dataKey={key}
									stroke={getColorByIndex(index)}
									connectNulls={true}
									yAxisId="delay"
								/>
							))
						) : (
							<>
								<Area
									key="failure-rate-area"
									isAnimationActive={false}
									dataKey="failure_rate"
									stroke="none"
									fill="hsl(45, 100%, 60%)"
									fillOpacity={0.3}
									yAxisId="failure-rate"
								/>
								<Line
									key="delay-line"
									isAnimationActive={false}
									strokeWidth={1}
									type="linear"
									dot={false}
									dataKey="avg_delay"
									connectNulls={true}
									stroke={getColorByIndex(
										Math.max(0, chartDataKey.indexOf(activeChart)),
									)}
									yAxisId="delay"
								/>
							</>
						)}
					</ComposedChart>
				</ChartContainer>
			</CardContent>
		</Card>
	);
}

export default NetworkLatencyChart;
