# 交叉建置

[English](cross-build_en-US.md) | [简体中文](cross-build_zh-Hans.md) | [繁體中文](cross-build_zh-Hant.md)

## 建置與開發指令

| 指令 | 說明 |
| --- | --- |
| `npm run build` | 先建置 `web/dist`，再建置目前宿主平台的 release 二進位檔並輸出到 `dist/<target>/` |
| `npm run build:all` | 建置目前宿主可產出的全部發布目標，略過或失敗的目標會列印原因 |
| `npm run dev` | 快速 debug 建置（啟用 `dev-quick-login` 特性）並啟動宿主服務端與一個宿主 `lanx-agent` |
| `npm run dev -- --wsl --tls` | 在 `npm run dev` 基礎上按需追加參數：`--wsl` 額外在 WSL 內啟動一個連線宿主服務端的 Linux `lanx-agent`，`--tls` 為 Web 監聽啟用自簽 HTTPS 憑證以便在瀏覽器裡測試通行金鑰，可單獨或組合傳入 |

`scripts/build.mjs` 發布目標矩陣：

- Windows：`x86_64-pc-windows-msvc`、`aarch64-pc-windows-msvc`
- Linux：`x86_64-unknown-linux-gnu`、`aarch64-unknown-linux-gnu`（`cargo-zigbuild` + `zig`，glibc 2.17 基線）
- macOS：`x86_64-apple-darwin`、`aarch64-apple-darwin`（僅 macOS 宿主連結）

## 編譯檢查矩陣

[`scripts/check-cross.ps1`](../scripts/check-cross.ps1) 與 [`scripts/check-cross.sh`](../scripts/check-cross.sh) 對以下目標執行 `cargo check -p lanx-agent --no-default-features`：

| 目標 |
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

## 平台採集差異

- 基礎指標（CPU、記憶體與 Swap、磁碟、網卡、負載、執行時長、行程總數 `processes.total`）與主機詳情（`os_name`、`os_version`、`cpu_model`）來自 `sysinfo`，不可用時為 `null`
- TCP/UDP 連線數：Linux 讀取 `/proc/net/{tcp,tcp6,udp,udp6}`，Windows 呼叫 `netstat2`，macOS 及其他目標回傳 `null`
- region、公網 IP 與雙棧出口 IP 來自加密 DNS Cloudflare trace（見 [Agent 協定與服務監控](protocol-agent_zh-Hant.md)），不依賴平台指標 API

## 手動交叉建置

建置 `lanx-server` 前必須先執行 `npm run build:web` 產生 `web/dist`（編譯期嵌入）

使用 `cargo-zigbuild`（需要 `zig` 在 `PATH` 中，或設定 `CARGO_ZIGBUILD` / `ZIG`）：

```sh
npm run build:web
cargo zigbuild --release -p lanx-agent --target x86_64-unknown-linux-gnu.2.17
cargo zigbuild --release -p lanx-agent --target aarch64-unknown-linux-gnu.2.17
cargo zigbuild --release -p lanx-server --target x86_64-unknown-linux-gnu.2.17
cargo zigbuild --release -p lanx-server --target aarch64-unknown-linux-gnu.2.17
```

使用 `cross`（需要 Docker，設定見 `Cross.toml`）：

```sh
npm run build:web
cross build --release -p lanx-agent --target aarch64-unknown-linux-gnu
cross build --release -p lanx-server --target aarch64-unknown-linux-gnu
```

關閉 agent 傳輸 TLS（僅支援 `http://`、`ws://`、`tcp://`，HTTPS 探測回傳固定不可用結果）：

```sh
rustup target add aarch64-unknown-linux-musl
cargo build --release -p lanx-agent --no-default-features --target aarch64-unknown-linux-musl
```

## 工具鏈說明

- 預設建置包含 `rustls`/`ring` 與 `lanx-server` 內建 SQLite 的 C/組語程式碼；即使關閉 agent 的 `tls` 特性，加密 DNS 探測仍會編譯 `rustls`/`ring` 與 QUIC 堆疊，因此交叉建置始終需要目標平台的 C/組語工具鏈
- macOS 目標僅能在 macOS 宿主完成最終連結；Windows 目標建議在 Windows 上使用 MSVC 工具鏈原生建置
