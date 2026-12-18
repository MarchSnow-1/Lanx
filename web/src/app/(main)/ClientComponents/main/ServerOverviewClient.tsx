// 前台概览组件，展示服务器统计、概览插图与地图开关
//
// Dashboard overview component showing server statistics, illustration and map toggle

import {
	ArrowDownCircleIcon,
	ArrowUpCircleIcon,
} from "@heroicons/react/20/solid";
import { useFilter } from "@/app/context/network-filter-context";
import { useServerData } from "@/app/context/server-data-context";
import { useStatus } from "@/app/context/status-context";
import AnimateCountClient from "@/components/AnimatedCount";
import { Loader } from "@/components/loading/Loader";
import { Card, CardContent } from "@/components/ui/card";
import getEnv from "@/lib/env-entry";
import { describeFrontendError } from "@/lib/errors";
import { useTranslations } from "@/lib/use-translations";
import { cn, formatBytes, formatSpeed } from "@/lib/utils";

export default function ServerOverviewClient() {
	const { data, error, isLoading } = useServerData();
	const { status, setStatus } = useStatus();
	const { filter, setFilter } = useFilter();
	const t = useTranslations("ServerOverviewClient");
	const tCommon = useTranslations("Common");
	const tError = useTranslations("errors");
	const disableCartoon = getEnv("NEXT_PUBLIC_DisableCartoon") === "true";

	if (error) {
		return (
			<div className="flex flex-col items-center justify-center">
				<p className="font-medium text-sm opacity-40">
					{describeFrontendError(error, tError)}
				</p>
				<p className="font-medium text-sm opacity-40">{t("error_message")}</p>
			</div>
		);
	}

	return (
		<>
			<section className="grid grid-cols-2 gap-4 lg:grid-cols-4">
				<Card
					onClick={() => {
						setFilter(false);
						setStatus("all");
					}}
					className={cn(
						"group cursor-pointer transition-all hover:ring-blue-500 dark:hover:ring-blue-600",
					)}
				>
					<CardContent className="flex h-full items-center px-6 py-3">
						<section className="flex flex-col gap-1">
							<p className="font-medium text-sm md:text-base">
								{t("p_816-881_Totalservers")}
							</p>
							<div className="flex min-h-7 items-center gap-2">
								<span className="relative flex h-2 w-2">
									<span className="relative inline-flex h-2 w-2 rounded-full bg-blue-500" />
								</span>
								{data?.result ? (
									<div className="font-semibold text-lg">
										<AnimateCountClient count={data?.result.length} />
									</div>
								) : (
									<div className="flex h-7 items-center">
										<Loader visible={true} />
									</div>
								)}
							</div>
						</section>
					</CardContent>
				</Card>
				<Card
					onClick={() => {
						setFilter(false);
						setStatus("online");
					}}
					className={cn(
						"cursor-pointer ring-1 transition-all hover:ring-green-500 dark:hover:ring-green-600",
						{
							"border-transparent ring-2 ring-green-500 dark:ring-green-600":
								status === "online",
						},
					)}
				>
					<CardContent className="flex h-full items-center px-6 py-3">
						<section className="flex flex-col gap-1">
							<p className="font-medium text-sm md:text-base">
								{t("p_1610-1676_Onlineservers")}
							</p>
							<div className="flex min-h-7 items-center gap-2">
								<span className="relative flex h-2 w-2">
									<span className="absolute inline-flex h-full w-full animate-ping rounded-full bg-green-500 opacity-75" />
									<span className="relative inline-flex h-2 w-2 rounded-full bg-green-500" />
								</span>
								{data?.result ? (
									<div className="font-semibold text-lg">
										<AnimateCountClient count={data?.live_servers} />
									</div>
								) : (
									<div className="flex h-7 items-center">
										<Loader visible={true} />
									</div>
								)}
							</div>
						</section>
					</CardContent>
				</Card>
				<Card
					onClick={() => {
						setFilter(false);
						setStatus("offline");
					}}
					className={cn(
						"cursor-pointer ring-1 transition-all hover:ring-red-500 dark:hover:ring-red-600",
						{
							"border-transparent ring-2 ring-red-500 dark:ring-red-600":
								status === "offline",
						},
					)}
				>
					<CardContent className="flex h-full items-center px-6 py-3">
						<section className="flex flex-col gap-1">
							<p className="font-medium text-sm md:text-base">
								{t("p_2532-2599_Offlineservers")}
							</p>
							<div className="flex min-h-7 items-center gap-2">
								<span className="relative flex h-2 w-2">
									<span className="absolute inline-flex h-full w-full animate-ping rounded-full bg-red-500 opacity-75" />
									<span className="relative inline-flex h-2 w-2 rounded-full bg-red-500" />
								</span>
								{data?.result ? (
									<div className="font-semibold text-lg">
										<AnimateCountClient count={data?.offline_servers} />
									</div>
								) : (
									<div className="flex h-7 items-center">
										<Loader visible={true} />
									</div>
								)}
							</div>
						</section>
					</CardContent>
				</Card>
				<Card
					onClick={() => {
						setStatus("all");
						setFilter(true);
					}}
					className={cn(
						"group cursor-pointer ring-1 hover:ring-purple-500 dark:hover:ring-purple-600",
						{
							"border-transparent ring-2 ring-purple-500 dark:ring-purple-600":
								filter === true,
						},
					)}
				>
					<CardContent className="relative flex h-full items-center px-6 py-3">
						<section className="flex w-full flex-col gap-1">
							<div className="flex w-full items-center justify-between">
								<p className="font-medium text-sm md:text-base">
									{t("network")}
								</p>
							</div>
							{data?.result ? (
								<>
									<section className="flex flex-row flex-wrap items-start gap-1 pr-0">
										<p className="text-nowrap font-medium text-[12px] text-blue-800 dark:text-blue-400">
											↑{formatBytes(data?.total_out_bandwidth)}
										</p>
										<p className="text-nowrap font-medium text-[12px] text-purple-800 dark:text-purple-400">
											↓{formatBytes(data?.total_in_bandwidth)}
										</p>
									</section>
									<section className="-mr-1 flex flex-row flex-wrap items-start gap-1 sm:items-center">
										<p className="flex items-center text-nowrap font-semibold text-[11px]">
											<ArrowUpCircleIcon className="mr-0.5 size-3 sm:mb-px" />
											{formatSpeed(data?.total_out_speed ?? 0)}
										</p>
										<p className="flex items-center text-nowrap font-semibold text-[11px]">
											<ArrowDownCircleIcon className="mr-0.5 size-3" />
											{formatSpeed(data?.total_in_speed ?? 0)}
										</p>
									</section>
								</>
							) : (
								<div className="flex h-[38px] items-center">
									<Loader visible={true} />
								</div>
							)}
						</section>
						{!disableCartoon && (
							<img
								className="absolute top-[-85px] right-3 z-50 w-20 scale-90 transition-all group-hover:opacity-50 md:scale-100"
								alt={tCommon("overviewIllustrationAlt")}
								src="/blog-man.webp"
							/>
						)}
					</CardContent>
				</Card>
			</section>
			{data?.result === undefined && !isLoading && (
				<div className="flex flex-col items-center justify-center">
					<p className="font-medium text-sm opacity-40">{t("error_message")}</p>
				</div>
			)}
		</>
	);
}
