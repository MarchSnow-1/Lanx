// 移植并适配自 NezhaDash 的全局加载组件，用于前台路由与地图加载体感
//
// Global loading component ported and adapted from NezhaDash for route and map loading states

import { Loader } from "@/components/loading/Loader";
import { useTranslations } from "@/lib/use-translations";

export default function GlobalLoading() {
	const t = useTranslations("Global");
	return (
		<section className="mt-[3.2px] flex flex-col gap-4">
			<div className="flex min-h-40 flex-col items-center justify-center font-medium text-sm">
				{t("Loading")}
				<Loader visible={true} />
			</div>
		</section>
	);
}
