// 地图区域说明组件，展示服务器分布与筛选提示
//
// Map region info component showing server distribution and filter hints

import { useTranslations } from "@/lib/use-translations";

type GlobalInfoProps = {
	countries: string[];
};

export default function GlobalInfo({ countries }: GlobalInfoProps) {
	const t = useTranslations("Global");
	return (
		<section className="flex items-center justify-between">
			<p className="font-medium text-sm opacity-40">
				{t("Distributions")} {countries.length} {t("Regions")}
			</p>
		</section>
	);
}
