// 前台应用入口，挂载字体、主题、查询客户端、路由与全局提示
//
// Dashboard application entry mounting fonts, theme, query client, router and global toasts

import { QueryClientProvider } from "@tanstack/react-query";
import { lazy, Suspense } from "react";
import ReactDOM from "react-dom/client";
import "@fontsource/inter/latin-400.css";
import "@fontsource/inter/latin-500.css";
import "@fontsource/inter/latin-600.css";
import "@fontsource/inter/latin-700.css";
import "font-logos/assets/font-logos.css";

import App from "./App";
import { ThemeColorManager } from "./components/ThemeColorManager";
import { ThemeProvider } from "./components/ThemeProvider";
import { TooltipProvider } from "./components/ui/tooltip";
import "./i18n";
import "./index.css";
import { queryClient } from "./lib/queryClient";
import { safeLocalStorage } from "./lib/storage";

// 首屏渲染前同步应用已保存的主题，避免浅色/深色闪烁
// Apply the stored theme synchronously before the first render to avoid a light/dark flash
function applyInitialTheme() {
	const root = document.documentElement;
	const stored = safeLocalStorage.getItem("vite-ui-theme");
	const theme =
		stored === "light" || stored === "dark" || stored === "system"
			? stored
			: "system";
	const resolved =
		theme === "system"
			? window.matchMedia("(prefers-color-scheme: dark)").matches
				? "dark"
				: "light"
			: theme;
	root.classList.remove("light", "dark");
	root.classList.add(resolved);
	root.style.colorScheme = resolved;
	root.style.backgroundColor =
		resolved === "dark" ? "hsl(30 15% 8%)" : "hsl(0 0% 98%)";
	document
		.querySelector('meta[name="theme-color"]')
		?.setAttribute(
			"content",
			resolved === "dark" ? "hsl(30 15% 8%)" : "hsl(0 0% 98%)",
		);
}
applyInitialTheme();

const ReactQueryDevtools = import.meta.env.DEV
	? lazy(() =>
			import("@tanstack/react-query-devtools").then((module) => ({
				default: module.ReactQueryDevtools,
			})),
		)
	: null;

const rootElement = document.getElementById("root");
if (!rootElement) {
	throw new Error("Root element not found");
}

ReactDOM.createRoot(rootElement).render(
	<ThemeProvider storageKey="vite-ui-theme">
		<ThemeColorManager />
		<QueryClientProvider client={queryClient}>
			<TooltipProvider>
				<App />
				{ReactQueryDevtools ? (
					<Suspense fallback={null}>
						<ReactQueryDevtools />
					</Suspense>
				) : null}
			</TooltipProvider>
		</QueryClientProvider>
	</ThemeProvider>,
);
