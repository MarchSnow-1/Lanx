// 移植并适配自 NezhaDash 的网络入口按钮，跳转到网络监控页
//
// Network entry button ported and adapted from NezhaDash linking to the network monitoring page

import { Activity } from "lucide-react";
import { Link } from "react-router-dom";
import getEnv from "@/lib/env-entry";
import { useTranslations } from "@/lib/use-translations";
import { Button } from "./ui/button";

export function NetworkButton() {
	const t = useTranslations("Common");
	// 当前模式不支持网络图表时隐藏网络入口
	// Hide network button when the active driver does not support network charts
	const isKomariMode = getEnv("NEXT_PUBLIC_Komari") === "true";
	const isMyNodeQueryMode = getEnv("NEXT_PUBLIC_MyNodeQuery") === "true";

	if (isKomariMode || isMyNodeQueryMode) {
		return null;
	}

	return (
		<Link to="/network">
			<Button
				variant="outline"
				size="sm"
				className="cursor-pointer rounded-full bg-white px-[9px] hover:bg-accent/50 dark:bg-black dark:hover:bg-accent/50"
				title={t("networkCharts")}
			>
				<Activity className="size-4" />
				<span className="sr-only">{t("networkCharts")}</span>
			</Button>
		</Link>
	);
}
