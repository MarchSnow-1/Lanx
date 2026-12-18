// 设置页分段导航：按主题分组的横向滚动标签，链接映射到 /admin/settings 子路径
// Settings section navigation: grouped horizontally scrolling tabs mapped to /admin/settings subpaths

import { Fragment, useEffect, useRef } from "react";
import { NavLink, useLocation } from "react-router-dom";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import { cn } from "@/admin/lib/utils";

interface SettingsPageLink {
	to: string;
	label: string;
}

export const SettingsTab = ({ className }: { className?: string }) => {
	const { t } = useAdminTranslation();
	const { pathname } = useLocation();
	const navRef = useRef<HTMLElement>(null);

	// 全部分组在 Lanx 管理端都展示，对应页面在未实现时只显示居中提示
	// All groups are shown in the Lanx admin console; pages without a backend render a centered tip
	const groups: SettingsPageLink[][] = [
		[
			{ to: "/admin/settings", label: t("Settings") },
			{ to: "/admin/settings/frontends", label: t("FrontendManager.Tab") },
			{ to: "/admin/settings/backup", label: t("Backup.Tab") },
			{ to: "/admin/settings/database", label: t("Database.Tab") },
		],
	];

	useEffect(() => {
		// pathname 仅作为滚动触发的依赖，这里显式读取
		// pathname only drives the scroll trigger; read it explicitly
		void pathname;
		const current = navRef.current?.querySelector<HTMLElement>(
			'[aria-current="page"]',
		);
		current?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
	}, [pathname]);

	return (
		<nav
			ref={navRef}
			aria-label={t("Settings")}
			className={cn(
				"mb-4 overflow-x-auto overflow-y-hidden border-b [scrollbar-width:thin]",
				className,
			)}
		>
			<div className="flex min-w-max items-center">
				{groups.map((pages, index) => (
					<Fragment key={pages[0].to}>
						{index > 0 && (
							<span aria-hidden className="mx-2 h-4 w-px bg-border" />
						)}
						<fieldset className="flex items-center">
							{pages.map((page) => (
								<NavLink
									key={page.to}
									to={page.to}
									end
									className={({ isActive }) =>
										cn(
											"whitespace-nowrap border-b-2 px-3 py-2.5 text-sm font-medium transition-colors",
											isActive
												? "border-primary text-foreground"
												: "border-transparent text-muted-foreground hover:border-border hover:text-foreground",
										)
									}
								>
									{page.label}
								</NavLink>
							))}
						</fieldset>
					</Fragment>
				))}
			</div>
		</nav>
	);
};
