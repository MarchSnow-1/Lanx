// Vite 构建与 Vitest 配置，声明 React 插件、路径别名、开发代理、兼容目标、产物分包与测试环境
//
// Vite build and Vitest configuration for the React plugin, path aliases, dev proxy, compatibility targets, chunking and test environment

import path from "node:path";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";
import packageJson from "./package.json";

// Node ≥25 默认启用实验性 webstorage，其全局 localStorage 在无有效存储文件时会遮蔽 jsdom 注入的同名全局（localStorage.clear 变为非函数）；测试 worker 进程统一禁用，保证 jsdom 的 storage 生效
// Node ≥25 enables experimental webstorage by default; its global localStorage shadows the jsdom-injected global when no valid storage file exists (localStorage.clear becomes a non-function), so test worker processes disable it to keep jsdom storage working
process.env.NODE_OPTIONS = [
	process.env.NODE_OPTIONS,
	"--no-experimental-webstorage",
]
	.filter(Boolean)
	.join(" ");

// 开发服务器只代理 Lanx 后端 API；目标地址可用 LANX_DEV_API 覆盖
// Dev server only proxies the Lanx backend API; override the target with LANX_DEV_API
const devApiTarget = process.env.LANX_DEV_API ?? "http://127.0.0.1:8080";

const getVendorChunkName = (moduleId: string) => {
	const normalizedId = moduleId.replace(/\\/g, "/");

	if (!normalizedId.includes("/node_modules/")) {
		return null;
	}

	const packagePath = normalizedId.split("/node_modules/").pop();
	if (!packagePath) {
		return null;
	}

	const packageName = packagePath.split("/")[0];
	return packageName || null;
};

// Vite 配置文档见以下链接
// Vite configuration reference: https://vite.dev/config/
export default defineConfig({
	base: "/",
	define: {
		__LANX_VERSION__: JSON.stringify(packageJson.version),
	},
	plugins: [react()],
	resolve: {
		alias: {
			"@": path.resolve(__dirname, "./src"),
		},
	},
	server: {
		proxy: {
			"/api/v1/": {
				target: devApiTarget,
				changeOrigin: false,
			},
		},
		headers: {
			"Cache-Control": "no-store",
			Pragma: "no-cache",
		},
	},
	test: {
		environment: "jsdom",
		environmentOptions: {
			jsdom: {
				url: "https://localhost/",
			},
		},
		globals: true,
		setupFiles: ["./src/test/setup.ts"],
		css: true,
		include: ["src/test/**/*.{test,spec}.{ts,tsx}"],
		coverage: {
			provider: "v8",
			reporter: ["text", "html", "lcov"],
			reportsDirectory: "./coverage",
			thresholds: {
				statements: 86,
				branches: 74,
				functions: 86,
				lines: 86,
			},
			include: ["src/**/*.{ts,tsx}"],
			exclude: [
				"src/**/*.test.{ts,tsx}",
				"src/**/*.spec.{ts,tsx}",
				"src/test/**",
				"src/types/**",
				"src/main.tsx",
				"src/i18n.ts",
				"src/vite-env.d.ts",
			],
		},
	},
	build: {
		// 显式面向旧版 Safari（iOS 15/16）：Vite 默认的 widely-available browsers 目标只覆盖最近两个 Safari 大版本，否则会输出在旧版 WebKit 引擎上崩溃的语法（加载时白屏）
		// Target older Safari versions (iOS 15/16) explicitly, since Vite's default "widely-available browsers" target only covers the latest two major Safari releases and would otherwise emit syntax that crashes on older WebKit engines (white screen on load)
		target: ["es2020", "safari15"],
		cssTarget: ["safari15"],
		rolldownOptions: {
			output: {
				entryFileNames: `assets/[name].[hash].js`,
				chunkFileNames: `assets/[name].[hash].js`,
				assetFileNames: `assets/[name].[hash].[ext]`,
				codeSplitting: {
					groups: [
						{
							name: getVendorChunkName,
							test: /[\\/]node_modules[\\/]/,
						},
					],
				},
			},
		},
		chunkSizeWarningLimit: 1500,
	},
});
