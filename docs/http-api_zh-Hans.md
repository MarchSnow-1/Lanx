# Lanx HTTP API 与自定义前端

[English](http-api_en-US.md) | [简体中文](http-api_zh-Hans.md) | [繁體中文](http-api_zh-Hant.md)

本文档说明 `lanx-server` 的 HTTP API、访问控制模型以及自定义前端挂载方式

## 配置

`lanx-server` 启动时按以下顺序选择配置文件：

1. 命令行 `--config <PATH>`
2. 环境变量 `LANX_CONFIG`
3. 可执行文件同目录的 `server.toml`
4. 平台默认路径（Unix `/etc/lanx/server.toml`，Windows `%ProgramData%\Lanx\server.toml`）

可使用 `lanx-server --init-config [PATH]` 生成最小配置文件，包含随机管理员用户名、Argon2id 口令哈希与默认 SQLite 数据库路径

## 访问模型

`lanx-server` 采用单管理员模型：

- `public_homepage = true` 时，`/api/v1/public/*` 无需登录即可访问，但受公开接口限流保护，且不返回出口 IP、内网网卡 IP 或 MAC 地址等敏感网络字段
- 公开主机接口只返回 `public_note`，私有 `note` 仅在需会话的接口中返回
- `public_homepage = false` 时，公开监控接口返回 `401`，仅保留 `/api/v1/auth/*` 可用
- `/api/v1/agents*` 与 `/api/v1/admin/*` 始终要求有效管理员会话 Cookie

## 登录与会话

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/api/v1/auth/methods` | 返回当前启用的登录认证方式 |
| `POST` | `/api/v1/auth/login` | 一次性校验用户名与口令（Argon2id）及所需的 Passkey、TOTP，受登录限流保护，成功后下发 `HttpOnly` 会话 Cookie |
| `POST` | `/api/v1/auth/login/password` | 分步登录的账密步骤：校验用户名与口令（Argon2id），需要后续因素时返回短期 `login_token` 与 `next`，否则直接下发会话 Cookie |
| `POST` | `/api/v1/auth/login/passkey` | 分步登录的 Passkey 步骤：携带 `login_token`（密码未启用时可省略）与断言，成功后返回下一步或会话 Cookie |
| `POST` | `/api/v1/auth/login/totp` | 分步登录的 TOTP 步骤：携带前一步的 `login_token`（无前置因素时可省略）与 6 位验证码，成功后下发会话 Cookie |
| `POST` | `/api/v1/auth/passkey/start` | 返回登录通行密钥的 WebAuthn 请求选项（challenge、rpId、allowCredentials） |
| `POST` | `/api/v1/auth/logout` | 吊销当前会话并清除 Cookie |
| `GET` | `/api/v1/auth/session` | 返回当前会话状态（`authenticated`） |
| `POST` | `/api/v1/dev/quick-login` | 仅在启用 `dev-quick-login` 编译特性时可用，用于本地开发快速登录 |

需要多个认证方式时，登录按用户名口令、Passkey、TOTP 的顺序分步完成；中间步骤返回 `login_token`，有效期 5 分钟并绑定来源 IP，任一步完成后继续使用该令牌提交下一因素。仅启用一种认证方式时可以调用 `/api/v1/auth/login` 一次完成

未配置管理员凭据时，登录接口返回 `503`

## 上报接入

Agent 通过 `POST /api/v1/agent/report`（或协议文档中的对应路径）携带 `Authorization: Bearer <token>` 上报指标与探测结果，详见 [Agent 协议与服务监控](protocol-agent_zh-Hans.md)

## 公开 API

以下接口在 `public_homepage = true` 时匿名可用，受限流保护：

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/api/v1/public/config` | 站点标题、默认语言、主题、公开开关与前端显示设置（含 `disable_cartoon`、`reduce_motion`） |
| `GET` | `/api/v1/public/agents` | 公开主机列表与最新状态摘要（含 `public_note`，不含私有备注、出口 IP、内网网卡 IP、MAC） |
| `GET` | `/api/v1/public/agents/{id}` | 单台主机公开详情 |
| `GET` | `/api/v1/public/agents/{id}/history` | 主机监控历史曲线 |
| `GET` | `/api/v1/public/agents/{id}/online-history` | 主机在线状态历史 |
| `GET` | `/api/v1/public/agents/{id}/traffic` | 主机流量统计 |
| `GET` | `/api/v1/public/agents/{id}/service-series` | 近 24 小时服务延迟分钟级时序，仅包含对游客可见的主机与生效服务 |
| `GET` | `/api/v1/public/services` | 公开服务探测列表与状态 |

## 需会话的监控 API

以下接口与公开监控接口结构对应，需管理员会话 Cookie，用于私有站点模式或后台读取：

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/api/v1/agents` | 主机列表 |
| `GET` | `/api/v1/agents/{id}/history` | 主机监控历史 |
| `GET` | `/api/v1/agents/{id}/online-history` | 主机在线历史 |
| `GET` | `/api/v1/agents/{id}/traffic` | 主机流量统计 |
| `GET` | `/api/v1/agents/{id}/service-series` | 近 24 小时服务延迟分钟级时序，包含对游客隐藏的主机 |
| `GET` | `/api/v1/services` | 服务探测列表与状态，包含对游客隐藏的主机 |

## 管理 API

所有管理接口均需管理员会话 Cookie：

### 管理员资料

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/api/v1/admin/profile` | 读取当前管理员用户名 |
| `PUT` | `/api/v1/admin/profile` | 更新管理员用户名或密码（校验当前密码后重新计算 Argon2id 哈希） |

