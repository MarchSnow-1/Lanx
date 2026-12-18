// 前台服务器详情页面，组合详情、服务与在线历史标签
//
// Dashboard server detail page composing detail, services and online history tabs

import { useState } from "react";
import { useParams } from "react-router-dom";
import ServerDetailChartClient from "@/app/(main)/ClientComponents/detail/ServerDetailChartClient";
import ServerDetailClient from "@/app/(main)/ClientComponents/detail/ServerDetailClient";
import ServerDetailSummary from "@/app/(main)/ClientComponents/detail/ServerDetailSummary";
import ServerIPInfo from "@/app/(main)/ClientComponents/detail/ServerIPInfo";
import { useServerData } from "@/app/context/server-data-context";
import { ServerDetailLoading } from "@/components/loading/ServerDetailLoading";
import ServerDetailOnlineHistory from "@/components/ServerDetailOnlineHistory";
import ServiceMonitoring from "@/components/ServiceMonitoring";
import TabSwitch from "@/components/TabSwitch";
import { Separator } from "@/components/ui/separator";
import { TrafficPanel } from "@/features/server-detail/TrafficPanel";
import { describeFrontendError } from "@/lib/errors";
import { useRuntimeConfig } from "@/lib/runtime-config";
import { useTranslations } from "@/lib/use-translations";
import NotFoundPage from "@/pages/NotFoundPage";

// 详情页在 ServerDetail 布局上提供 Online 标签，三个标签共用同一详情头部与摘要条
// Detail page provides an Online tab alongside the ServerDetail layout; all three tabs share the same detail header and summary strip

type TabType = "Detail" | "Services" | "Online";
const TABS: TabType[] = ["Detail", "Services", "Online"];

export default function ServerDetailPage() {
	const { agentId = "" } = useParams<{ agentId: string }>();
	const [currentTab, setCurrentTab] = useState<TabType>("Detail");
	const { data, error, isLoading } = useServerData();
	const config = useRuntimeConfig();
	const t = useTranslations("ServerDetailClient");
	const tError = useTranslations("errors");

	const server = data?.result.find((item) => item.id === agentId);

	if (error) {
		return (
			<div className="mx-auto flex flex-col items-center justify-center gap-1 py-20 text-center">
				<p className="font-medium text-sm opacity-40">
					{describeFrontendError(error, tError)}
				</p>
				<p className="font-medium text-sm opacity-40">
					{t("detail_fetch_error_message")}
				</p>
			</div>
		);
	}

	if (!data || isLoading) {
		return (
			<main className="mx-auto grid w-full max-w-5xl gap-2">
				<ServerDetailLoading />
			</main>
		);
	}

	if (!server) {
		return <NotFoundPage />;
	}

	return (
		<main className="mx-auto grid w-full max-w-5xl gap-2">
			<ServerDetailClient server_id={agentId} />

			<nav className="my-2 flex w-full items-center">
				<Separator className="flex-1" />
				<div className="flex w-full max-w-64 justify-center">
					<TabSwitch
						tabs={TABS}
						currentTab={currentTab}
						setCurrentTab={(tab) => setCurrentTab(tab as TabType)}
					/>
				</div>
				<Separator className="flex-1" />
			</nav>

			{config.show_server_detail_summary && (
				<section>
					<ServerDetailSummary server_id={agentId} />
				</section>
			)}

			{currentTab === "Detail" && (
				<div className="flex flex-col gap-2">
					<ServerDetailChartClient server_id={agentId} />
					<TrafficPanel agentId={agentId} />
				</div>
			)}

			{currentTab === "Services" && (
				<div className="flex flex-col gap-2">
					{config.show_ip_info && <ServerIPInfo server_id={agentId} />}
					<ServiceMonitoring />
				</div>
			)}

			{currentTab === "Online" && (
				<ServerDetailOnlineHistory agent_id={agentId} />
			)}
		</main>
	);
}
