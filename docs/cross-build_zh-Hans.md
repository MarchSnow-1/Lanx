# 交叉构建

[English](cross-build_en-US.md) | [简体中文](cross-build_zh-Hans.md) | [繁體中文](cross-build_zh-Hant.md)

## 构建与开发命令

| 命令 | 说明 |
| --- | --- |
| `npm run build` | 先构建 `web/dist`，再构建当前宿主平台的 release 二进制并输出到 `dist/<target>/` |
| `npm run build:all` | 构建当前宿主可产出的全部发布目标，跳过或失败的目标会打印原因 |
| `npm run dev` | 快速 debug 构建（启用 `dev-quick-login` 特性）并启动宿主服务端与一个宿主 `lanx-agent` |
| `npm run dev -- --wsl --tls` | 在 `npm run dev` 基础上按需追加参数：`--wsl` 额外在 WSL 内启动一个连接宿主服务端的 Linux `lanx-agent`，`--tls` 为 Web 监听启用自签 HTTPS 证书以便在浏览器里测试通行密钥，可单独或组合传入 |

`scripts/build.mjs` 发布目标矩阵：

- Windows：`x86_64-pc-windows-msvc`、`aarch64-pc-windows-msvc`
- Linux：`x86_64-unknown-linux-gnu`、`aarch64-unknown-linux-gnu`（`cargo-zigbuild` + `zig`，glibc 2.17 基线）
- macOS：`x86_64-apple-darwin`、`aarch64-apple-darwin`（仅 macOS 宿主链接）

## 编译检查矩阵

[`scripts/check-cross.ps1`](../scripts/check-cross.ps1) 与 [`scripts/check-cross.sh`](../scripts/check-cross.sh) 对以下目标执行 `cargo check -p lanx-agent --no-default-features`：

| 目标 |
| --- |
| `x86_64-unknown-linux-gnu` |
| `aarch64-unknown-linux-gnu` |
| `x86_64-unknown-linux-musl` |
| `aarch64-unknown-linux-musl` |
| `i686-unknown-linux-gnu` |
| `armv7-unknown-linux-gnueabihf` |
| `riscv64gc-unknown-linux-gnu` |
| `powerpc64le-unknown-linux-gnu` |
| `s390x-unknown-linux-gnu` |
| `x86_64-apple-darwin` |
| `aarch64-apple-darwin` |
| `x86_64-pc-windows-msvc` |
| `i686-pc-windows-msvc` |
| `aarch64-pc-windows-msvc` |
| `x86_64-unknown-freebsd` |

## 平台采集差异

- 基础指标（CPU、内存与 Swap、磁盘、网卡、负载、运行时长、进程总数 `processes.total`）与主机详情（`os_name`、`os_version`、`cpu_model`）来自 `sysinfo`，不可用时为 `null`
- TCP/UDP 连接数：Linux 读取 `/proc/net/{tcp,tcp6,udp,udp6}`，Windows 调用 `netstat2`，macOS 及其他目标返回 `null`
- region、公网 IP 与双栈出口 IP 来自加密 DNS Cloudflare trace（见 [Agent 协议与服务监控](protocol-agent_zh-Hans.md)），不依赖平台指标 API

## 手动交叉构建

构建 `lanx-server` 前必须先执行 `npm run build:web` 生成 `web/dist`（编译期嵌入）

使用 `cargo-zigbuild`（需要 `zig` 在 `PATH` 中，或设置 `CARGO_ZIGBUILD` / `ZIG`）：

```sh
npm run build:web
cargo zigbuild --release -p lanx-agent --target x86_64-unknown-linux-gnu.2.17
cargo zigbuild --release -p lanx-agent --target aarch64-unknown-linux-gnu.2.17
cargo zigbuild --release -p lanx-server --target x86_64-unknown-linux-gnu.2.17
cargo zigbuild --release -p lanx-server --target aarch64-unknown-linux-gnu.2.17
```

使用 `cross`（需要 Docker，配置见 `Cross.toml`）：

```sh
npm run build:web
cross build --release -p lanx-agent --target aarch64-unknown-linux-gnu
cross build --release -p lanx-server --target aarch64-unknown-linux-gnu
```

关闭 agent 传输 TLS（仅支持 `http://`、`ws://`、`tcp://`，HTTPS 探测返回固定不可用结果）：

```sh
rustup target add aarch64-unknown-linux-musl
cargo build --release -p lanx-agent --no-default-features --target aarch64-unknown-linux-musl
```

## 工具链说明

- 默认构建包含 `rustls`/`ring` 与 `lanx-server` 内置 SQLite 的 C/汇编代码；即使关闭 agent 的 `tls` 特性，加密 DNS 探测仍会编译 `rustls`/`ring` 与 QUIC 栈，因此交叉构建始终需要目标平台的 C/汇编工具链
- macOS 目标仅能在 macOS 宿主完成最终链接；Windows 目标建议在 Windows 上使用 MSVC 工具链原生构建