### Agent 管理与主机详情

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/api/v1/admin/agents` | 列出所有已配置 Agent |
| `POST` | `/api/v1/admin/agents` | 新增 Agent 并生成初始 token |
| `PUT` | `/api/v1/admin/agents/{id}` | 更新 Agent 名称、私有备注、公开备注、分组、显示顺序、DDNS 绑定等元数据 |
| `DELETE` | `/api/v1/admin/agents/{id}` | 删除 Agent |
| `POST` | `/api/v1/admin/agents/{id}/rotate-token` | 轮换 Agent token |
| `GET` | `/api/v1/admin/agents/{id}/install` | 获取带当前服务端地址与 token 的安装命令 |
| `GET` | `/api/v1/admin/agents/{id}/detail` | 读取主机完整网络详情（出口 IPv4/IPv6、各网卡 IP 与 MAC 地址） |

### 服务器分组

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/api/v1/admin/groups` | 列出服务器分组 |
| `POST` | `/api/v1/admin/groups` | 创建或更新服务器分组 |
| `POST` | `/api/v1/admin/groups/delete` | 删除服务器分组 |

### 服务探测

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/api/v1/admin/services` | 列出服务探测目标 |
| `POST` | `/api/v1/admin/services` | 创建服务探测目标 |
| `PUT` | `/api/v1/admin/services/{id}` | 更新服务探测目标 |
| `DELETE` | `/api/v1/admin/services/{id}` | 删除服务探测目标 |

### DDNS

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/api/v1/admin/ddns` | 列出 DDNS 配置；不返回 `access_secret`、`webhook_url`、`webhook_request_body` 与 `webhook_headers` |
| `GET` | `/api/v1/admin/ddns/providers` | 列出支持的 provider：`webhook`、`cloudflare`、`tencentcloud`、`he` |
| `POST` | `/api/v1/admin/ddns` | 创建或更新 DDNS 配置（携带 `id` 表示更新；更新时写入态凭据留空保留已存值） |
| `POST` | `/api/v1/admin/ddns/batch-delete` | 批量删除 DDNS 配置并解除 agent 绑定 |
| `POST` | `/api/v1/admin/ddns/{id}/delete` | 删除单个 DDNS 配置并解除其 agent 绑定 |

- 后台 worker 每 15 秒扫描一次，读取已启用 DDNS 的 agent 最新上报的出口 IPv4 与 IPv6 地址，按配置开关更新 A 或 AAAA 记录；地址缺失时删除对应记录，HE 以回环地址清空记录；同一期望状态只更新一次，失败后按配置的最大重试次数退避重试
- agent 元数据接口的 `enable_ddns` 与 `ddns_profiles` 字段控制绑定：`ddns_profiles` 为 DDNS 配置标识列表，更新时按顺序去重并校验配置存在
- DDNS 配置会校验名称、provider、规范化后的 IDN 域名、1 到 10 的重试次数以及所选 provider 必需的凭据；webhook 地址沿用通知 webhook 的 HTTP(S) 校验与超时策略，模板支持 `#ip#`、`#domain#`、`#type#`、`#record#`、`#access_id#` 与 `#access_secret#` 占位符
- 通过网卡获取地址时，`ipv4_match` 与 `ipv6_match` 选择可用地址：为空取第一个可用地址，`@1`、`@2`、`@3` 等取第 N 个可用地址，其他值作为正则表达式匹配地址；序号超出范围或正则没有匹配时回落到第一个可用地址，`@0` 视为无地址，保存时拒绝无法编译的正则表达式

### 站点设置

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/api/v1/admin/settings` | 读取站点与前端运行时设置 |
| `PUT` | `/api/v1/admin/settings` | 更新站点设置（含 `site_title`、`default_locale`、`public_homepage`、`disable_cartoon`、`reduce_motion` 等） |

### 通知与告警

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/api/v1/admin/notifications/channels` | 列出通知渠道（支持 Bark、Custom Webhook） |
| `POST` | `/api/v1/admin/notifications/channels` | 创建通知渠道 |
| `PUT` | `/api/v1/admin/notifications/channels/{id}` | 更新通知渠道 |
| `DELETE` | `/api/v1/admin/notifications/channels/{id}` | 删除通知渠道 |
| `POST` | `/api/v1/admin/notifications/channels/{id}/test` | 发送测试通知 |
| `GET` | `/api/v1/admin/notifications/groups` | 列出通知分组 |
| `POST` | `/api/v1/admin/notifications/groups` | 创建通知分组 |
| `PUT` | `/api/v1/admin/notifications/groups/{id}` | 更新通知分组 |
| `DELETE` | `/api/v1/admin/notifications/groups/{id}` | 删除通知分组 |
| `GET` | `/api/v1/admin/notifications/rules` | 列出告警规则 |
| `POST` | `/api/v1/admin/notifications/rules` | 创建告警规则 |
| `PUT` | `/api/v1/admin/notifications/rules/{id}` | 更新告警规则（含单条件与 `AND`/`OR` 组合共 10 种规则类型及启停状态） |
| `DELETE` | `/api/v1/admin/notifications/rules/{id}` | 删除告警规则 |

## 自定义前端

`lanx-server` 支持通过配置指定自定义静态前端目录，或使用内置编译产物：

- 将构建后的静态资源放入配置指定的目录即可覆盖默认前端
- 前端所有数据请求均通过同源 `/api/v1/*` 完成，部署在反向代理后时需透传 `Host` 与 `X-Forwarded-Proto`
