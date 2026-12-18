// 单个服务器的服务延迟时序 Hook，登录后读取私有接口，访客读取公开接口
//
// Per-server service latency series hook; signed-in users read the private endpoint and guests read the public one

import { useQuery } from "@tanstack/react-query";
import { useAuthStatus } from "@/lib/auth";
import {
	fetchAgentServiceSeries,
	fetchPublicAgentServiceSeries,
} from "@/lib/lanx-api";

export function useAgentServiceSeries(agentId: string) {
	const authenticated = useAuthStatus() === "authenticated";
	return useQuery({
		queryKey: ["agent-service-series", agentId, authenticated],
		queryFn: ({ signal }) =>
			authenticated
				? fetchAgentServiceSeries(agentId, { signal })
				: fetchPublicAgentServiceSeries(agentId, { signal }),
		enabled: agentId.length > 0,
		refetchInterval: 15_000,
		retry: false,
	});
}
