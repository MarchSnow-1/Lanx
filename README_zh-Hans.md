<div align="center">
  <h1 align="center">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="web/public/lanx-dark.svg" />
      <source media="(prefers-color-scheme: light)" srcset="web/public/lanx-light.svg" />
      <img src="web/public/lanx-light.svg" alt="Lanx" width="220" />
    </picture>
  </h1>

  <p>
    使用 <strong>Rust</strong> 编写的轻量服务器探针
  </p>

<!-- Badges -->

![Rust](https://img.shields.io/badge/Rust-STABLE%202024-3a3a3c?style=for-the-badge&logo=rust&logoColor=white&labelColor=1d1d1f)
[![GitHub Release](https://img.shields.io/github/v/release/MarchSnow-1/Lanx?style=for-the-badge&include_prereleases&labelColor=1d1d1f)](https://github.com/MarchSnow-1/Lanx/releases)
![GitHub Repo stars](https://img.shields.io/github/stars/MarchSnow-1/Lanx?style=for-the-badge&labelColor=1d1d1f)
[![Total Download](https://img.shields.io/github/downloads/MarchSnow-1/Lanx/total?style=for-the-badge&labelColor=1d1d1f)](https://github.com/MarchSnow-1/Lanx/releases)

[English](README.md) | [简体中文](README_zh-Hans.md) | [繁體中文](README_zh-Hant.md) | [日本語](README_ja-JP.md)

</div>

---

> [!IMPORTANT]
> 为保证安全，Lanx 不提供、也不会提供远程 SSH / 文件传输等功能
>
> 如有此类远程控制需求，请选择其他项目进行部署

## 项目介绍

Lanx 由 Agent 与 Server 两部分组成：

- `lanx-agent` 读取配置，采集主机指标并上报 Server，支持按服务端配置的探测列表执行 HTTP/HTTPS/TCP/ICMP 服务探测，并按可配置的间隔上传

- `lanx-server` 将 Agent 上报的各类信息汇总处理并存储，提供服务器监控、简易服务告警(自定义 UpTime)等功能

服务端仅在上报确认中下发目标 Agent 需要探测的服务目标，不会向 Agent 主机下发命令或主动连接 Agent

## 安装

Release 二进制以 `lanx-agent-<version>-<target>[.exe]` 与 `lanx-server-<version>-<target>[.exe]` 命名

### Linux / macOS

裸执行（交互终端进菜单，非交互打印用法）：

```sh
curl -fsSL https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.sh | sudo sh
# 或下载后直接运行（自动识别同目录二进制）
sudo sh ./install.sh
```

Server：

```sh
curl -fsSL https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.sh | sudo sh -s -- server
```

Agent（使用管理后台展示的 ID 与 token）：

```sh
curl -fsSL https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.sh | sudo sh -s -- agent --server https://example.com:9529 --agent-id example-agent-01 --token '<example-token>'
```

- 安装默认覆盖已有二进制与配置，想保留现有配置加 `--keep-config`
- Agent 连接非回环 `http://` / `ws://` / `tcp://` 时加 `--allow-insecure`
- 脚本语言按 `--lang zh|en`、`LANX_LANG` 或系统 locale 识别；后台复制的命令在简/繁中页面带 `--lang zh`，其余带 `--lang en`
- 自动识别 `systemd`、`OpenRC`、`runit`、`SysVinit`，并持久化到 `/usr/local/bin/lanx`：

```sh
lanx status | start | stop | restart
lanx logs server   # 或 agent
lanx update        # 保留配置与数据库，重启服务
lanx uninstall     # 加 --purge 一并删除配置、数据、日志与 lanx
```

### Windows（PowerShell）

Server：

```powershell
$env:LANX_ROLE = 'server'; irm https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.ps1 -UseBasicParsing | iex
```

Agent：

```powershell
$env:LANX_ROLE = 'agent'; $env:LANX_SERVER = 'https://example.com:9528'; $env:LANX_AGENT_ID = 'example-agent-01'; $env:LANX_TOKEN = '<example-token>'; irm https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.ps1 -UseBasicParsing | iex
```

### 默认路径

| 平台 | 二进制 | Agent 配置 | Server 配置 |
| --- | --- | --- | --- |
| Linux | `/usr/local/bin` | `/etc/lanx/agent.toml` | `/etc/lanx/server.toml`（数据库 `/var/lib/lanx/lanx.db`） |
| macOS | `/usr/local/bin` | `/etc/lanx/agent.toml` | `/usr/local/bin/server.toml` |
| Windows | `%LOCALAPPDATA%\Lanx` | `%ProgramData%\Lanx\agent.toml` | `%LOCALAPPDATA%\Lanx\server.toml` |

可用 `--dir`/`-Dir` 或 `LANX_INSTALL_DIR` 改安装目录，`--config`/`-Config` 或 `LANX_CONFIG` 改配置路径

首次安装 server 会运行 `lanx-server --init-config` 并打印一次随机管理员账号密码，请及时登录修改

完整选项见 [scripts/install.sh](scripts/install.sh) 与 [scripts/install.ps1](scripts/install.ps1)

## 配置与运行

Lanx 从程序目录下的 agent.toml 或 server.toml 读取配置，通过设置 `LANX_CONFIG` 环境变量可手动指定配置文件

Agent 不接受命令行参数，Server 的参数可通过 `--help` 查看

- 对于 `lanx-agent`，非空 `LANX_CONFIG` 优先；否则使用可执行文件旁的 `agent.toml`，若均未找到则尝试读取默认路径（Unix 为 `/etc/lanx/agent.toml`，Windows 为 `%ProgramData%\Lanx\agent.toml`），以上所有情况均无法获取到配置文件时报错并退出

- 对于 `lanx-server`，非空 `LANX_CONFIG` 优先；否则使用可执行文件旁的 `server.toml`，若均未找到则尝试读取默认路径（Unix 为 `/etc/lanx/server.toml`，Windows 为 `%ProgramData%\Lanx\server.toml`），以上所有情况均无法获取到配置文件时报错并退出

使用 `lanx-server --init-config [PATH]` 可在指定目录生成最小配置文件，未指定路径时优先读取 `LANX_CONFIG` 环境变量并生成在指定目录，无环境变量则使用平台默认路径（详见上方）

通过 `lanx-server --init-config [PATH]` 初始化的配置默认绑定 WebUI `127.0.0.1:9528` 与 Agent `127.0.0.1:9529`，SQLite 数据库指向配置文件旁的 `lanx.db`，默认不自动创建管理员账户

运行 `lanx-server --create-account [--username <USER>]` 可在尚无管理员账户时创建初始账户（未指定用户名或密码时随机生成并打印一次）

若服务端配置未设置管理员凭据则后台登录返回 503

需验证的 API 端点在配置 `admin_username` 与 `admin_password_hash` 之前不可用，若开启 `public_homepage = true` 则公开 API 仍可用

配置文件所支持的全部选项见 [configs/agent.example.toml](configs/agent.example.toml) 与 [configs/server.example.toml](configs/server.example.toml)

数据库支持 SQLite（默认）与 MySQL，可通过 `LANX_DATABASE_URL` 覆盖 `database`，通过 `LANX_SERVER_ROLE=all|api|worker` 控制后台任务；Kubernetes 多副本部署见 [deploy/k8s/](deploy/k8s/README_zh-Hans.md)

首次启动会将 `password_hash` 迁入数据库并从可写配置中移除；重置已有管理员密码使用 `lanx-server --reset-password --username <USER>`

## 手动构建

环境要求：Rust stable（edition 2024）、Node.js ≥ 22，以及构建前端与发布产物所需的 pnpm ≥ 11

```sh
# 构建前端与当前宿主目标的 release 二进制
npm run build
```

随后，前往 `dist/<target>/` 查看构建产物

需要手动构建其他平台的产物时，可使用 `npm run build:all` 来构建该宿主能够产出的全部目标，构建产物路径相同

具体需求详见 [交叉构建](docs/cross-build_zh-Hans.md)

手动构建 `lanx-server` 前需先准备好 `web/dist`，若使用构建脚本则会自动生成，无需处理

## 性能表现

| 组件 | 平台 | 体积 | 空载内存 | 活跃内存 | 峰值内存 | 句柄 / FD |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| `lanx-server` | WSL2 (`x86_64-musl`) | 17.5 MiB | 6.3 MiB RSS | 8.0 MiB RSS | 25.1 MiB | 18 |
| `lanx-agent` | WSL2 (`x86_64-musl`) | 6.1 MiB | 6.1 MiB RSS | 6.3 MiB RSS | 11.4 MiB | 3–6 |
| `lanx-server` | Windows 11 (`msvc`) | 15.8 MiB | 9.4 MiB WS（私有 3.2 MiB） | 10.3 MiB WS（私有 3.5 MiB） | 28.5 MiB | 116–120 |
| `lanx-agent` | Windows 11 (`msvc`) | 4.3 MiB | 18.6 MiB WS（私有 7.8 MiB） | 19.4 MiB WS（私有 8.3 MiB） | 19.4 MiB | 242–251 |

测试条件（Release 构建，启用 `aws-lc-rs` / `prefer-post-quantum`，本地回环 HTTP）：

- **空载**：`lanx-server` 启动待机，无 Agent 连接且未登录；`lanx-agent` 已连上服务端，0 个服务探测、30s 上报间隔
- **活跃**：1 个在线 Agent，5s 上报间隔 + 3 个本地服务探测（HTTP 与 TCP，间隔 5s）
- **峰值**：从启动到活跃阶段的进程全程峰值（Linux `VmHWM` / Windows `PeakWorkingSet64`）；服务端峰值含后台登录 Argon2id（`m=19 MiB`，并发上限 2）校验的瞬时分配，完成后立即释放

并发吞吐参考（WSL2 `x86_64-musl` Release，`tokio` 异步监听 + SQLite WAL，本地回环 HTTP，200 个 Agent，0 错误）：

| 场景 | 并发 | 吞吐 | p50 | p99 | 内存 |
| --- | ---: | ---: | ---: | ---: | ---: |
| `POST /api/v1/report` | 50 | 6,950 req/s | 7.0 ms | 21.2 ms | 24.1 MiB RSS |
| `POST /api/v1/report` | 100 | 6,775 req/s | 13.7 ms | 51.3 ms | 29.4 MiB RSS |
| `POST /api/v1/report` | 200 | 6,539 req/s | 28.1 ms | 99.3 ms | 33.6 MiB RSS |
| `POST /api/v1/report` | 500 | 6,565 req/s | 69.3 ms | 208.3 ms | 41.5 MiB RSS |
| `GET /api/v1/health` | 1,000 | 22,942 req/s | 36.5 ms | 134.9 ms | 19.3 MiB RSS |

## 兼容平台

| 系统 | 架构 | 说明 |
| --- | --- | --- |
| Linux | `x86_64`、`aarch64`、`i686`、`armv7`、`riscv64gc`、`powerpc64le`、`s390x` | `glibc ≥ 2.17`（`gnu`）与静态 `musl`（`x86_64`、`aarch64`） |
| Windows | `x86_64`、`i686`、`aarch64` | Windows 10 / Windows Server 2016 及以上 |
| macOS | `x86_64`、`aarch64` | Apple Silicon 与 Intel |
| FreeBSD | `x86_64` | 提供 Release 预编译二进制 |

## 文档

- [文档中心](docs/README_zh-Hans.md)
- [使用说明](docs/guide_zh-Hans.md)
- [Agent 协议与服务监控](docs/protocol-agent_zh-Hans.md)
- [交叉构建](docs/cross-build_zh-Hans.md)
- [HTTP API 与自定义前端](docs/http-api_zh-Hans.md)
- [Web 界面与后台](docs/ui_zh-Hans.md)
- [Web README](web/README_zh-Hans.md)

## 反馈

欢迎前往 [Issues](https://github.com/MarchSnow-1/Lanx/issues) 反馈问题

反馈问题时请说明操作系统、程序版本、复现步骤，并附上相关日志或错误输出

发布前请移除 token、管理员凭据、私钥与其他敏感信息，公开 issue 中请不要贴出可直接利用的漏洞细节或未脱敏的配置文件

## 致谢

 - hamster1963: Lanx 所内置的默认 Web 面板二次开发自以 Apache-2.0 授权的 [NezhaDash](https://github.com/hamster1963/nezha-dash) 及 [NezhaDash-v2](https://github.com/hamster1963/nezha-dash-v2)

 - [nezhahq/admin-frontend](https://github.com/nezhahq/admin-frontend): 参考管理后台布局与界面组件
 
 其他内容详见 [web/LICENSE](web/LICENSE) 与 [web/NOTICE_zh-Hans.md](web/NOTICE_zh-Hans.md)

## 许可证

Lanx 采用 Apache License 2.0 许可，详见 [LICENSE](LICENSE)
