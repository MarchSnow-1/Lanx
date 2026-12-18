// 服务器数据轮询与登录态上下文
//
// Server data polling and auth-aware context

import { useQuery } from "@tanstack/react-query";
import {
	createContext,
	type ReactNode,
	useContext,
	useEffect,
	useMemo,
} from "react";
import { useLocation, useMatch, useNavigate } from "react-router-dom";
import { markSessionExpired, useAuthStatus } from "@/lib/auth";
import type { NezhaAPISafe, ServerApi } from "@/lib/drivers/types";
import { isUnauthorizedError } from "@/lib/http";
import {
	fetchAgents,
	fetchPublicAgent,
	fetchPublicAgents,
} from "@/lib/lanx-api";
import { buildLoginPath } from "@/lib/navigation";
import { useRuntimeConfig } from "@/lib/runtime-config";
import {
	buildServerApi,
	dashboardServerFromAgent,
	dashboardServerFromPublic,
	dashboardServerFromPublicDetail,
} from "@/lib/server-view";

// 前台数据 Provider：登录后读取私有 agents 快照，匿名访客读取公开摘要；401 时按既有登录跳转规则处理
// Dashboard data provider: authenticated users read private agent snapshots and guests read public summaries; 401 responses follow the existing login redirect rules

interface ServerDataContextType {
	data: ServerApi | undefined;
	error: Error | undefined;
	isLoading: boolean;
	refresh: () => void;
}

const ServerDataContext = createContext<ServerDataContextType | undefined>(
	undefined,
);

function mapServers(authenticated: boolean, agents: unknown[]): ServerApi {
	const result: NezhaAPISafe[] = authenticated
		? (agents as Parameters<typeof dashboardServerFromAgent>[0][]).map(
				dashboardServerFromAgent,
			)
		: (agents as Parameters<typeof dashboardServerFromPublic>[0][]).map(
				dashboardServerFromPublic,
			);
	return buildServerApi(result);
}

export function ServerDataProvider({ children }: { children: ReactNode }) {
	const authStatus = useAuthStatus();
	const authenticated = authStatus === "authenticated";
	const config = useRuntimeConfig();
	const refreshInterval = Math.min(
		60000,
		Math.max(1000, config.fetch_interval_ms || 5000),
	);
	const navigate = useNavigate();
	const location = useLocation();
	const detailMatch = useMatch("/server/:agentId");
	const detailAgentId = detailMatch?.params.agentId;

	const query = useQuery<ServerApi, Error>({
		queryKey: ["dashboard-servers", authenticated],
		queryFn: async ({ signal }) => {
			if (authenticated) {
				const response = await fetchAgents({ signal });
				return mapServers(true, response.agents);
			}
			const response = await fetchPublicAgents({ signal });
			return mapServers(false, response.agents);
		},
		refetchInterval: refreshInterval,
		refetchOnWindowFocus: false,
		retry: false,
		staleTime: 0,
	});

	// 公开详情：公开列表只含摘要，进入详情页时再取包含最新上报的主机详情以补齐进程/连接等指标
	// Public detail: the public list contains summaries only, so fetch the host detail with the latest report on the detail page to fill process and connection metrics
	const detailQuery = useQuery({
		queryKey: ["public-agent-detail", detailAgentId ?? "", authenticated],
		queryFn: ({ signal }) => {
			if (!detailAgentId) throw new Error("missing agent id");
			return fetchPublicAgent(detailAgentId, { signal });
		},
		enabled: !authenticated && Boolean(detailAgentId),
		refetchInterval: refreshInterval,
		refetchOnWindowFocus: false,
		retry: false,
		staleTime: 0,
	});

	const mergedData = useMemo<ServerApi | undefined>(() => {
		const listData = query.data;
		if (!listData) return undefined;
		if (authenticated || !detailAgentId || !detailQuery.data) return listData;
		const detailView = dashboardServerFromPublicDetail(detailQuery.data);
		if (!listData.result.some((item) => item.id === detailView.id))
			return listData;
		return {
			...listData,
			result: listData.result.map((item) =>
				item.id === detailView.id ? detailView : item,
			),
		};
	}, [query.data, authenticated, detailAgentId, detailQuery.data]);

	useEffect(() => {
		const error = query.error ?? detailQuery.error;
		if (!error || !isUnauthorizedError(error)) return;
		if (authenticated) {
			markSessionExpired();
		}
		const target = `${location.pathname}${location.search}`;
		navigate(buildLoginPath(target === "/login" ? "/" : target), {
			replace: true,
		});
	}, [
		query.error,
		detailQuery.error,
		authenticated,
		location.pathname,
		location.search,
		navigate,
	]);

	const value = useMemo<ServerDataContextType>(
		() => ({
			data: mergedData,
			error: query.error ?? undefined,
			isLoading: query.isLoading,
			refresh: () => {
				void query.refetch();
			},
		}),
		[mergedData, query.error, query.isLoading, query.refetch],
	);

	return (
		<ServerDataContext.Provider value={value}>
			{children}
		</ServerDataContext.Provider>
	);
}

export function useServerData() {
	const context = useContext(ServerDataContext);
	if (context === undefined) {
		throw new Error("useServerData must be used within a ServerDataProvider");
	}
	return context;
}
