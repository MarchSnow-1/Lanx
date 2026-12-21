# Web 界面与管理后台

[English](ui_en-US.md) | [简体中文](ui_zh-Hans.md) | [繁體中文](ui_zh-Hant.md)

本文档说明 Lanx Web 前端与管理后台的路由结构、交互行为与隐私边界

## 1. 前台路由与布局

| 路由 | 页面 | 说明 |
| --- | --- | --- |
| `/` | 首页概览 | 主机列表、状态卡片、分组筛选与实时指标 |
| `/server/:id` | 主机详情 | 单台主机的 CPU、内存、磁盘、网络历史与进程/在线状态 |
| `/network` | 网络与服务探测 | 服务探测状态与延迟视图 |
| `/login` | 登录页 | 单管理员登录入口 |

- 顶栏显示 `Lanx` 品牌标识；页脚显示 `Lanx v<version> - GitHub`
- 语言默认跟随浏览器并在本地持久化，站点设置中的默认语言仅在访客未手动选择时生效
- 主题切换支持直接点击触发圆形扩散动画；开启 `reduce_motion` 后切换为即时生效
- 已登录管理员在顶栏可直接通过用户图标进入 `/admin`，或点击 `LogOut` 退出登录
- 流量与实时速率统计自动过滤虚拟网卡与回环接口，并标注自开机以来的累计上传/下载量

## 2. 管理后台路由

所有 `/admin/*` 路由均受登录守卫保护，未登录时自动跳转 `/login`：

| 路由 | 页面 | 说明 |
| --- | --- | --- |
| `/admin` | 服务器管理 | Agent 列表、新增/删除、token 轮换、安装命令、主机详情弹窗（支持一键复制出口 IP、网卡 IP 与 MAC）以及服务器编辑弹窗中的 DDNS 配置绑定 |
| `/admin/service` | 服务探测 | HTTP/HTTPS/TCP/ICMP 探测目标配置 |
| `/admin/notification` | 通知与告警 | Bark / Custom Webhook 渠道配置、通知分组、可视化 `AND`/`OR` 告警规则构建器与表格级启停开关 |
| `/admin/ddns` | DDNS | DDNS 配置列表、新增/编辑、删除与批量删除，按 provider 填写凭据与 webhook 字段、域名、IPv4/IPv6 开关与最大重试次数 |
| `/admin/server-group` | 服务器分组 | 分组管理与主机归属 |
| `/admin/profile` | 管理员资料 | 修改当前管理员用户名与密码 |
| `/admin/settings` | 站点设置 | 站点标题、默认语言、公开开关、`disable_cartoon`、`reduce_motion` 等 |
| `/admin/settings/frontends` | 前端管理 | 自定义前端目录配置 |
| `/admin/settings/backup` | 备份 | 占位页面 |
| `/admin/settings/database` | 数据库 | 占位页面 |

- 采用单管理员模型，不提供多用户、定时任务、NAT、WAF、API Token 与 OAuth 相关页面
- 主机详情弹窗与管理面板支持对称宽度调整

## 3. 隐私与安全边界

- 公开接口（`/api/v1/public/*`）与未登录前台不返回也不展示出口 IP、内网网卡 IP 与 MAC 地址；未登录机器详情页只展示公开备注（标签为“备注”），登录后分别展示私有备注与公开备注，空备注以 `-` 表示
- 完整网络详情仅在管理员登录后通过 `/api/v1/admin/agents/{id}/detail` 获取并在后台「主机详情」弹窗中展示
- DDNS 管理接口不返回写入态凭据（`access_secret`、`webhook_url`、`webhook_request_body`、`webhook_headers`），编辑时这些字段留空保留已存值
