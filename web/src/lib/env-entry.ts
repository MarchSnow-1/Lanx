// 环境变量兼容模块，把旧版 NEXT_PUBLIC 配置名映射到运行时配置项
//
// Environment compatibility module mapping legacy NEXT_PUBLIC names to runtime settings

import { getRuntimeConfig } from "@/lib/runtime-config";

// 提供 NezhaDash 组件的环境开关读取：值来自默认配置、Vite 环境变量与 /api/v1/public/config
// Env-switch reader for NezhaDash components: values come from defaults, Vite env vars and /api/v1/public/config
export default function getEnv(key: string): string | undefined {
	const config = getRuntimeConfig();
	const bool = (value: boolean) => (value ? "true" : "false");
	switch (key) {
		case "NEXT_PUBLIC_NezhaFetchInterval":
			return String(config.fetch_interval_ms);
		case "NEXT_PUBLIC_ShowFlag":
			return bool(config.show_flag);
		case "NEXT_PUBLIC_DisableCartoon":
			return bool(config.disable_cartoon);
		case "NEXT_PUBLIC_ShowTag":
			return bool(config.show_tag);
		case "NEXT_PUBLIC_ShowTagCount":
			return bool(config.show_tag_count);
		case "NEXT_PUBLIC_ShowNetTransfer":
			return bool(config.show_net_transfer);
		case "NEXT_PUBLIC_ForceUseSvgFlag":
			return bool(config.force_use_svg_flag);
		case "NEXT_PUBLIC_FixedTopServerName":
			return bool(config.fixed_top_server_name);
		case "NEXT_PUBLIC_CustomLogo":
			return config.logo_url || undefined;
		case "NEXT_PUBLIC_CustomTitle":
			return config.site_title || undefined;
		case "NEXT_PUBLIC_CustomDescription":
			return config.site_description || undefined;
		case "NEXT_PUBLIC_Links":
			return config.links.length > 0 ? JSON.stringify(config.links) : undefined;
		case "NEXT_PUBLIC_DisableIndex":
			return bool(config.disable_index);
		case "NEXT_PUBLIC_ShowIpInfo":
			return bool(config.show_ip_info);
		case "NEXT_PUBLIC_ShowServerDetailSummary":
			return bool(config.show_server_detail_summary);
		case "NEXT_PUBLIC_Komari":
		case "NEXT_PUBLIC_MyNodeQuery":
			return "false";
		default:
			return undefined;
	}
}
