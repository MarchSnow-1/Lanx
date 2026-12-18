// 网络延迟图表聚合组件，复用 NezhaDash 服务器选择与逐服务器图表结构
//
// Aggregated network latency chart component reusing the NezhaDash server selector and per-server chart layout

import { useCallback, useEffect, useMemo, useState } from "react";
import { useServerData } from "@/app/context/server-data-context";
import { Loader } from "@/components/loading/Loader";
import { Button } from "@/components/ui/button";
import {
	Card,
	CardContent,
	CardDescription,
	CardHeader,
	CardTitle,
} from "@/components/ui/card";
import { Label } from "@/components/ui/label";
import { RadioGroup, RadioGroupItem } from "@/components/ui/radio-group";
import { Switch } from "@/components/ui/switch";
import { useAgentServiceSeries } from "@/hooks/use-agent-service-series";
import { useTranslations } from "@/lib/use-translations";
import { cn } from "@/lib/utils";
import type { AgentServiceSeriesItem } from "@/types/lanx-api";
import {
	NetworkLatencyChart,
	type NetworkLatencyPoint,
	type NetworkLatencySeries,
} from "./NetworkLatencyChart";

type SelectionMode = "multi" | "single";

function uniqueSeriesName(name: string, used: Set<string>): string {
	if (!used.has(name)) {
		used.add(name);
		return name;
	}
	let index = 2;
	let candidate = `${name} (${index})`;
	while (used.has(candidate)) {
		index += 1;
		candidate = `${name} (${index})`;
	}
	used.add(candidate);
	return candidate;
}

function buildServerSeries(
	services: AgentServiceSeriesItem[],
): NetworkLatencySeries[] {
	const usedNames = new Set<string>();
	return services.map((service) => {
		const points: NetworkLatencyPoint[] = service.points.map((point) => ({
			created_at: point.created_at,
			avg_delay: point.avg_delay,
			failure_rate: point.failure_rate,
		}));
		return {
			name: uniqueSeriesName(service.name, usedNames),
			points,
			currentDelay: points[points.length - 1]?.avg_delay ?? null,
		};
	});
}

function ServerNetworkChart({
	serverId,
	serverName,
}: {
	serverId: string;
	serverName: string;
}) {
	const t = useTranslations("AggregatedNetworkCharts");
	const services = useAgentServiceSeries(serverId);

	if (services.isPending) {
		return (
			<Card>
				<CardHeader>
					<CardTitle className="-mt-2 text-md">{serverName}</CardTitle>
				</CardHeader>
				<CardContent className="flex h-[333px] flex-col items-center justify-center p-8">
					<div className="flex items-center justify-center">
						<Loader visible />
						<p className="ml-2 font-medium text-xs opacity-40">
							{t("loading")}
						</p>
					</div>
				</CardContent>
			</Card>
		);
	}

	if (services.isError) {
		return (
			<Card>
				<CardHeader>
					<CardTitle className="text-md">{serverName}</CardTitle>
					<CardDescription className="text-destructive text-xs">
						{t("error")}
					</CardDescription>
				</CardHeader>
				<CardContent className="p-8">
					<div className="flex flex-col items-center justify-center">
						<p className="font-medium text-sm opacity-40">{t("error")}</p>
					</div>
				</CardContent>
			</Card>
		);
	}

	const series = buildServerSeries(services.data?.services ?? []);
	if (
		!series.some((item) =>
			item.points.some((point) => point.avg_delay !== null),
		)
	) {
		return (
			<Card>
				<CardHeader>
					<CardTitle className="text-md">{serverName}</CardTitle>
					<CardDescription className="text-xs">{t("no_data")}</CardDescription>
				</CardHeader>
				<CardContent className="p-8">
					<div className="flex flex-col items-center justify-center">
						<p className="font-medium text-sm opacity-40">{t("no_data")}</p>
					</div>
				</CardContent>
			</Card>
		);
	}

	return <NetworkLatencyChart serverName={serverName} series={series} />;
}

