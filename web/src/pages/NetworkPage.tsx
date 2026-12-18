// 前台网络延迟图表页面，按服务器展示服务延迟走势
//
// Dashboard network latency chart page showing service latency trends per server

import { AggregatedNetworkCharts } from "@/app/(main)/ClientComponents/network/AggregatedNetworkCharts";
import { useTranslations } from "@/lib/use-translations";

// 页面使用网络延迟页的标题、说明与最大宽度结构，主体接入按服务器聚合的服务延迟数据
// The page uses the network latency page title, description and max-width structure, with per-server service latency data as its body
export default function NetworkPage() {
	const t = useTranslations("NetworkPage");

	return (
		<main className="mx-auto grid w-full max-w-5xl gap-4 md:gap-6">
			<div className="space-y-2">
				<h1 className="font-semibold text-xl">{t("title")}</h1>
				<p className="text-muted-foreground text-sm">{t("description")}</p>
			</div>
			<AggregatedNetworkCharts />
		</main>
	);
}
