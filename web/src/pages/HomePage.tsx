// 前台首页路由页面，组合概览、服务器列表与地图
//
// Dashboard home route composing overview, server list and map

import ServerListClient from "@/app/(main)/ClientComponents/main/ServerListClient";
import ServerOverviewClient from "@/app/(main)/ClientComponents/main/ServerOverviewClient";

// 首页包含概览卡片、服务器列表与地图入口
// Home page contains overview cards, server list and map entry
export default function HomePage() {
	return (
		<div className="mx-auto grid w-full max-w-5xl gap-4 md:gap-6">
			<ServerOverviewClient />
			<ServerListClient />
		</div>
	);
}
