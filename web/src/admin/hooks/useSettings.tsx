// 管理后台设置上下文：加载 Lanx 站点设置供外壳与设置页共享
// Admin settings context: load Lanx site settings for the shell and settings page

import { createContext, useContext, useEffect, useMemo } from "react";
import { fetchAdminSettings } from "@/admin/api/settings";
import {
	type AdminSettings,
	DEFAULT_ADMIN_SETTINGS,
} from "@/admin/types/admin";
import {
	applyRuntimeConfigPatch,
	reloadPublicConfig,
} from "@/lib/runtime-config";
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

	// 全局运行时开关跟随管理端加载/保存的设置，避免修改后需刷新页面才生效
	// Sync loaded/saved admin settings immediately into the live runtime config so changes apply without a reload
	useEffect(() => {
		if (!data) return;
		window.DisableAnimatedMan = data.disable_cartoon;
		applyRuntimeConfigPatch({
			site_title: data.site_title,
			site_description: data.site_description,
			logo_url: data.logo_url,
			links: data.links,
			default_locale: data.default_locale,
			show_flag: data.show_flag,
			disable_cartoon: data.disable_cartoon,
			reduce_motion: data.reduce_motion,
			show_tag: data.show_tag,
			show_tag_count: data.show_tag_count,
			show_net_transfer: data.show_net_transfer,
			force_use_svg_flag: data.force_use_svg_flag,
			fixed_top_server_name: data.fixed_top_server_name,
			disable_index: data.disable_index,
			show_ip_info: data.show_ip_info,
			show_server_detail_summary: data.show_server_detail_summary,
			show_online_periods: data.show_online_periods,
			fetch_interval_ms: data.fetch_interval_ms,
			font_family: data.font_family,
			theme_color: data.theme_color,
			size_unit: data.size_unit,
			speed_unit: data.speed_unit,
			custom_css: data.custom_css,
			custom_html: data.custom_html,
		});
		void reloadPublicConfig();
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
