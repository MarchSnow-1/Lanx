// Lanx 前台主题色管理组件，根据运行时配置同步浏览器主题色
//
// Lanx dashboard theme color manager syncing browser theme color with runtime settings

"use client";

import { useEffect } from "react";
import { useTheme } from "@/components/ThemeProvider";

export function ThemeColorManager() {
	const { theme } = useTheme();

	useEffect(() => {
		const updateThemeColor = () => {
			const currentTheme =
				theme === "system"
					? window.matchMedia("(prefers-color-scheme: dark)").matches
						? "dark"
						: "light"
					: theme;
			const meta = document.querySelector('meta[name="theme-color"]');

			if (!meta) {
				const newMeta = document.createElement("meta");
				newMeta.name = "theme-color";
				document.head.appendChild(newMeta);
			}

			// 三元表达式分别选择深色与浅色模式的背景色
			// The ternary picks the background color for dark and light modes
			const themeColor =
				currentTheme === "dark" ? "hsl(30 15% 8%)" : "hsl(0 0% 98%)";

			document
				.querySelector('meta[name="theme-color"]')
				?.setAttribute("content", themeColor);
		};

		// 挂载时与主题切换时更新
		// Update on mount and theme change
		updateThemeColor();

		// 监听系统主题变化
		// Listen for system theme changes
		const mediaQuery = window.matchMedia("(prefers-color-scheme: dark)");
		mediaQuery.addEventListener("change", updateThemeColor);

		return () => mediaQuery.removeEventListener("change", updateThemeColor);
	}, [theme]);

	return null;
}
