// 前台 React Query 客户端，配置重试策略与统一 401 处理
//
// Dashboard React Query client configuring retry policy and shared 401 handling

import { QueryCache, QueryClient } from "@tanstack/react-query";
import { markSessionExpired } from "@/lib/auth";
import { isUnauthorizedError } from "@/lib/http";

// 私有查询收到 401 表示会话已失效，统一切回登录界面并停止后续轮询；公开主页接口的 401 由公开主页自行跳登录
// A 401 on a private query means the session is gone, so switch to the login screen and stop polling; a 401 on the public homepage endpoint is handled by that page itself
export function createAppQueryClient(): QueryClient {
	return new QueryClient({
		queryCache: new QueryCache({
			onError: (error, query) => {
				if (!isUnauthorizedError(error)) return;
				if (query.queryKey[0] === "public-agents") return;
				markSessionExpired();
			},
		}),
		defaultOptions: {
			queries: {
				retry: false,
				refetchOnWindowFocus: false,
			},
			mutations: { retry: false },
		},
	});
}

export const queryClient = createAppQueryClient();

// 登录、登出或进入登录界面时清空缓存，避免把上一会话的数据带给下一次登录
// Drop cached data on login/logout so a new session does not see data from a previous one
export function resetQueryCache(client: QueryClient = queryClient): void {
	void client.cancelQueries();
	client.clear();
}
