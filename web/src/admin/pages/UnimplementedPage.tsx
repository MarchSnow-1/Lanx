// 未实现页面占位：保留路由与页面标题/设置导航，数据区显示居中提示
// Placeholder for unimplemented pages: keep the route, title and settings navigation, replacing the data area with a centered tip

import { CenteredTip } from "@/admin/components/centered-tip";
import { SettingsTab } from "@/admin/components/settings-tab";
import { Card, CardContent } from "@/admin/components/ui/card";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";

export type UnimplementedVariant = "list" | "settings" | "transfer" | "mcp";

export default function UnimplementedPage({
	title,
	variant = "list",
	hideTitle = false,
}: {
	title: string;
	variant?: UnimplementedVariant;
	hideTitle?: boolean;
}) {
	const { t } = useAdminTranslation();
	const tip = (
		<CenteredTip
			testId="admin-unimplemented-tip"
			title={t("Admin.NotProvided")}
		/>
	);

	if (variant === "settings") {
		return (
			<div className="px-3" data-testid="admin-unimplemented-page">
				<SettingsTab className="mt-6 mb-4 w-full" />
				<div className="mt-4">{tip}</div>
			</div>
		);
	}

	if (variant === "mcp") {
		return (
			<div
				className="mx-auto max-w-2xl px-3 py-8"
				data-testid="admin-unimplemented-page"
			>
				<Card>
					<CardContent className="space-y-6 pt-6">
						<h1 className="text-xl font-semibold">{title}</h1>
						<div className="flex min-h-[30vh] items-center justify-center">
							{tip}
						</div>
					</CardContent>
				</Card>
			</div>
		);
	}

	if (variant === "transfer") {
		return (
			<div className="px-3" data-testid="admin-unimplemented-page">
				<h1 className="mt-6 text-2xl font-semibold">{title}</h1>
				<div className="flex min-h-[50vh] items-center justify-center">
					{tip}
				</div>
			</div>
		);
	}

	return (
		<div className="px-3" data-testid="admin-unimplemented-page">
			{!hideTitle && (
				<div className="flex flex-col sm:flex-row sm:items-center justify-between w-full gap-3 mt-6 mb-4">
					<h1 className="text-3xl font-bold tracking-tight">{title}</h1>
				</div>
			)}
			<div className="mt-6 flex items-center justify-center">{tip}</div>
		</div>
	);
}
