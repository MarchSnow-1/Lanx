// 前台服务器列表组件，展示标签筛选、分组与主机卡片
//
// Dashboard server list component showing tag filters, groups and host cards

import {
	ChartBarSquareIcon,
	MapIcon,
	ViewColumnsIcon,
} from "@heroicons/react/20/solid";
import {
	lazy,
	type RefObject,
	Suspense,
	useCallback,
	useEffect,
	useRef,
	useState,
} from "react";
import { useFilter } from "@/app/context/network-filter-context";
import { useServerData } from "@/app/context/server-data-context";
import { useStatus } from "@/app/context/status-context";
import GlobalLoading from "@/components/loading/GlobalLoading";
import { Loader } from "@/components/loading/Loader";
import ServerCard from "@/components/ServerCard";
import ServerCardInline from "@/components/ServerCardInline";
import ServiceMonitoring from "@/components/ServiceMonitoring";
import Switch from "@/components/Switch";
import ShinyText from "@/components/ui/shiny-text";
import { usePublicServices } from "@/hooks/use-public-services";
import type { ServerApi } from "@/lib/drivers/types";
import getEnv from "@/lib/env-entry";
import { describeFrontendError } from "@/lib/errors";
import { useTranslations } from "@/lib/use-translations";
import { cn } from "@/lib/utils";

const ServerGlobal = lazy(() => import("./Global"));

type ServerItem = ServerApi["result"][number];
type TranslationFn = ReturnType<typeof useTranslations>;

const sortServersByDisplayIndex = (servers: ServerItem[]) => {
	return [...servers].sort((a, b) => {
		const displayIndexDiff = (b.display_index || 0) - (a.display_index || 0);
		return displayIndexDiff !== 0 ? displayIndexDiff : a.id.localeCompare(b.id);
	});
};

const filterServersByStatus = (
	servers: ServerItem[],
	status: ReturnType<typeof useStatus>["status"],
) => {
	return status === "all"
		? servers
		: servers.filter((server) =>
				[status].includes(server.online_status ? "online" : "offline"),
			);
};

const filterServersByTag = (
	servers: ServerItem[],
	tag: string,
	defaultTag: string,
) => {
	return tag === defaultTag
		? servers
		: servers.filter((server) => server.tags.includes(tag));
};

const sortServersByNetwork = (servers: ServerItem[]) => {
	return [...servers].sort((a, b) => {
		if (!a.online_status && b.online_status) return 1;
		if (a.online_status && !b.online_status) return -1;
		if (!a.online_status && !b.online_status) return 0;
		return (
			b.status.NetInSpeed +
			b.status.NetOutSpeed -
			(a.status.NetInSpeed + a.status.NetOutSpeed)
		);
	});
};

const getTagCounts = (servers: ServerItem[]) => {
	return servers.reduce((acc: Record<string, number>, server) => {
		for (const tag of server.tags) {
			acc[tag] = (acc[tag] || 0) + 1;
		}
		return acc;
	}, {});
};

const LoadingState = ({ t }: { t: TranslationFn }) => (
	<div className="flex min-h-96 flex-col items-center justify-center">
		<div className="flex items-center gap-2 font-semibold text-sm">
			<ShinyText
				icon={<Loader visible={true} />}
				text={`${t("connecting")}...`}
				speed={3}
				delay={0}
				className={cn("font-medium text-[14px]")}
			/>
		</div>
	</div>
);

const ErrorState = ({ error, t }: { error: Error; t: TranslationFn }) => {
	const tError = useTranslations("errors");
	return (
		<div className="flex flex-col items-center justify-center">
			<p className="font-medium text-sm opacity-40">
				{describeFrontendError(error, tError)}
			</p>
			<p className="font-medium text-sm opacity-40">{t("error_message")}</p>
		</div>
	);
};

const ServerList = ({
	servers,
	inline,
	containerRef,
}: {
	servers: ServerItem[];
	inline: string;
	containerRef: RefObject<HTMLElement | null>;
}) => {
	if (inline === "1") {
		return (
			<section
				ref={containerRef}
				className="scrollbar-hidden flex flex-col gap-2 overflow-x-scroll p-px"
			>
				{servers.map((serverInfo) => (
					<ServerCardInline key={serverInfo.id} serverInfo={serverInfo} />
				))}
			</section>
		);
	}

	return (
		<section
			ref={containerRef}
			className="grid grid-cols-1 gap-2 md:grid-cols-2"
		>
			{servers.map((serverInfo) => (
				<ServerCard key={serverInfo.id} serverInfo={serverInfo} />
			))}
		</section>
	);
};

