[English](NOTICE.md) | [简体中文](NOTICE_zh-Hans.md)

# 说明

## 上游

本目录的前端界面二次开发自 **hamster1963/nezha-dash** 与 **hamster1963/nezha-dash-v2**，包含其页面、布局等内容，依据 Apache License 2.0 使用

本项目使用 Apache License 2.0 许可证，与上游项目一致，上游项目相关版权为 hamster1963 及 nezha-dash 项目的贡献者所有

`/admin` 控制台的布局、导航、表格与对话框参考官方 Nezha 管理端 [nezhahq/admin-frontend](https://github.com/nezhahq/admin-frontend)，其许可证为 WTFPL

管理端位于 `src/admin/`，使用自身组件与样式并接入 Lanx 管理 API

概览插画（`public/blog-man.webp`）以及静态世界地图数据与国家中心坐标表（`src/lib/geo/`）来自 hamster1963/nezha-dash 并沿用其许可证

Inter 字体通过 `@fontsource/inter` 自托管，许可证为 SIL Open Font License 1.1

`font-logos` 使用 Unlicense

`flag-icons`、`country-flag-icons` 与 `i18n-iso-countries` 使用 MIT

`d3-geo` 使用 ISC

## 修改说明

- **数据层**：前端直接调用 Lanx HTTP API，公开视图读取 `GET /api/v1/public/config`、`GET /api/v1/public/agents`、`GET /api/v1/public/agents/{id}`，以及对应的公开历史、在线历史、流量接口与 `GET /api/v1/public/services`<br>登录后的视图使用私有 agent 与管理接口，包括 `GET /api/v1/agents`、私有历史、在线历史与流量接口，以及管理端 agent 路由
- **页头与页脚**：页头使用站点设置中的内容；页脚替换为本仓库链接与 Lanx 版本号
- **语言**：筛选并重写部分多语言文件
- **依赖**：前台使用 React Router、TanStack Query、Recharts、Radix UI、cmdk、Tailwind CSS、lucide-react、Heroicons、`d3-geo`、`country-flag-icons`、`flag-icons`、`font-logos` 与 `i18n-iso-countries`

## 保留的第三方组件

`src/components/ui` 下的 shadcn/ui 组件、Radix UI、Recharts、lucide-react、Heroicons、cmdk、Tailwind CSS、clsx、tailwind-merge 与 class-variance-authority 保留各自许可证
