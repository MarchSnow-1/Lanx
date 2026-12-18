// 管理后台设置上下文：加载 Lanx 站点设置供外壳与设置页共享
// Admin settings context: load Lanx site settings for the shell and settings page

import { createContext, useContext, useEffect, useMemo } from "react";
import { fetchAdminSettings } from "@/admin/api/settings";
import {
	type AdminSettings,
	DEFAULT_ADMIN_SETTINGS,
} from "@/admin/types/admin";
import { useAsyncResource } from "./useAsyncResource";

interface AdminSettingsContextValue {
	settings: AdminSettings;
	loading: boolean;
	error: unknown;
	refresh: () => void;
	updateSettings: (settings: AdminSettings) => void;
}

const AdminSettingsContext = createContext<AdminSettingsContextValue>({
	settings: DEFAULT_ADMIN_SETTINGS,
	loading: true,
	error: null,
	refresh: () => {},
	updateSettings: () => {},
});

export function AdminSettingsProvider({
	children,
}: {
	children: React.ReactNode;
}) {
	const { data, loading, error, refresh, setData } =
		useAsyncResource(fetchAdminSettings);

	// 全局运行时开关跟随管理端加载到的设置，供头部判断是否显示卡通人物
	// Keep the global runtime flag in sync with loaded admin settings for the header mascot check
	useEffect(() => {
		if (!data) return;
		window.DisableAnimatedMan = data.disable_cartoon;
	}, [data]);

	const value = useMemo<AdminSettingsContextValue>(
		() => ({
			settings: data ?? DEFAULT_ADMIN_SETTINGS,
			loading,
			error,
			refresh,
			updateSettings: setData,
		}),
		[data, loading, error, refresh, setData],
	);

	return (
		<AdminSettingsContext.Provider value={value}>
			{children}
		</AdminSettingsContext.Provider>
	);
}

export function useAdminSettings(): AdminSettingsContextValue {
	return useContext(AdminSettingsContext);
}
