// 单击直接切换亮色与暗色主题，未保存手动选择时跟随系统偏好
//
// Single-click theme toggle switching between light and dark, following system preference when no manual choice is saved

import { Moon, Sun } from "lucide-react";
import type { MouseEvent } from "react";
import { useTheme } from "@/components/ThemeProvider";
import { Button } from "@/components/ui/button";
import { useRuntimeConfig } from "@/lib/runtime-config";
import { runThemeTransition } from "@/lib/theme-transition";
import { useTranslations } from "@/lib/use-translations";

export function ModeToggle() {
	const { setTheme, theme } = useTheme();
	const config = useRuntimeConfig();
	const tCommon = useTranslations("Common");

	const handleToggle = (event: MouseEvent<HTMLButtonElement>) => {
		const isDark =
			theme === "dark" ||
			(theme === "system" &&
				typeof window !== "undefined" &&
				window.matchMedia("(prefers-color-scheme: dark)").matches);
		const nextTheme = isDark ? "light" : "dark";
		runThemeTransition(
			event.currentTarget,
			config.reduce_motion,
			nextTheme,
			() => {
				setTheme(nextTheme);
			},
		);
	};

	return (
		<Button
			variant="outline"
			size="sm"
			onClick={handleToggle}
			className="cursor-pointer rounded-full bg-white px-[9px] hover:bg-accent/50 dark:bg-black dark:hover:bg-accent/50"
			title={tCommon("toggleTheme")}
			aria-label={tCommon("toggleTheme")}
		>
			<Sun className="h-4 w-4 rotate-0 scale-100 transition-all dark:-rotate-90 dark:scale-0" />
			<Moon className="absolute h-4 w-4 rotate-90 scale-0 transition-all dark:rotate-0 dark:scale-100" />
			<span className="sr-only">{tCommon("toggleTheme")}</span>
		</Button>
	);
}
