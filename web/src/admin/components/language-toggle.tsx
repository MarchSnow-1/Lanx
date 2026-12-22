// 管理后台语言切换按钮：在头部提供 zh-Hans、zh-Hant、en-US、ja-JP 切换并写入共享 language 存储键
// Admin language toggle: provides zh-Hans, zh-Hant, en-US, and ja-JP switching in the header and persists to the shared language key

import { Languages } from "lucide-react";
import { Button } from "@/admin/components/ui/button";
import {
	DropdownMenu,
	DropdownMenuContent,
	DropdownMenuItem,
	DropdownMenuTrigger,
} from "@/admin/components/ui/dropdown-menu";
import { type AdminLanguage, applyAdminLanguage } from "@/admin/lib/i18n";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";

const LANGUAGE_OPTIONS: ReadonlyArray<{
	code: AdminLanguage;
	label: string;
}> = [
	{ code: "zh-Hans", label: "简体中文" },
	{ code: "zh-Hant", label: "繁體中文" },
	{ code: "en-US", label: "English" },
	{ code: "ja-JP", label: "日本語" },
];

export function LanguageToggle() {
	const { t, i18n } = useAdminTranslation();

	return (
		<DropdownMenu>
			<DropdownMenuTrigger asChild>
				<Button
					variant="outline"
					className="h-9 w-9 cursor-pointer rounded-full bg-white hover:bg-accent/50 focus-visible:ring-0 dark:bg-black dark:hover:bg-accent/50"
					size="icon"
					aria-label={t("Admin.ToggleLanguage")}
				>
					<Languages className="h-4 w-4" />
					<span className="sr-only">{t("Admin.ToggleLanguage")}</span>
				</Button>
			</DropdownMenuTrigger>
			<DropdownMenuContent align="end">
				{LANGUAGE_OPTIONS.map((option) => (
					<DropdownMenuItem
						key={option.code}
						onClick={() => applyAdminLanguage(option.code, true)}
						className={
							i18n.language === option.code ? "font-semibold" : undefined
						}
					>
						{option.label}
					</DropdownMenuItem>
				))}
			</DropdownMenuContent>
		</DropdownMenu>
	);
}
