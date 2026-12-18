// 主机流量 Hook，请求七天或三十天流量数据并补齐缺失日期
//
// Host traffic hook requesting seven or thirty day traffic data and filling missing dates

import { useQuery } from "@tanstack/react-query";
import { useAuthStatus } from "@/lib/auth";
import { fetchPublicTraffic, fetchTraffic } from "@/lib/lanx-api";
import { trafficDateRange } from "@/lib/traffic";

// 按日流量查询：登录后调用私有端点，匿名访客调用公开端点；日期范围按 UTC 日历日计算
// Daily traffic query: authenticated users call the private endpoint and guests call the public endpoint; the range uses UTC calendar days
export function useAgentTraffic(
	agentId: string,
	days: number = 30,
	interfaceName?: string,
) {
	const authenticated = useAuthStatus() === "authenticated";
	return useQuery({
		queryKey: [
			"agent-traffic",
			agentId,
			days,
			interfaceName ?? "",
			authenticated,
		],
		queryFn: ({ signal }) => {
			const range = trafficDateRange(days);
			const query = {
				from: range.from,
				to: range.to,
				interface: interfaceName || undefined,
			};
			return authenticated
				? fetchTraffic(agentId, query, { signal })
				: fetchPublicTraffic(agentId, query, { signal });
		},
		enabled: agentId.length > 0,
		retry: false,
		staleTime: 4_000,
		refetchInterval: 5_000,
	});
}