export default function ServerListClient() {
	const { status } = useStatus();
	const { filter } = useFilter();
	const t = useTranslations("ServerListClient");
	const tCommon = useTranslations("Common");
	const services = usePublicServices();
	const hasServices = (services.data?.services.length ?? 0) > 0;
	const containerRef = useRef<HTMLElement>(null);
	const defaultTag = "defaultTag";

	const [tag, setTag] = useState<string>(defaultTag);
	const [showMap, setShowMap] = useState<boolean>(false);
	const [showServices, setShowServices] = useState<boolean>(false);
	const [inline, setInline] = useState<string>("0");
	const restoreScrollPosition = useCallback(() => {
		const savedPosition = sessionStorage.getItem("scrollPosition");
		if (savedPosition && containerRef.current) {
			containerRef.current.scrollTop = Number(savedPosition);
		}
	}, []);

	useEffect(() => {
		const inlineState = localStorage.getItem("inline");
		if (inlineState !== null) {
			setInline(inlineState);
		}

		const showMapState = localStorage.getItem("showMap");
		if (showMapState !== null) {
			setShowMap(showMapState === "true");
		}

		const showServicesState = localStorage.getItem("showServices");
		if (showServicesState !== null) {
			setShowServices(showServicesState === "1");
		}

		const savedTag = sessionStorage.getItem("selectedTag") || defaultTag;
		setTag(savedTag);
		restoreScrollPosition();
	}, [restoreScrollPosition]);

	const handleTagChange = (newTag: string) => {
		setTag(newTag);
		sessionStorage.setItem("selectedTag", newTag);
		sessionStorage.setItem(
			"scrollPosition",
			String(containerRef.current?.scrollTop || 0),
		);
	};

	useEffect(() => {
		const handleRouteChange = () => {
			restoreScrollPosition();
		};

		window.addEventListener("popstate", handleRouteChange);
		return () => {
			window.removeEventListener("popstate", handleRouteChange);
		};
	}, [restoreScrollPosition]);

	const { data, error } = useServerData();

	if (error) return <ErrorState error={error} t={t} />;
	if (!data?.result) return <LoadingState t={t} />;

	const { result } = data;
	const sortedServers = sortServersByDisplayIndex(result);
	const filteredServersByStatus = filterServersByStatus(sortedServers, status);
	const allTag = filteredServersByStatus.flatMap((server) => server.tags);
	const uniqueTags = [...new Set(allTag)];
	uniqueTags.unshift(defaultTag);

	let filteredServers = filterServersByTag(
		filteredServersByStatus,
		tag,
		defaultTag,
	);

	if (filter) {
		filteredServers = sortServersByNetwork(filteredServers);
	}

	const tagCountMap = getTagCounts(filteredServersByStatus);

	return (
		<>
			<section className="flex w-full items-center gap-2 overflow-hidden">
				<button
					type="button"
					onClick={() => {
						const newShowMap = !showMap;
						setShowMap(newShowMap);
						localStorage.setItem("showMap", String(newShowMap));
					}}
					className={cn(
						"inset-shadow-2xs inset-shadow-white/20 flex cursor-pointer flex-col items-center gap-0 rounded-[50px] bg-blue-100 p-2.5 text-blue-600 transition-all dark:bg-blue-900 dark:text-blue-100",
						{
							"inset-shadow-black/20 bg-blue-600 text-white dark:bg-blue-100 dark:text-blue-600":
								showMap,
						},
					)}
				>
					<MapIcon className="size-[13px]" />
				</button>
				{hasServices && (
					<button
						type="button"
						onClick={() => {
							const newShowServices = !showServices;
							setShowServices(newShowServices);
							localStorage.setItem("showServices", newShowServices ? "1" : "0");
						}}
						aria-label={tCommon("services")}
						title={tCommon("services")}
						className={cn(
							"inset-shadow-2xs inset-shadow-white/20 flex cursor-pointer flex-col items-center gap-0 rounded-[50px] bg-blue-100 p-2.5 text-blue-600 transition-all dark:bg-blue-900 dark:text-blue-100",
							{
								"inset-shadow-black/20 bg-blue-600 text-white dark:bg-blue-100 dark:text-blue-600":
									showServices,
							},
						)}
					>
						<ChartBarSquareIcon className="size-[13px]" />
					</button>
				)}
				<button
					type="button"
					onClick={() => {
						const newInline = inline === "0" ? "1" : "0";
						setInline(newInline);
						localStorage.setItem("inline", newInline);
					}}
					className={cn(
						"inset-shadow-2xs inset-shadow-white/20 flex cursor-pointer flex-col items-center gap-0 rounded-[50px] bg-blue-100 p-2.5 text-blue-600 transition-all dark:bg-blue-900 dark:text-blue-100",
						{
							"inset-shadow-black/20 bg-blue-600 text-white dark:bg-blue-100 dark:text-blue-600":
								inline === "1",
						},
					)}
				>
					<ViewColumnsIcon className="size-[13px]" />
				</button>
				{(getEnv("NEXT_PUBLIC_ShowTag") === "true" ||
					uniqueTags.length > 1) && (
					<Switch
						allTag={uniqueTags}
						nowTag={tag}
						tagCountMap={tagCountMap}
						onTagChange={handleTagChange}
					/>
				)}
			</section>
			{showMap && (
				<Suspense fallback={<GlobalLoading />}>
					<ServerGlobal />
				</Suspense>
			)}
			{hasServices && showServices && <ServiceMonitoring />}
			<ServerList
				servers={filteredServers}
				inline={inline}
				containerRef={containerRef}
			/>
		</>
	);
}
