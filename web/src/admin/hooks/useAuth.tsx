// 管理后台会话 Hook：探测 Lanx 会话、退出登录并在 401 时跳转全局登录页
// Admin session hook: probe the Lanx session, sign out and jump to the shared login page on 401

import {
	createContext,
	useCallback,
	useContext,
	useEffect,
	useMemo,
	useRef,
	useState,
} from "react";
import { useLocation, useNavigate } from "react-router-dom";
import { toast } from "sonner";
import { ADMIN_UNAUTHORIZED_EVENT, AdminApiError } from "@/admin/api/http";
import { fetchAdminProfile } from "@/admin/api/profile";
import { fetchAdminSession, logoutAdmin } from "@/admin/api/session";
import { adminErrorMessage } from "@/admin/lib/errors";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import type { AdminProfile } from "@/admin/types/admin";
import { setAuthStatus } from "@/lib/auth";

interface AuthContextValue {
	profile: AdminProfile | undefined;
	loading: boolean;
	logout: () => Promise<void>;
	loggingOut: boolean;
	refreshProfile: () => Promise<AdminProfile>;
}

const AuthContext = createContext<AuthContextValue>({
	profile: undefined,
	loading: true,
	logout: async () => {},
	loggingOut: false,
	refreshProfile: async () => ({ username: "admin" }),
});

// 管理端只有一个管理员账号，Lanx 会话不返回用户名时使用这个固定展示名
// The admin console has a single administrator; use this fixed display name when the Lanx session omits the username
const DEFAULT_ADMIN_USERNAME = "admin";

export function buildAdminLoginPath(pathname: string, search = ""): string {
	const next = `${pathname}${search}`;
	return `/login?next=${encodeURIComponent(next)}`;
}

export function AdminAuthProvider({ children }: { children: React.ReactNode }) {
	const [profile, setProfile] = useState<AdminProfile | undefined>(undefined);
	const [loading, setLoading] = useState(true);
	const [loggingOut, setLoggingOut] = useState(false);
	const { t } = useAdminTranslation();
	const navigate = useNavigate();
	const location = useLocation();
	const locationRef = useRef(location);
	locationRef.current = location;
	const tRef = useRef(t);
	tRef.current = t;
	const loggingOutRef = useRef<Promise<void> | null>(null);

	const redirectToLogin = useCallback(() => {
		const current = locationRef.current;
		navigate(buildAdminLoginPath(current.pathname, current.search), {
			replace: true,
		});
	}, [navigate]);

	useEffect(() => {
		const controller = new AbortController();
		let active = true;
		void (async () => {
			try {
				const session = await fetchAdminSession(controller.signal);
				if (!active) return;
				if (!session.authenticated) {
					setProfile(undefined);
					// 同步前台共享的登录态，避免外层路由继续把管理页判定为已登录
					// Sync the shared frontend auth state so the outer route no longer treats the admin page as signed in
					setAuthStatus("anonymous");
					redirectToLogin();
					return;
				}
				let loadedProfile: AdminProfile = {
					username: session.username || DEFAULT_ADMIN_USERNAME,
				};
				try {
					const fetched = await fetchAdminProfile(controller.signal);
					if (!active) return;
					loadedProfile = fetched;
				} catch (profileError) {
					if (!active) return;
					if (
						profileError instanceof DOMException &&
						profileError.name === "AbortError"
					) {
						return;
					}
					if (
						profileError instanceof AdminApiError &&
						profileError.status === 401
					) {
						throw profileError;
					}
				}
				setProfile(loadedProfile);
				setAuthStatus("authenticated");
			} catch (error) {
				if (!active) return;
				if (error instanceof DOMException && error.name === "AbortError")
					return;
				if (error instanceof AdminApiError && error.status === 401) {
					setProfile(undefined);
					setAuthStatus("anonymous");
					redirectToLogin();
					return;
				}
				setProfile(undefined);
				toast(tRef.current("Error"), {
					description: adminErrorMessage(error),
				});
			} finally {
				if (active) setLoading(false);
			}
		})();
		return () => {
			active = false;
			controller.abort();
		};
	}, [redirectToLogin]);

	// 任意管理接口返回 401 时统一回到登录页，回跳地址保留当前管理路径
	// A 401 from any admin request returns to the login page while keeping the current admin path as the return target
	useEffect(() => {
		const handleUnauthorized = () => {
			setProfile(undefined);
			setAuthStatus("anonymous");
			redirectToLogin();
		};
		window.addEventListener(ADMIN_UNAUTHORIZED_EVENT, handleUnauthorized);
		return () =>
			window.removeEventListener(ADMIN_UNAUTHORIZED_EVENT, handleUnauthorized);
	}, [redirectToLogin]);

	const logout = useCallback(() => {
		if (loggingOutRef.current) return loggingOutRef.current;
		setLoggingOut(true);
		const run = (async () => {
			try {
				await logoutAdmin();
			} catch (error) {
				toast.error(tRef.current("LogoutFailed"), {
					description: adminErrorMessage(error),
				});
				return;
			}
			setProfile(undefined);
			setAuthStatus("anonymous");
			navigate("/login", { replace: true });
		})().finally(() => {
			loggingOutRef.current = null;
			setLoggingOut(false);
		});
		loggingOutRef.current = run;
		return run;
	}, [navigate]);

	const refreshProfile = useCallback(async () => {
		const nextProfile = await fetchAdminProfile();
		setProfile(nextProfile);
		return nextProfile;
	}, []);

	const value = useMemo(
		() => ({ profile, loading, logout, loggingOut, refreshProfile }),
		[profile, loading, logout, loggingOut, refreshProfile],
	);

	return <AuthContext.Provider value={value}>{children}</AuthContext.Provider>;
}

export function useAuth(): AuthContextValue {
	return useContext(AuthContext);
}
