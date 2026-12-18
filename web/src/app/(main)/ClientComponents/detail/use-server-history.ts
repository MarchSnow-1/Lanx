// 主机历史数据 Hook，按登录态请求公开或私有历史并转换为图表序列
//
// Host history hook requesting public or private history by auth state and shaping chart series

import { useQuery } from "@tanstack/react-query";
import { useMemo } from "react";
import { useAuthStatus } from "@/lib/auth";
import type {
	NezhaAPISafe,
	ServerDataWithTimestamp,
} from "@/lib/drivers/types";
import { fetchHistory, fetchPublicHistory } from "@/lib/lanx-api";
import { historyFromReports } from "@/lib/server-view";

// 详情图表历史：读取 Lanx 的 /history 响应并在数据层转换为图表快照；登录态切换对应私有/公开端点
// Detail chart history: read Lanx /history responses and convert them into chart snapshots in the data layer; auth state selects private or public endpoints
export function useServerHistory(
	agentId: string,
	base: NezhaAPISafe | undefined,
): ServerDataWithTimestamp[] {
	const authenticated = useAuthStatus() === "authenticated";
	const query = useQuery({
		queryKey: ["server-history", agentId, authenticated],
		queryFn: ({ signal }) =>
			authenticated
				? fetchHistory(agentId, 30, { signal })
				: fetchPublicHistory(agentId, 30, { signal }),
		enabled: agentId.length > 0,
		retry: false,
		refetchInterval: 5000,
	});
	const reports = query.data?.history;
	return useMemo(() => {
		if (!base || !reports) return [];
		return historyFromReports(base, reports);
	}, [base, reports]);
}
