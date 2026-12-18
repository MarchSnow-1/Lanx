// Lanx 服务监控组件，展示公开服务状态、延迟与三十天可用率
//
// Lanx service monitoring component showing public service status, latency and thirty day uptime

import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import { Card, CardContent } from "@/components/ui/card";
import { Separator } from "@/components/ui/separator";
import { Skeleton } from "@/components/ui/skeleton";
import {
	Tooltip,
	TooltipContent,
	TooltipProvider,
	TooltipTrigger,
} from "@/components/ui/tooltip";
import { usePublicServices } from "@/hooks/use-public-services";
import { cn } from "@/lib/utils";
import type { PublicService } from "@/types/lanx-api";

// 服务监控使用卡片网格与 30 天格子布局，配合 Card、Tooltip 样式读取 /public/services 数据
// Service monitoring uses a card grid and 30-day cell layout with Card and Tooltip styling, reading /public/services data

const DAY_COUNT = 30;

function buildUtcDays(count: number): string[] {
	const now = new Date();
	const todayUtc = Date.UTC(
		now.getUTCFullYear(),
		now.getUTCMonth(),
		now.getUTCDate(),
	);
	const days: string[] = [];
	for (let index = count - 1; index >= 0; index -= 1) {
		days.push(
			new Date(todayUtc - index * 86_400_000).toISOString().slice(0, 10),
		);
	}
	return days;
}

function statusDotClass(uptime: number): string {
	if (uptime >= 99) return "bg-emerald-500";
	if (uptime >= 95) return "bg-amber-500";
	return "bg-rose-500";
}

function uptimeTextClass(uptime: number): string {
	if (uptime >= 99) return "text-emerald-500";
	if (uptime >= 95) return "text-amber-500";
	return "text-rose-500";
}

function latencyTextClass(delay: number): string {
	if (delay < 100) return "text-emerald-500";
	if (delay < 300) return "text-amber-500";
	return "text-rose-500";
}

function buildServiceDays(service: PublicService) {
	const byDay = new Map(service.daily.map((item) => [item.day, item]));
	return buildUtcDays(DAY_COUNT).map((day) => {
		const item = byDay.get(day);
		const total = (item?.up ?? 0) + (item?.down ?? 0);
		return {
			day,
			hasData: total > 0,
			completed: total > 0 && (item?.up ?? 0) >= (item?.down ?? 0),
			uptime: total > 0 ? ((item?.up ?? 0) / total) * 100 : null,
			delay: total > 0 ? (item?.avg_latency_ms ?? 0) : null,
		};
	});
}

function averageLatency(service: PublicService): number | null {
	const values = service.latest
		.map((item) => item.latency_ms)
		.filter((value): value is number => typeof value === "number");
	if (values.length > 0) {
		return values.reduce((sum, value) => sum + value, 0) / values.length;
	}
	const daily = service.daily
		.map((item) => item.avg_latency_ms)
		.filter((value): value is number => typeof value === "number");
	if (daily.length === 0) return null;
	return daily.reduce((sum, value) => sum + value, 0) / daily.length;
}

