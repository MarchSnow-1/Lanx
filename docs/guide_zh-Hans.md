# Lanx 使用说明

[English](guide_en-US.md) | [简体中文](guide_zh-Hans.md) | [繁體中文](guide_zh-Hant.md)

## 1. 快速部署

### 安装 Server

Linux / macOS：

```sh
curl -fsSL https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.sh | sudo sh -s -- server
```

Windows（PowerShell）：

```powershell
$env:LANX_ROLE = 'server'; irm https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.ps1 -UseBasicParsing | iex
```

首次安装会自动运行 `lanx-server --init-config` 并打印一次随机管理员用户名与密码
请在登录后立即前往 `/admin/profile` 修改密码并启用 Passkey / TOTP 以提高安全性

### 添加并安装 Agent

1. 登录后台，点击创建 Agent
2. 在被控端执行后台复制的安装命令，或手动运行如下指令(对应配置项需自行替换为生成的内容)：

```sh
curl -fsSL https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.sh | \
  sudo sh -s -- agent \
  --server https://example.com:9529 \
  --agent-id example-agent-01 \
  --token '<example-token>'
```

连接非回环的明文 `http://` / `ws://` / `tcp://` 时需额外加入 `--allow-insecure` 以允许非安全连接

### 常用管理命令（Linux / macOS）

安装脚本会自动识别 `systemd`、`OpenRC`、`runit`、`SysVinit` 并安装 `/usr/local/bin/lanx`：

```sh
lanx status
lanx start | stop | restart
lanx logs server   # 或 agent
lanx update        # 保留配置与数据库并重启
lanx uninstall     # 加 --purge 一并删除配置、数据、日志与 lanx
```

## 2. 监听地址、TLS 与反向代理

默认初始化配置仅监听本机回环：

- `web_listen`：`127.0.0.1:9528`（WebUI、HTTP/WS 上报与管理 API）
- `http_listen` / `ws_listen` / `tcp_listen`：后台可单独配置；留空表示关闭对应额外监听
- `web_tls_cert` 与 `web_tls_key`：必须同时填写或同时留空，可在后台修改后重启进程生效

> 修改 `web_listen` 或 `web_tls_*` 后需重启 `lanx-server` 生效；额外上报监听（HTTP / WS / TCP）在后台保存后按新地址热重载

Nginx 反向代理示例（WebUI + WebSocket）：

```nginx
server {
    listen 443 ssl http2;
    server_name example.com;

    ssl_certificate     /etc/ssl/example.com/fullchain.pem;
    ssl_certificate_key /etc/ssl/example.com/privkey.pem;

    location / {
        proxy_pass http://127.0.0.1:9528;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection "upgrade";
    }
}
```

## 3. 手动配置时的 Agent 常用配置

默认配置路径：Unix `/etc/lanx/agent.toml`（权限须为 `0600`），Windows `%ProgramData%\Lanx\agent.toml`

完整字段见 [configs/agent.example.toml](../configs/agent.example.toml)，常用可选项如下：

| 字段 | 默认值 | 允许范围 | 说明 |
| --- | --- | --- | --- |
| `interval_seconds` | `5` | 1–3600 | 采集与上报间隔（秒） |
| `timeout_seconds` | `5` | 1–60 | 单次连接/上报超时（秒） |
| `backoff_initial_seconds` | `1` | 1–60 | 首次重连失败后的等待秒数 |
| `backoff_max_seconds` | `10` | 1–3600，且不小于 `backoff_initial_seconds` | 重连退避等待上限秒数 |
| `backoff_multiplier` | `1.5` | 1.0–10.0 | 每次失败后的退避倍率（`1.0` 为固定间隔） |
| `allow_insecure` | `false` | `true` / `false` | 连接非回环明文 `http`/`ws`/`tcp` 时必须开启 |
| `region` | 自动 | 2–8 位大写字母或数字 | 手动覆盖地区码；留空时每日及每次启动时请求 CloudFlare 判断 |
| `ca_cert` | 系统根 | PEM 文件路径 | 自签证书场景指定信任的 CA |

默认退避序列为 `1s → 2s → 3s → 5s → 8s → 10s`，安装脚本不写入 `backoff_*` 字段，缺省时由程序内默认值兜底

如需多上报渠道自动故障转移，可配置 `servers` 优先级列表：

```toml
servers = [
  "https://example.com:9528",
  "wss://example.com:9528",
  "tcp://example.com:9531",
]
```

## 4. 升级、备份与排障

### 升级与备份

- Linux / macOS 执行 `lanx update` 会自动更新并重启服务，不影响数据
- 建议定期备份配置文件（`server.toml`）与 SQLite 数据库（Linux 默认 `/var/lib/lanx/lanx.db`）

### 管理员密码迁移与重置

- 首次启动时，若配置文件包含有效的 `password_hash` / `admin_password_hash` 且数据库尚无管理员凭据，服务端会自动将其写入数据库 `settings` 表；写入成功后若配置文件**可写**，会自动删除其中的 `password_hash` 行。
- 只读挂载（例如 Kubernetes `ConfigMap`）会自动跳过删除操作，不影响启动。
- 忘记密码时可执行重置命令（**必须显式指定 `--username`**，否则拒绝执行并打印提示）：
  ```sh
  lanx-server --reset-password --username admin
  ```
  未通过 stdin 传入新密码时，会自动生成一次随机强密码并打印，同时清空全部旧登录会话。

## 5. 多副本与 Kubernetes（MySQL）部署

- **数据库**：内置纯 Rust MySQL 连接池适配器（无 OpenSSL 依赖），支持 `mysql://user:pass@host:3306/lanx`；推荐使用环境变量 `LANX_DATABASE_URL`（通过 Kubernetes `Secret`）覆盖 `server.toml` 中的 `database`。
- **会话与选主**：管理员会话持久化于 `admin_sessions` 表（单机 SQLite 重启不掉线、多副本 MySQL 共享）；告警评估与 DDNS 定时任务通过 `worker_leases` 租约表自动选主，避免多副本重复发送通知。
- **角色开关**：`LANX_SERVER_ROLE` 支持 `all`（默认）、`api`（仅对外服务，不跑后台任务）与 `worker`（运行后台任务）。
- **自适应上报与离线判定**：服务端基于无锁 EMA 负载动态伸缩上报间隔（`5s–60s`），后台「离线连续漏报次数」（`offline_missed_reports`，默认 `3` 次，范围 `2–20`）会随当前有效间隔自动缩放离线窗口。
- 参考清单见 [`deploy/k8s/`](../deploy/k8s/README_zh-Hans.md)。

## 相关文档

- [文档中心](README_zh-Hans.md)
- [Agent 协议与服务监控](protocol-agent_zh-Hans.md)
- [HTTP API 与自定义前端](http-api_zh-Hans.md)
- [Web 界面与管理后台](ui_zh-Hans.md)
- [交叉构建](cross-build_zh-Hans.md)
