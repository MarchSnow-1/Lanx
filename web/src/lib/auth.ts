// Lanx 前台认证状态模块，维护会话状态与登录重定向标记
//
// Lanx dashboard auth state module maintaining session state and the login redirect marker

import { useSyncExternalStore } from "react";

// 登录态只保存在内存里，由 /api/v1/auth/session 与接口 401 驱动
// Auth state lives in memory only and is driven by /api/v1/auth/session and API 401 responses

export type AuthStatus = "checking" | "anonymous" | "authenticated" | "error";

export interface AuthState {
	status: AuthStatus;
}

let currentState: AuthState = { status: "checking" };
const listeners = new Set<() => void>();
// 401 触发的重新登录标记：App 消费后跳转登录页，避免把会话过期误当成主动登出
// Re-login flag raised by a 401: App consumes it to navigate to the login page, so an expired session is not mistaken for an intentional logout
let loginRequired = false;

export function getAuthState(): AuthState {
	return currentState;
}

export function subscribeAuth(listener: () => void): () => void {
	listeners.add(listener);
	return () => {
		listeners.delete(listener);
	};
}

export function setAuthStatus(status: AuthStatus): void {
	if (status === "authenticated") loginRequired = false;
	if (currentState.status === status) return;
	currentState = { status };
	for (const listener of listeners) listener();
}

export function markLoginRequired(): void {
	loginRequired = true;
}

export function consumeLoginRequired(): boolean {
	const value = loginRequired;
	loginRequired = false;
	return value;
}

export function clearLoginRequired(): void {
	loginRequired = false;
}

// 查询或写请求收到 401 时登记一次性登录跳转并把登录态切为匿名
// Record the one-time login redirect and switch the auth state to anonymous when a query or mutation receives 401
export function markSessionExpired(): void {
	markLoginRequired();
	setAuthStatus("anonymous");
}

// React 组件订阅登录态
// React hook subscribing to the auth state
export function useAuthStatus(): AuthStatus {
	return useSyncExternalStore(
		subscribeAuth,
		() => currentState.status,
		() => currentState.status,
	);
}