function ServiceCard({ service }: { service: PublicService }) {
	const { t } = useTranslation();
	const days = useMemo(() => buildServiceDays(service), [service]);
	const avgDelay = averageLatency(service);
	const uptime = Math.min(100, Math.max(0, service.uptime_percent_30d));
	const latestFailed = service.latest.some((item) => !item.ok);

	return (
		<Card className="w-full">
			<CardContent className="space-y-3 px-4 py-4">
				<div className="flex items-center justify-between gap-2">
					<div className="flex min-w-0 items-center gap-2">
						<div
							className={cn(
								"size-2.5 shrink-0 rounded-full transition-colors",
								latestFailed ? "bg-rose-500" : statusDotClass(uptime),
							)}
						/>
						<span className="truncate text-sm font-medium">{service.name}</span>
					</div>
					<div className="flex shrink-0 items-center gap-3">
						{avgDelay !== null && (
							<span
								className={cn(
									"text-sm font-medium tabular-nums transition-colors",
									latencyTextClass(avgDelay),
								)}
							>
								{avgDelay.toFixed(0)}ms
							</span>
						)}
						<Separator className="h-4" orientation="vertical" />
						<span
							className={cn(
								"text-sm font-medium tabular-nums transition-colors",
								uptimeTextClass(uptime),
							)}
						>
							{uptime.toFixed(1)}% {t("serviceTracker.uptime")}
						</span>
					</div>
				</div>

				<TooltipProvider delayDuration={50}>
					<div className="flex gap-[3px] rounded-lg p-1">
						{days.map((day) => (
							<Tooltip key={day.day}>
								<TooltipTrigger asChild>
									<div
										className={cn(
											"relative h-7 flex-1 cursor-help rounded-[8px] transition-all duration-200",
											"before:absolute before:inset-0 before:rounded-[4px] before:bg-white/10 before:opacity-0 before:transition-opacity hover:before:opacity-100",
											!day.hasData && "bg-stone-200/60 dark:bg-stone-800/80",
											day.hasData &&
												day.completed &&
												"bg-linear-to-b from-green-500/90 to-green-600",
											day.hasData &&
												!day.completed &&
												"bg-linear-to-b from-red-500/80 to-red-600/90",
										)}
									/>
								</TooltipTrigger>
								<TooltipContent className="overflow-hidden rounded-[10px] p-0">
									<div className="bg-popover px-3 py-2">
										<p className="mb-2 text-sm font-medium">{day.day}</p>
										<div className="space-y-1.5">
											<div className="flex items-center justify-between gap-3">
												<span className="text-muted-foreground text-xs">
													{t("serviceTracker.uptime")}:
												</span>
												<span
													className={cn(
														"text-xs font-medium",
														day.uptime === null
															? "text-muted-foreground"
															: day.uptime > 95
																? "text-green-500"
																: "text-red-500",
													)}
												>
													{day.uptime === null
														? "N/A"
														: `${day.uptime.toFixed(1)}%`}
												</span>
											</div>
											<div className="flex items-center justify-between gap-3">
												<span className="text-muted-foreground text-xs">
													{t("serviceTracker.delay")}:
												</span>
												<span
													className={cn(
														"text-xs font-medium",
														day.delay === null
															? "text-muted-foreground"
															: day.delay < 100
																? "text-green-500"
																: day.delay < 300
																	? "text-yellow-500"
																	: "text-red-500",
													)}
												>
													{day.delay === null
														? "N/A"
														: `${day.delay.toFixed(0)}ms`}
												</span>
											</div>
										</div>
									</div>
								</TooltipContent>
							</Tooltip>
						))}
					</div>
				</TooltipProvider>

				<div className="text-muted-foreground flex justify-between text-xs">
					<span>30 {t("serviceTracker.daysAgo")}</span>
					<span>{t("serviceTracker.today")}</span>
				</div>
			</CardContent>
		</Card>
	);
}

export function ServiceMonitoring() {
	const { t } = useTranslation();
	const services = usePublicServices();

	if (services.isPending) {
		return (
			<section className="grid grid-cols-1 gap-2 md:gap-4">
				<Skeleton className="h-[170px] w-full rounded-[5px]" />
				<Skeleton className="h-[170px] w-full rounded-[5px]" />
			</section>
		);
	}

	if (services.isError) {
		return (
			<Card>
				<CardContent className="px-6 py-8 text-center">
					<p className="text-muted-foreground text-sm">
						{t("serviceTracker.noService")}
					</p>
				</CardContent>
			</Card>
		);
	}

	const list = services.data?.services ?? [];
	if (list.length === 0) {
		return (
			<Card>
				<CardContent className="px-6 py-8 text-center">
					<p className="text-muted-foreground text-sm">
						{t("serviceTracker.noService")}
					</p>
				</CardContent>
			</Card>
		);
	}

	return (
		<section className="grid grid-cols-1 gap-2 md:gap-4">
			{list.map((service) => (
				<ServiceCard key={service.id} service={service} />
			))}
		</section>
	);
}

export default ServiceMonitoring;
