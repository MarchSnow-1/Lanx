// 前台路由入口，组合公开页面、登录页、管理端懒加载与登录守卫
//
// Dashboard router entry combining public pages, the sign-in page, lazy admin loading and the login guard

import { lazy, Suspense, useCallback, useEffect } from "react";
import { useTranslation } from "react-i18next";
import {
	Navigate,
	Outlet,
	Route,
	BrowserRouter as Router,
	Routes,
	useLocation,
	useNavigate,
} from "react-router-dom";
import { DashboardShell } from "@/components/DashboardShell";
import { GlobalToaster } from "@/components/GlobalToaster";
import { Loader } from "@/components/loading/Loader";
import i18n, { resolveSupportedLanguage } from "@/i18n";
import { consumeLoginRequired, setAuthStatus, useAuthStatus } from "@/lib/auth";
import { isUnauthorizedError } from "@/lib/http";
import { fetchSession } from "@/lib/lanx-api";
import { buildLoginPath } from "@/lib/navigation";
import {
	loadPublicConfig,
	reloadPublicConfig,
	setServerVersion,
	syncCustomAssetsForRoute,
	useRuntimeConfig,
} from "@/lib/runtime-config";
import { safeLocalStorage } from "@/lib/storage";
import HomePage from "@/pages/HomePage";
import LoginPage from "@/pages/LoginPage";
import NetworkPage from "@/pages/NetworkPage";
import NotFoundPage from "@/pages/NotFoundPage";
import ServerDetailPage from "@/pages/ServerDetailPage";

// 管理后台只在此处按需加载并做登录守卫；AdminApp 内部使用相对子路由
// Load the admin app on demand behind a login guard only here; AdminApp uses relative child routes internally
const AdminApp = lazy(() => import("@/admin/AdminApp"));

function AdminRoute() {
	const authStatus = useAuthStatus();
	const location = useLocation();

	if (authStatus !== "authenticated") {
		return (
			<Navigate
				to={buildLoginPath(`${location.pathname}${location.search}`)}
				replace
			/>
		);
	}

	return (
		<Suspense
			fallback={
				<div className="flex min-h-dvh items-center justify-center bg-background">
					<Loader visible={true} />
				</div>
			}
		>
			<AdminApp />
		</Suspense>
	);
}

// 任意私有查询返回 401 时，把“会话失效”转成一次性跳转到登录页并保留当前地址用于回跳
// When any private query returns 401, turn the expired session into a one-time redirect to login while keeping the current location as the return target
function LoginRequiredRedirect() {
	const authStatus = useAuthStatus();
	const location = useLocation();
	const navigate = useNavigate();

	useEffect(() => {
		if (authStatus !== "anonymous") return;
		if (location.pathname === "/login") return;
		if (!consumeLoginRequired()) return;
		navigate(buildLoginPath(`${location.pathname}${location.search}`), {
			replace: true,
		});
	}, [authStatus, location.pathname, location.search, navigate]);

	return null;
}

// 监听 SPA 路由变化，确保进入后台时移除前台自定义 CSS 与 HTML
// Watch SPA route changes so dashboard custom CSS and HTML are removed when entering admin routes
function CustomAssetsRouteSync() {
	const location = useLocation();

	useEffect(() => {
		syncCustomAssetsForRoute(location.pathname);
	}, [location.pathname]);

	return null;
}

function BootScreen() {
	return (
		<div className="flex min-h-dvh items-center justify-center bg-background">
			<Loader visible={true} />
		</div>
	);
}

function SessionErrorScreen({ onRetry }: { onRetry: () => void }) {
	const { t } = useTranslation();
	return (
		<div className="flex min-h-dvh flex-col items-center justify-center gap-3 bg-background px-4 text-center">
			<p className="font-semibold text-sm">
				{t("error.backendUnavailableTitle")}
			</p>
			<p className="text-muted-foreground max-w-sm text-xs leading-relaxed">
				{t("error.backendUnavailableDescription")}
			</p>
			<button
				type="button"
				onClick={onRetry}
				className="cursor-pointer rounded-[8px] border border-stone-300 bg-card px-2.5 py-1 font-semibold text-sm shadow-lg shadow-stone-200/50 transition-all hover:brightness-95 dark:border-stone-800 dark:shadow-none"
			>
				{t("error.retry")}
			</button>
		</div>
	);
}

// 根组件：启动时并行读取会话与公开配置，按登录态展示登录页、前台路由与受保护的管理后台
// Root component: fetch the session and public config on startup, then show login, dashboard routes and guarded admin based on auth state
const App: React.FC = () => {
	const authStatus = useAuthStatus();
	const config = useRuntimeConfig();
	const checkSession = useCallback(async () => {
		setAuthStatus("checking");
		try {
			const session = await fetchSession();
			setServerVersion(session.server_version);
			setAuthStatus(session.authenticated ? "authenticated" : "anonymous");
		} catch (error: unknown) {
			setAuthStatus(isUnauthorizedError(error) ? "anonymous" : "error");
		}
	}, []);

	useEffect(() => {
		void loadPublicConfig();
	}, []);

	useEffect(() => {
		// 登录态切换后强制刷新站点设置，确保游客/登录态版本开关等配置立即生效
		// Force-refresh site settings on auth transition so guest/auth version switches apply immediately
		if (authStatus === "authenticated" || authStatus === "anonymous") {
			void reloadPublicConfig();
		}
	}, [authStatus]);

	useEffect(() => {
		void checkSession();
	}, [checkSession]);

	useEffect(() => {
		// 仅在访客尚未保存语言选择时采用站点设置的默认语言
		// Apply the configured default locale only while the visitor has not saved a language choice
		if (safeLocalStorage.getItem("language")) return;
		const resolved = resolveSupportedLanguage(config.default_locale);
		if (resolved && i18n.resolvedLanguage !== resolved) {
			void i18n.changeLanguage(resolved);
		}
	}, [config.default_locale]);

	useEffect(() => {
		document.title = config.site_title.trim() || "Lanx";
	}, [config.site_title]);

	if (authStatus === "checking") return <BootScreen />;
	if (authStatus === "error") {
		return <SessionErrorScreen onRetry={() => void checkSession()} />;
	}

	return (
		<Router basename={import.meta.env.BASE_URL}>
			<CustomAssetsRouteSync />
			<LoginRequiredRedirect />
			<Routes>
				<Route path="/login" element={<LoginPage />} />
				<Route path="/admin/*" element={<AdminRoute />} />
				<Route
					element={
						<DashboardShell>
							<Outlet />
						</DashboardShell>
					}
				>
					<Route path="/" element={<HomePage />} />
					<Route path="/network" element={<NetworkPage />} />
					<Route path="/server/:agentId" element={<ServerDetailPage />} />
					<Route path="*" element={<NotFoundPage />} />
				</Route>
			</Routes>
			<GlobalToaster />
		</Router>
	);
};

export default App;
