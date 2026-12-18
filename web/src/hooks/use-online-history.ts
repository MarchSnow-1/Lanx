// 在线历史 Hook，请求公开或私有在线历史并转换为展示数据
//
// Online history hook requesting public or private history and shaping display data

import { useQuery } from "@tanstack/react-query";
import { useAuthStatus } from "@/lib/auth";
import { fetchOnlineHistory, fetchPublicOnlineHistory } from "@/lib/lanx-api";

// 在线历史查询：登录后使用私有端点，匿名访客使用公开端点，默认读取 7 天窗口
// Online history query: authenticated users use the private endpoint and guests use the public endpoint; defaults to a 7-day window
export function useOnlineHistory(agentId: string, days: number) {
	const authenticated = useAuthStatus() === "authenticated";
	return useQuery({
		queryKey: ["online-history", agentId, days, authenticated],
		queryFn: ({ signal }) =>
			authenticated
				? fetchOnlineHistory(agentId, days, { signal })
				: fetchPublicOnlineHistory(agentId, days, { signal }),
		enabled: agentId.length > 0,
		retry: false,
		refetchInterval: 60_000,
	});
}
