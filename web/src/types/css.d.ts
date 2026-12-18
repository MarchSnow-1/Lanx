// Vite 样式模块类型声明，支持样式文件导入
//
// Vite style module type declaration supporting style file imports

declare module "*.css" {
	const css: { [key: string]: string };
	export default css;
}
