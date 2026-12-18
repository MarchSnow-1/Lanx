// 分组页切换标签：提供 server-group 与 notification-group 的双标签入口
// Group page switch tabs: dual-tab entries for server-group and notification-group

import { Link, useLocation } from "react-router-dom";
import { Tabs, TabsList, TabsTrigger } from "@/admin/components/ui/tabs";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";

export function GroupTab({ className }: { className?: string }) {
	const { t } = useAdminTranslation();
	const location = useLocation();

	return (
		<Tabs value={location.pathname} className={className}>
			<TabsList className="grid w-full grid-cols-2">
				<TabsTrigger value="/admin/server-group" asChild>
					<Link to="/admin/server-group">{t("Server")}</Link>
				</TabsTrigger>
				<TabsTrigger value="/admin/notification-group" asChild>
					<Link to="/admin/notification-group">{t("Notification")}</Link>
				</TabsTrigger>
			</TabsList>
		</Tabs>
	);
}
