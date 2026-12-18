// Lanx 前台布局外壳，组合共享 Provider、页头、页脚与命令面板
//
// Lanx dashboard layout shell combining shared providers, header, footer and command palette

import type { ReactNode } from "react";
import { CommandProvider } from "@/app/context/command-context";
import { FilterProvider } from "@/app/context/network-filter-context";
import { ServerDataProvider } from "@/app/context/server-data-context";
import { StatusProvider } from "@/app/context/status-context";
import { DashCommand } from "@/components/DashCommand";
import Footer from "@/components/Footer";
import Header from "@/components/Header";
import { useRuntimeConfig } from "@/lib/runtime-config";

// 前台共享布局：按 Provider 顺序挂载顶栏、数据轮询、命令面板与页脚
// Shared dashboard layout: mount the header, data polling, command palette and footer in provider order
export function DashboardShell({ children }: { children: ReactNode }) {
	// 订阅运行时配置，使站点标题、描述、开关与字体等设置在配置加载后刷新整棵前台组件树
	// Subscribe to runtime config so site title, description, switches and font settings refresh the dashboard tree once loaded
	useRuntimeConfig();

	return (
		<div className="flex min-h-screen w-full flex-col">
			<main className="flex min-h-[calc(100vh-calc(var(--spacing)*16))] flex-1 flex-col gap-4 bg-background p-4 md:p-10 md:pt-8">
				<CommandProvider>
					<FilterProvider>
						<StatusProvider>
							<Header />
							<ServerDataProvider>
								{children}
								<DashCommand />
							</ServerDataProvider>
							<Footer />
						</StatusProvider>
					</FilterProvider>
				</CommandProvider>
			</main>
		</div>
	);
}
