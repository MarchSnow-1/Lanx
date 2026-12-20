// 主机详情信息组件，展示系统、CPU、负载、网络与运行时间
//
// Host detail info component showing system, CPU, load, network and uptime

import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router-dom";
import { useServerData } from "@/app/context/server-data-context";
import { BackIcon } from "@/components/Icon";
import { ServerDetailLoading } from "@/components/loading/ServerDetailLoading";
import ServerFlag from "@/components/ServerFlag";
import { Badge } from "@/components/ui/badge";
import { Card, CardContent } from "@/components/ui/card";
import { useAuthStatus } from "@/lib/auth";
import { describeFrontendError } from "@/lib/errors";
import { formatRegionName } from "@/lib/region-display";
import { useTranslations } from "@/lib/use-translations";
import { cn, formatBytes, formatNezhaInfo } from "@/lib/utils";

export default function ServerDetailClient({
	server_id,
}: {
	server_id: string;
}) {
	const t = useTranslations("ServerDetailClient");
	const tError = useTranslations("errors");
	const { i18n } = useTranslation();
	const navigate = useNavigate();
	const authenticated = useAuthStatus() === "authenticated";

	const [hasHistory, setHasHistory] = useState(false);

	useEffect(() => {
		window.scrollTo({ top: 0, left: 0, behavior: "instant" });
	}, []);

	useEffect(() => {
		const previousPath = sessionStorage.getItem("fromMainPage");
		if (previousPath) {
			setHasHistory(true);
		}
	}, []);

	const linkClick = () => {
		if (hasHistory) {
			navigate(-1);
		} else {
			navigate("/");
		}
	};

	const { data: serverList, error, isLoading } = useServerData();
	const serverData = serverList?.result?.find((item) => item.id === server_id);

	if (error) {
		return (
			<div className="flex flex-col items-center justify-center">
				<p className="font-medium text-sm opacity-40">
					{describeFrontendError(error, tError)}
				</p>
				<p className="font-medium text-sm opacity-40">
					{t("detail_fetch_error_message")}
				</p>
			</div>
		);
	}

	if (!serverData && !isLoading) return null;

	if (!serverData) return <ServerDetailLoading />;

	const {
		name,
		online,
		uptime,
		version,
		arch,
		mem_total,
		disk_total,
		country_code,
		platform,
		platform_version,
		cpu_info,
		load_1,
		load_5,
		load_15,
		net_out_transfer,
		net_in_transfer,
		last_active_time_string,
		boot_time_string,
		note,
		public_note,
	} = formatNezhaInfo(serverData);
	const regionName = country_code
		? formatRegionName(country_code, {
				locale: i18n.resolvedLanguage ?? i18n.language,
			})
		: "";

	return (
		<div>
			<div
				onClick={linkClick}
				className="flex flex-none cursor-pointer items-center gap-0.5 break-all font-semibold text-xl leading-none tracking-tight transition-opacity duration-300 hover:opacity-50"
			>
				<BackIcon />
				{name}
			</div>
			<section className="mt-3 flex flex-wrap gap-2">
				<Card className="border-none bg-transparent shadow-none ring-0">
					<CardContent className="px-1.5 py-1">
						<section className="flex flex-col items-start gap-0.5">
							<p className="text-muted-foreground text-xs">{t("status")}</p>
							<Badge
								className={cn(
									"-mt-[0.3px] w-fit rounded-[6px] px-1 py-0 text-[9px] dark:text-white",
									{
										"bg-green-800": online,
										"bg-red-600": !online,
									},
								)}
							>
								{online ? t("Online") : t("Offline")}
							</Badge>
						</section>
					</CardContent>
				</Card>
				<Card className="border-none bg-transparent shadow-none ring-0">
					<CardContent className="px-1.5 py-1">
						<section className="flex flex-col items-start gap-0.5">
							<p className="text-muted-foreground text-xs">{t("Uptime")}</p>
							<div className="text-xs">
								{" "}
								{uptime / 86400 >= 1
									? `${Math.floor(uptime / 86400)} ${t("Days")} ${Math.floor((uptime % 86400) / 3600)} ${t("Hours")}`
									: `${Math.floor(uptime / 3600)} ${t("Hours")}`}
							</div>
						</section>
					</CardContent>
				</Card>
				{version && (
					<Card className="border-none bg-transparent shadow-none ring-0">
						<CardContent className="px-1.5 py-1">
							<section className="flex flex-col items-start gap-0.5">
								<p className="text-muted-foreground text-xs">{t("Version")}</p>
								<div className="text-xs">{version} </div>
							</section>
						</CardContent>
					</Card>
				)}
				{arch && (
					<Card className="border-none bg-transparent shadow-none ring-0">
						<CardContent className="px-1.5 py-1">
							<section className="flex flex-col items-start gap-0.5">
								<p className="text-muted-foreground text-xs">{t("Arch")}</p>
								<div className="text-xs">{arch} </div>
							</section>
						</CardContent>
					</Card>
				)}

				<Card className="border-none bg-transparent shadow-none ring-0">
					<CardContent className="px-1.5 py-1">
						<section className="flex flex-col items-start gap-0.5">
							<p className="text-muted-foreground text-xs">{t("Mem")}</p>
							<div className="text-xs">{formatBytes(mem_total)}</div>
						</section>
					</CardContent>
				</Card>
				<Card className="border-none bg-transparent shadow-none ring-0">
					<CardContent className="px-1.5 py-1">
						<section className="flex flex-col items-start gap-0.5">
							<p className="text-muted-foreground text-xs">{t("Disk")}</p>
							<div className="text-xs">{formatBytes(disk_total)}</div>
						</section>
					</CardContent>
				</Card>
				{country_code && (
					<Card className="border-none bg-transparent shadow-none ring-0">
						<CardContent className="px-1.5 py-1">
							<section className="flex flex-col items-start gap-0.5">
								<p className="text-muted-foreground text-xs">{t("Region")}</p>
								<section className="flex items-start gap-1">
									{regionName && (
										<div className="text-start text-xs">{regionName}</div>
									)}
									<ServerFlag
										className="-mt-px text-[11px]"
										country_code={country_code}
									/>
								</section>
							</section>
						</CardContent>
					</Card>
				)}
			</section>
			<section className="mt-1 flex flex-wrap gap-2">
				{platform && (
					<Card className="border-none bg-transparent shadow-none ring-0">
						<CardContent className="px-1.5 py-1">
							<section className="flex flex-col items-start gap-0.5">
								<p className="text-muted-foreground text-xs">{t("System")}</p>

								<div className="text-xs">
									{" "}
									{platform} - {platform_version}{" "}
								</div>
							</section>
						</CardContent>
					</Card>
				)}
				{cpu_info && cpu_info.length > 0 && (
					<Card className="border-none bg-transparent shadow-none ring-0">
						<CardContent className="px-1.5 py-1">
							<section className="flex flex-col items-start gap-0.5">
								<p className="text-muted-foreground text-xs">{t("CPU")}</p>

								<div className="text-xs"> {cpu_info.join(", ")}</div>
							</section>
						</CardContent>
					</Card>
				)}
			</section>
			<section className="mt-1 flex flex-wrap gap-2">
				<Card className="border-none bg-transparent shadow-none ring-0">
					<CardContent className="px-1.5 py-1">
						<section className="flex flex-col items-start gap-0.5">
							<p className="text-muted-foreground text-xs">{t("Load")}</p>
							<div className="text-xs">
								{load_1 ?? "0.00"} / {load_5 ?? "0.00"} / {load_15 ?? "0.00"}
							</div>
						</section>
					</CardContent>
				</Card>
				<Card className="border-none bg-transparent shadow-none ring-0">
					<CardContent className="px-1.5 py-1">
						<section className="flex flex-col items-start gap-0.5">
							<p className="text-muted-foreground text-xs">{t("Upload")}</p>
							{net_out_transfer ? (
								<div className="text-xs"> {formatBytes(net_out_transfer)} </div>
							) : (
								<div className="text-xs">{t("Unknown")}</div>
							)}
						</section>
					</CardContent>
				</Card>
				<Card className="border-none bg-transparent shadow-none ring-0">
					<CardContent className="px-1.5 py-1">
						<section className="flex flex-col items-start gap-0.5">
							<p className="text-muted-foreground text-xs">{t("Download")}</p>
							{net_in_transfer ? (
								<div className="text-xs"> {formatBytes(net_in_transfer)} </div>
							) : (
								<div className="text-xs">{t("Unknown")}</div>
							)}
						</section>
					</CardContent>
				</Card>
			</section>
			<section className="mt-1 flex flex-wrap gap-2">
				<Card className="border-none bg-transparent shadow-none ring-0">
					<CardContent className="px-1.5 py-1">
						<section className="flex flex-col items-start gap-0.5">
							<p className="text-muted-foreground text-xs">{t("BootTime")}</p>
							<div className="text-xs">
								{boot_time_string ? boot_time_string : "N/A"}
							</div>
						</section>
					</CardContent>
				</Card>
				<Card className="border-none bg-transparent shadow-none ring-0">
					<CardContent className="px-1.5 py-1">
						<section className="flex flex-col items-start gap-0.5">
							<p className="text-muted-foreground text-xs">{t("LastActive")}</p>
							<div className="text-xs">
								{last_active_time_string ? last_active_time_string : "N/A"}
							</div>
						</section>
					</CardContent>
				</Card>
			</section>
			<section className="mt-1 grid w-full gap-2 sm:grid-cols-2">
				{authenticated ? (
					<>
						<Card className="border-none bg-transparent shadow-none ring-0">
							<CardContent className="px-1.5 py-1">
								<section className="flex flex-col items-start gap-0.5">
									<p className="text-muted-foreground text-xs">
										{t("PrivateNote")}
									</p>
									<div className="whitespace-pre-wrap break-words text-xs">
										{note?.trim() ? note : "-"}
									</div>
								</section>
							</CardContent>
						</Card>
						<Card className="border-none bg-transparent shadow-none ring-0">
							<CardContent className="px-1.5 py-1">
								<section className="flex flex-col items-start gap-0.5">
									<p className="text-muted-foreground text-xs">
										{t("PublicNote")}
									</p>
									<div className="whitespace-pre-wrap break-words text-xs">
										{public_note?.trim() ? public_note : "-"}
									</div>
								</section>
							</CardContent>
						</Card>
					</>
				) : (
					<Card className="border-none bg-transparent shadow-none ring-0">
						<CardContent className="px-1.5 py-1">
							<section className="flex flex-col items-start gap-0.5">
								<p className="text-muted-foreground text-xs">{t("Note")}</p>
								<div className="whitespace-pre-wrap break-words text-xs">
									{public_note?.trim() ? public_note : "-"}
								</div>
							</section>
						</CardContent>
					</Card>
				)}
			</section>
		</div>
	);
}
