[English](README.md) | [简体中文](README_zh-Hans.md)

# Lanx Web 前端

Lanx 的内置 Web 界面。前台沿用 [NezhaDash](https://github.com/hamster1963/nezha-dash) v3.1.14 的布局与组件，`/admin` 管理后台沿用官方 [admin-frontend](https://github.com/nezhahq/admin-frontend) v2.12.0 的布局；两者接入的是 Lanx API、访问规则与会话处理，而不是 Nezha API 或鉴权。完整页面、占位页与隐私矩阵见 [Web 界面与管理后台](../docs/ui_zh-Hans.md)。生产产物（`index.html` 与 `assets/*`）由构建生成，不随仓库提交；`crates/lanx-server` 在编译期通过 rust-embed 将其嵌入可执行文件。归属、保留的第三方许可证与改动清单见 [NOTICE_zh-Hans.md](NOTICE_zh-Hans.md)，Apache License 2.0 全文见 [LICENSE](LICENSE)，管理后台许可证见 [src/admin/LICENSE.admin-frontend](src/admin/LICENSE.admin-frontend)

## 环境要求

- Node.js 22 或更高版本
- pnpm 11 或更高版本
- `pnpm install` 需要访问 npm 源（支持 `HTTP_PROXY`、`HTTPS_PROXY` 环境变量）

## 常用命令

| 命令 | 作用 |
| --- | --- |
| `pnpm install` | 按 lockfile 安装依赖 |
| `pnpm dev` | Vite 开发服务器，`/api/v1/` 代理到 `http://127.0.0.1:8080`（可用 `LANX_DEV_API` 覆盖） |
| `pnpm typecheck` | 运行 `tsc -b` |
| `pnpm test` | 运行 Vitest（jsdom + Lanx 测试夹具） |
| `pnpm test:watch` | 以监听模式运行 Vitest |
| `pnpm test:coverage` | 运行 Vitest 并生成 V8 覆盖率报告 |
| `pnpm check` | 运行 Biome 检查（格式、lint 与 import 排序） |
| `pnpm check:fix` | 应用 Biome 修复，包括不安全修复 |
| `pnpm lint` / `pnpm lint:fix` | 运行 Biome lint，可选应用修复 |
| `pnpm format` | 用 Biome 格式化 |
| `pnpm build` | 先类型检查，再构建生产产物到 `dist/` |
| `pnpm build:ci` | CI 构建入口，供根构建调用，依次执行 `check`、`test`、`build` |
| `pnpm verify` | 依次运行 `check`、`test`、`build` |
| `pnpm preview` | 本地预览已构建的 `dist/` |

### CI 与根构建顺序

`dist/` 已被 `.gitignore` 忽略，按需构建。根便捷脚本 `npm run build:web` 等价于：

1. `pnpm --dir web install --frozen-lockfile`
2. `pnpm --dir web run build:ci`（Biome 检查、Vitest 测试、类型检查与生产构建，输出到 `web/dist`）

由于 rust-embed 在编译期读取 `web/dist/`，编译 `crates/lanx-server` 之前需要先执行上述步骤（或 `pnpm --dir web build`）。全新检出的仓库在完成这一步之前没有 `web/dist/`

## 路由与访问

- `/` 显示概览卡片、主机列表与按需加载的区域地图；`/server/:agentId` 显示详情标签；`/network` 显示服务监控；`/login` 是共享登录页；其他非管理路径显示未找到页面
- 访客可以使用前台路由。匿名会话下数据提供者读取公开 API；已认证会话下读取需会话的监控 API；服务监控始终调用 `GET /api/v1/public/services`
- `/admin/*` 位于登录守卫之后并按需加载。匿名访问跳到 `/login?next=<编码后的当前位置>`，`/admin/login` 跳转到 `/login?next=%2Fadmin`，未知管理路径跳转到 `/admin`。该守卫只是浏览器侧控制；每个受保护 API 都会在服务端检查会话
- `public_homepage = false` 时公开端点返回 401，前台数据路径转入登录页；服务监控组件读取公开端点，因此在两种状态下都没有数据。登录后私有监控仍可用
- 管理后台当前有五个由后端数据支撑的页面：`/admin` 管理主机与凭据（含 token 获取与安装脚本），`/admin/service` 管理带分组/agent 覆盖的服务目标，`/admin/settings` 管理站点设置，`/admin/server-group` 管理 agent 分组，`/admin/profile` 管理管理员用户名与口令。17 条上游占位路由与自定义代码字段位置见 [Web 界面与管理后台](../docs/ui_zh-Hans.md)。服务监控与区域地图使用真实数据

## 目录结构

- `index.html`：应用入口，无内联脚本，只引用打包入口与 `/lanx.svg`
- `src/main.tsx`：首屏主题应用、React 根节点与全局 Provider
- `src/App.tsx`：会话检查、按需加载的管理守卫与路由（`/`、`/network`、`/server/:agentId`、`/login`、`/admin/*`）
- `src/pages/`：`HomePage`、`LoginPage`、`NetworkPage`、`NotFoundPage`、`ServerDetailPage`
- `src/components/`：外壳、顶栏、页脚、账户菜单、主机卡片、服务监控、在线历史、主题与语言控件，以及 shadcn/ui 基础组件
- `src/app/`：前台 Provider、概览与详情组件、交互地图，以及图表和表格构建模块
- `src/features/server-detail/`：流量面板
- `src/admin/`：管理应用、外壳、页面（`ServerPage`、`ServicePage`、`SettingsPage`、`ServerGroupPage`、`ProfilePage`、`UnimplementedPage`）、API 辅助（含安装、资料与分组客户端）、地区与安装命令辅助、组件、资源、许可证与三套管理语言资源
- `src/hooks/`：在线历史、按日流量与公开服务的数据 Hook
- `src/lib/`：`lanx-api.ts`（端点与返回结构校验）、`runtime-config.ts`、`server-view.ts`、`env-entry.ts`、`geo/` 等共享辅助
- `src/locales/{zh-Hans,zh-Hant,en-US}/` 与 `src/admin/locales/{zh-Hans,zh-Hant,en-US}/`：前台与管理消息资源
- `src/test/`：Vitest 用例、Lanx 夹具与 fetch mock
- `public/`：`lanx.svg`、概览插图与本地提供的资源
- `pnpm-workspace.yaml`：pnpm 11 的 overrides 配置

## API 对接

界面使用 [HTTP API 与自定义前端](../docs/http-api_zh-Hans.md) 记录的 Lanx HTTP API。页面与数据来源摘要：

| 用途 | 请求 | 说明 |
| --- | --- | --- |
| 会话 | `GET /api/v1/auth/session` | 启动时调用；返回值决定已登录或匿名数据来源 |
| 登录 / 退出 | `POST /api/v1/auth/login`、`POST /api/v1/auth/logout` | 同源 Cookie 会话；登录表单每次请求后清空临时字段 |
| 前台数据 | `GET /api/v1/public/agents` 或 `GET /api/v1/agents` | 按会话选择；访客在详情页还会读取 `GET /api/v1/public/agents/{id}`。轮询间隔来自 `fetch_interval_ms`（1 到 60 秒） |
| 历史、在线历史、流量 | 公开或私有的 `/agents/{id}/history`、`/online-history`、`/traffic` | 按会话选择；历史每 5 秒轮询，流量使用 7 或 30 个 UTC 日并补齐区间内每一天 |
| 服务监控 | `GET /api/v1/public/services` | 始终公开；响应与卡片均不含探测目标，并按当前目标覆盖范围聚合结果 |
| 公开配置 | `GET /api/v1/public/config` | 用允许的设置覆盖构建期默认值 |
| 管理主机 | `GET /api/v1/admin/agents`、创建、轮换、删除、元数据与 `GET .../install` 路由 | 需要会话；token 可通过安装端点获取，包括配置文件来源的 agent；安装弹窗生成 Linux/macOS/Windows 一键脚本与 `agent.toml` |
| 管理资料与分组 | `GET/POST /api/v1/admin/profile`、`GET/POST /api/v1/admin/groups`、`POST /api/v1/admin/groups/delete` | 需要会话；资料修改与分组成员通过 JSON POST 更新对应数据库状态 |
| 管理服务与设置 | `/api/v1/admin/services` 与 `/api/v1/admin/settings` | 需要会话；服务目标包含 `groups` 与 `agents` 覆盖范围（两者都为空表示全部 agent）；创建、更新、删除与设置写入均为 JSON POST |

错误处理：非 2xx 响应使用 `{ "ok": false, "error": "<example-error-code>" }`；网络失败映射为 `network_error`。私有查询返回 401 时会清空查询缓存并转到 `/login?next=<当前位置>`；前台公开数据路径返回 401 时也会转到登录页。请求均使用 `credentials: "same-origin"` 与 `cache: "no-store"`

## 运行时设置与语言

- 前台先使用构建期 `VITE_*` 默认值，再应用 `GET /api/v1/public/config` 返回的已存储值；允许的键与校验规则见[设置表](../docs/http-api_zh-Hans.md#设置)
- `font_family` 与 `theme_color` 为空字符串时清除自定义值，并把相关文档设置恢复到界面默认。`links` 地址必须是 http(s)；`logo_url` 可以为空、首段只有一个 `/` 的站内路径（不得以 `//` 开头），或 http(s) URL
- 其他结构化设置控制站点标题、描述、默认语言、轮询间隔，以及界面文档中列出的显示开关。不接受自定义 HTML、CSS 或 JavaScript，也不接受 CSP 放宽键
- 支持 `zh-Hans`、`zh-Hant` 与 `en-US`。浏览器已保存的语言选择优先，否则使用配置的默认语言；旧版存储代码在启动时映射，选中语言会反映到文档语言属性
- 详情页 Network 标签中的 IP 信息槽显示居中的不可用提示，不发起第三方查询。服务监控区域与区域地图使用真实 Lanx 数据；`/network` 不绘制跨主机延迟图表
- 地区显示名称：API 的 `region` 值保持原始代码；地图提示框与详情页地区字段在 `en-US` 下将 CN/TW/HK/MO 显示为 “China Mainland”“Taiwan, China”“Hong Kong, China”“Macao, China”，在 `zh-Hans`/`zh-Hant` 下使用对应名称，其他代码使用标准英文国家名、地图数据名称（如有）或原始代码。管理后台表格对这四个代码应用相同的特殊名称

## 安全约束

- `index.html` 不含内联脚本；首屏主题在打包后的 `src/main.tsx` 中同步应用
- 项目自身源码不使用 `dangerouslySetInnerHTML`、`innerHTML`、`eval` 与 `new Function`；图表主题样式以文本节点渲染。react-dom、Recharts、Radix UI 等第三方打包产物保留其自身 DOM 行为与许可证
- 运行时视觉资源（字体、图标、旗帜与地图几何）已打包；界面不加载第三方字体、图标 CDN、地图瓦片或遥测。已配置的站点链接与页脚仓库链接只是普通导航链接；不可用的 IP 信息槽不发起外部查询
- 不使用 WebSocket，也不请求 Nezha 专用端点。浏览器会话使用服务端下发的 `HttpOnly` Cookie。管理员用户名与口令只保存在临时组件状态中；展示的 agent token 只存在于对话框状态，不写入浏览器存储，但仍可通过受会话保护的安装端点获取
- agent 提供的文本按 React 文本渲染。服务端默认 CSP 只允许同源脚本且不允许内联脚本；带样式的界面会使用内联样式，因此不可信值不得进入样式属性。管理设置 API 只接受结构化值，不提供自定义代码或 CSP 放宽；运营方只能通过服务端级 `web_csp` 设置修改 CSP
- 管理后台通过已记录的 API 管理主机、凭据、token 获取、分组、管理员资料、带覆盖范围的服务目标与站点设置，不提供远程 shell、命令执行、服务重启或文件传输操作。目标格式校验会拒绝畸形值，但仍允许私网或回环目标，这属于运营方责任。修改资料口令不会使已有会话失效
- `public_homepage` 由服务端执行。关闭后公开 API 返回 401，前台数据路径转到登录页；读取公开端点的服务监控组件此时没有数据

## 许可证与归属

本目录遵循 Apache License 2.0。前台界面改编自 hamster1963/nezha-dash v3.1.14（Apache License 2.0）；`/admin` 管理后台的布局、导航、表格与对话框参考官方 Nezha 管理前端（`nezhahq/admin-frontend`）v2.12.0（WTFPL），并按 Lanx API 适配。归属与改动清单见 [NOTICE_zh-Hans.md](NOTICE_zh-Hans.md)，Apache-2.0 全文见 [LICENSE](LICENSE)，管理后台许可证见 [src/admin/LICENSE.admin-frontend](src/admin/LICENSE.admin-frontend)。第三方组件保留各自许可证
