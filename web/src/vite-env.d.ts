// 引入 Vite 客户端类型，供 import.meta.env 与环境变量相关类型使用
// Pull in Vite client types for import.meta.env and environment-related types
/// <reference types="vite/client" />

declare const __LANX_VERSION__: string;

interface Window {
	// 管理端读取的外部动效开关
	// External animation toggle read by the admin app
	DisableAnimatedMan?: boolean;
}
