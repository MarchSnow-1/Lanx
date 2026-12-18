// Lanx 管理后台入口：挂载到 /admin/* 的独立管理应用，内部只使用相对路由
// Lanx admin entry: standalone admin app mounted at /admin/*, using only relative routes internally

import { useEffect } from "react";
import { Navigate, Route, Routes } from "react-router-dom";
import AdminShell from "./components/admin-shell";
import { ThemeProvider } from "./components/theme-provider";
import { AdminAuthProvider } from "./hooks/useAuth";
import { AdminSettingsProvider } from "./hooks/useSettings";
import { useAdminTranslation } from "./lib/use-admin-translation";
import DdnsPage from "./pages/DdnsPage";
import FrontendManagerPage from "./pages/FrontendManagerPage";
import NotificationPage from "./pages/NotificationPage";
import ProfilePage from "./pages/ProfilePage";
import ServerGroupPage from "./pages/ServerGroupPage";
import ServerPage from "./pages/ServerPage";
import ServicePage from "./pages/ServicePage";
import SettingsPage from "./pages/SettingsPage";
import UnimplementedPage, {
	type UnimplementedVariant,
} from "./pages/UnimplementedPage";
import "./admin.css";

function TipPage({
	titleKey,
	variant,
	hideTitle,
}: {
	titleKey: string;
	variant?: UnimplementedVariant;
	hideTitle?: boolean;
}) {
	const { t } = useAdminTranslation();
	return (
		<UnimplementedPage
			title={t(titleKey)}
			variant={variant}
			hideTitle={hideTitle}
		/>
	);
}

// 未实现的官方页面保留路由、导航入口与页面标题，数据区显示居中提示
// 涉及官方页面：/dashboard/cron、/dashboard/notification、/dashboard/alert-rule、/dashboard/nat、/dashboard/notification-group、/dashboard/transfer、/dashboard/terminal/:id、/dashboard/settings/frontends、/dashboard/settings/backup、/dashboard/settings/database、/dashboard/settings/user、/dashboard/settings/online-user、/dashboard/settings/waf、/dashboard/settings/api-tokens、/dashboard/settings/mcp-oauth、/dashboard/mcp/authorize
// 管理端登录复用全局 /login，未登录时由外层守卫与本应用守卫跳转
// Unimplemented official pages keep their routes, navigation entries and titles, and show a centered tip in the data area
// Official pages: /dashboard/cron, /dashboard/notification, /dashboard/alert-rule, /dashboard/nat, /dashboard/notification-group, /dashboard/transfer, /dashboard/terminal/:id, /dashboard/settings/frontends, /dashboard/settings/backup, /dashboard/settings/database, /dashboard/settings/user, /dashboard/settings/online-user, /dashboard/settings/waf, /dashboard/settings/api-tokens, /dashboard/settings/mcp-oauth, /dashboard/mcp/authorize
// Admin sign-in reuses the shared /login; anonymous visits are redirected by the outer guard and this app's guard
function AdminRoutes() {
	return (
		<Routes>
			<Route element={<AdminShell />}>
				<Route index element={<ServerPage />} />
				<Route path="service" element={<ServicePage />} />
				<Route
					path="notification"
					element={<NotificationPage defaultTab="channels" />}
				/>
				<Route
					path="alert-rule"
					element={<NotificationPage defaultTab="rules" />}
				/>
				<Route path="ddns" element={<DdnsPage />} />
				<Route path="server-group" element={<ServerGroupPage />} />
				<Route
					path="notification-group"
					element={<NotificationPage defaultTab="groups" />}
				/>
				<Route path="terminal/:id" element={<TipPage titleKey="Terminal" />} />
				<Route path="profile" element={<ProfilePage />} />
				<Route path="settings">
					<Route index element={<SettingsPage />} />
					<Route path="frontends" element={<FrontendManagerPage />} />
					<Route
						path="backup"
						element={<TipPage titleKey="Backup.Tab" variant="settings" />}
					/>
					<Route
						path="database"
						element={<TipPage titleKey="Database.Tab" variant="settings" />}
					/>
				</Route>
				<Route
					path="login"
					element={<Navigate to="/login?next=%2Fadmin" replace />}
				/>
				<Route path="*" element={<Navigate to="/admin" replace />} />
			</Route>
		</Routes>
	);
}

export default function AdminApp() {
	useEffect(() => {
		// 管理端专属主题变量仅在挂载期间挂在 html 上，离开 /admin 即移除
		// Admin theme variables live on html only while mounted and are removed after leaving /admin
		const root = document.documentElement;
		root.classList.add("admin-theme");
		return () => root.classList.remove("admin-theme");
	}, []);

	return (
		<ThemeProvider defaultTheme="system" storageKey="vite-ui-theme">
			<AdminSettingsProvider>
				<AdminAuthProvider>
					<AdminRoutes />
				</AdminAuthProvider>
			</AdminSettingsProvider>
		</ThemeProvider>
	);
}
