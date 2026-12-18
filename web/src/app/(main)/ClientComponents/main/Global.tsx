// 前台地图与全局信息布局组件，按需加载世界地图数据
//
// Dashboard map and global info layout component loading world map data on demand

import GlobalInfo from "@/app/(main)/ClientComponents/main/GlobalInfo";
import { InteractiveMap } from "@/app/(main)/ClientComponents/main/InteractiveMap";
import { useServerData } from "@/app/context/server-data-context";
import { TooltipProvider } from "@/app/context/tooltip-context";
import GlobalLoading from "@/components/loading/GlobalLoading";
import { describeFrontendError } from "@/lib/errors";
import { geoJsonString } from "@/lib/geo/geo-json-string";
import { useTranslations } from "@/lib/use-translations";
import { getCountryCodeForMap } from "@/lib/utils";

export default function ServerGlobal() {
	const { data: nezhaServerList, error } = useServerData();
	const tError = useTranslations("errors");

	if (error)
		return (
			<div className="flex flex-col items-center justify-center">
				<p className="font-medium text-sm opacity-40">
					{describeFrontendError(error, tError)}
				</p>
			</div>
		);

	if (!nezhaServerList) {
		return <GlobalLoading />;
	}

	const countryList: string[] = [];
	const serverCounts: { [key: string]: number } = {};

	for (const server of nezhaServerList.result) {
		if (server.host.CountryCode) {
			// 将 Emoji 国旗或国家标识转换为地图使用的标准国家代码
			// Convert emoji flags or country identifiers to standard country codes for map display
			const countryCode = getCountryCodeForMap(server.host.CountryCode);

			if (countryCode) {
				if (!countryList.includes(countryCode)) {
					countryList.push(countryCode);
				}
				serverCounts[countryCode] = (serverCounts[countryCode] || 0) + 1;
			}
		}
	}

	const width = 900;
	const height = 500;

	const geoJson = JSON.parse(geoJsonString);
	const filteredFeatures = geoJson.features.filter(
		(feature: any) => feature.properties.iso_a3_eh !== "",
	);

	return (
		<section className="mt-[3.2px] flex flex-col gap-4">
			<GlobalInfo countries={countryList} />
			<div className="w-full overflow-x-auto">
				<TooltipProvider>
					<InteractiveMap
						countries={countryList}
						serverCounts={serverCounts}
						width={width}
						height={height}
						filteredFeatures={filteredFeatures}
						nezhaServerList={nezhaServerList}
					/>
				</TooltipProvider>
			</div>
		</section>
	);
}
