// 服务监控 Hook，按登录态读取含隐藏节点的私有接口或公开接口，并在失败时保留错误状态
//
// Service monitoring hook reading the private or public endpoint based on auth state and keeping error state on failures

import { useQuery } from "@tanstack/react-query";
import { useAuthStatus } from "@/lib/auth";
import { fetchPublicServices, fetchServices } from "@/lib/lanx-api";

// 已登录用户读取包含对游客隐藏节点的服务数据，匿名访客继续读取公开视图
// Signed-in users read service data including agents hidden from guests, while guests keep reading the public view
export function usePublicServices() {
	const authenticated = useAuthStatus() === "authenticated";
	return useQuery({
		queryKey: ["public-services", authenticated],
		queryFn: ({ signal }) =>
			authenticated
				? fetchServices({ signal })
				: fetchPublicServices({ signal }),
		refetchInterval: 10_000,
		retry: false,
	});
}