export function AggregatedNetworkCharts() {
	const t = useTranslations("AggregatedNetworkCharts");
	const { data: serverData } = useServerData();
	const [selectedServers, setSelectedServers] = useState<string[]>([]);
	const [selectionMode, setSelectionMode] = useState<SelectionMode>("single");

	const onlineServers = useMemo(() => {
		if (!serverData?.result) return [];
		return serverData.result
			.filter((server) => server.online_status)
			.sort((a, b) => {
				const indexDiff = (b.display_index || 0) - (a.display_index || 0);
				return indexDiff !== 0 ? indexDiff : a.id.localeCompare(b.id);
			});
	}, [serverData]);

	useEffect(() => {
		if (onlineServers.length > 0 && selectedServers.length === 0) {
			setSelectedServers([onlineServers[0].id]);
		}
	}, [onlineServers, selectedServers.length]);

	useEffect(() => {
		if (selectedServers.length === 0) return;
		const onlineIds = new Set(onlineServers.map((server) => server.id));
		const valid = selectedServers.filter((id) => onlineIds.has(id));
		if (valid.length !== selectedServers.length) {
			setSelectedServers(valid);
		}
	}, [onlineServers, selectedServers]);

	const handleModeChange = useCallback(
		(newMode: SelectionMode) => {
			setSelectionMode(newMode);
			if (newMode === "single" && selectedServers.length > 1) {
				setSelectedServers([selectedServers[0]]);
			} else if (
				newMode === "multi" &&
				selectedServers.length === 0 &&
				onlineServers.length > 0
			) {
				setSelectedServers([onlineServers[0].id]);
			}
		},
		[onlineServers, selectedServers],
	);

	const handleServerToggle = useCallback(
		(serverId: string, checked: boolean) => {
			setSelectedServers((previous) =>
				checked
					? previous.includes(serverId)
						? previous
						: [...previous, serverId]
					: previous.filter((id) => id !== serverId),
			);
		},
		[],
	);

	const handleSingleSelect = useCallback((serverId: string) => {
		setSelectedServers([serverId]);
	}, []);

	if (!serverData?.result) {
		return (
			<div className="flex flex-col items-center justify-center p-8">
				<p className="font-medium text-sm opacity-40">{t("loading")}</p>
			</div>
		);
	}

	if (onlineServers.length === 0) {
		return (
			<div className="flex flex-col items-center justify-center p-8">
				<p className="font-medium text-sm opacity-40">
					{t("no_online_servers")}
				</p>
			</div>
		);
	}

	return (
		<div className="space-y-6">
			<Card>
				<CardHeader>
					<div className="flex items-center justify-between">
						<div>
							<CardTitle className="text-lg">{t("server_selection")}</CardTitle>
							<CardDescription>
								{selectionMode === "multi"
									? t("select_servers_multi")
									: t("select_server_single")}
							</CardDescription>
						</div>
						<div className="flex rounded-full bg-muted p-1">
							<Button
								variant={selectionMode === "single" ? "default" : "ghost"}
								size="sm"
								onClick={() => handleModeChange("single")}
								className={cn(
									"h-8 rounded-full px-3 text-xs",
									selectionMode === "single" && "shadow-sm",
								)}
							>
								{t("single_select_mode")}
							</Button>
							<Button
								variant={selectionMode === "multi" ? "default" : "ghost"}
								size="sm"
								onClick={() => handleModeChange("multi")}
								className={cn(
									"h-8 rounded-full px-3 text-xs",
									selectionMode === "multi" && "shadow-sm",
								)}
							>
								{t("multi_select_mode")}
							</Button>
						</div>
					</div>
				</CardHeader>
				<CardContent className="pt-4">
					{selectionMode === "multi" ? (
						<div className="max-h-50 overflow-y-auto sm:max-h-25">
							<div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3 xl:grid-cols-4">
								{onlineServers.map((server) => (
									<Label
										key={server.id}
										htmlFor={`server-${server.id}`}
										className="flex cursor-pointer items-center justify-between space-x-3 rounded-sm border bg-background p-3 transition-colors hover:bg-muted/50"
									>
										<span className="flex-1 font-medium text-sm leading-none">
											{server.name}
										</span>
										<Switch
											id={`server-${server.id}`}
											checked={selectedServers.includes(server.id)}
											onCheckedChange={(checked) =>
												handleServerToggle(server.id, checked)
											}
										/>
									</Label>
								))}
							</div>
						</div>
					) : (
						<div className="max-h-50 overflow-y-auto sm:max-h-25">
							<RadioGroup
								value={selectedServers[0] ?? ""}
								onValueChange={handleSingleSelect}
								className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3 xl:grid-cols-4"
							>
								{onlineServers.map((server) => (
									<Label
										key={server.id}
										htmlFor={`server-radio-${server.id}`}
										className="flex cursor-pointer items-center space-x-3 rounded-sm border bg-background p-3 transition-colors hover:bg-muted/50"
									>
										<RadioGroupItem
											value={server.id}
											id={`server-radio-${server.id}`}
										/>
										<span className="flex-1 font-medium text-sm leading-none">
											{server.name}
										</span>
									</Label>
								))}
							</RadioGroup>
						</div>
					)}
				</CardContent>
			</Card>

			{selectedServers.length === 0 ? (
				<div className="flex flex-col items-center justify-center p-8">
					<p className="font-medium text-sm opacity-40">
						{t("no_servers_selected")}
					</p>
				</div>
			) : (
				<div className="space-y-6">
					{[...new Set(selectedServers)].map((serverId) => {
						const server = onlineServers.find((item) => item.id === serverId);
						return server ? (
							<ServerNetworkChart
								key={`chart-${serverId}`}
								serverId={serverId}
								serverName={server.name}
							/>
						) : null;
					})}
				</div>
			)}
		</div>
	);
}

export default AggregatedNetworkCharts;
