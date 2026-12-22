// 管理后台主题切换按钮：移植自 nezhahq/admin-frontend 的 mode-toggle，下拉项使用相同主题键
// Admin theme toggle: ported from nezhahq/admin-frontend mode-toggle, with the same theme keys for dropdown items

import { Moon, Sun } from "lucide-react";
import type { MouseEvent } from "react";
import { useTheme } from "@/admin/components/theme-provider";
import { Button } from "@/admin/components/ui/button";
import { useAdminSettings } from "@/admin/hooks/useSettings";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import { runThemeTransition } from "@/lib/theme-transition";

export function ModeToggle() {
	const { t } = useAdminTranslation();
	const { setTheme, theme } = useTheme();
	const { settings } = useAdminSettings();

	const handleToggle = (event: MouseEvent<HTMLButtonElement>) => {
		const isDark =
			theme === "dark" ||
			(theme === "system" &&
				typeof window !== "undefined" &&
				window.matchMedia("(prefers-color-scheme: dark)").matches);
		const nextTheme = isDark ? "light" : "dark";
		runThemeTransition(
			event.currentTarget,
			settings.reduce_motion,
			nextTheme,
			() => {
				setTheme(nextTheme);
			},
		);
	};

	return (
		<Button
			variant="outline"
			className="h-9 w-9 cursor-pointer rounded-full bg-white hover:bg-accent/50 focus-visible:ring-0 dark:bg-black dark:hover:bg-accent/50"
			size="icon"
			onClick={handleToggle}
			title={t("Admin.ToggleTheme")}
			aria-label={t("Admin.ToggleTheme")}
		>
			<Sun className="h-4 w-4 rotate-0 scale-100 transition-all dark:-rotate-90 dark:scale-0" />
			<Moon className="absolute h-4 w-4 rotate-90 scale-0 transition-all dark:rotate-0 dark:scale-100" />
			<span className="sr-only">{t("Admin.ToggleTheme")}</span>
		</Button>
	);
}
