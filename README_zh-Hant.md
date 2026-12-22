<div align="center">
  <h1 align="center">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="web/public/lanx-dark.svg" />
      <source media="(prefers-color-scheme: light)" srcset="web/public/lanx-light.svg" />
      <img src="web/public/lanx-light.svg" alt="Lanx" width="220" />
    </picture>
  </h1>

  <p>
    使用 <strong>Rust</strong> 編寫的輕量伺服器探針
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
> 為確保安全，Lanx 不提供、也不會提供遠端 SSH / 檔案傳輸等功能
>
> 如有此類遠端控制需求，請選擇其他專案進行部署

## 專案介紹

Lanx 由 Agent 與 Server 兩部分組成：

- `lanx-agent` 讀取設定，採集主機指標並回報至 Server，支援依伺服器端設定的探測清單執行 HTTP/HTTPS/TCP/ICMP 服務探測，並依可設定的間隔上傳

- `lanx-server` 將 Agent 回報的各類資訊彙整處理並儲存，提供伺服器監控、簡易服務告警（自訂 UpTime）等功能

伺服器端僅在回報確認中下發目標 Agent 需要探測的服務目標，不會向 Agent 主機下發指令或主動連線 Agent

## 安裝

Release 二進位檔以 `lanx-agent-<version>-<target>[.exe]` 與 `lanx-server-<version>-<target>[.exe]` 命名

### Linux / macOS

裸執行（互動終端進入選單，非互動印出用法）：

```sh
curl -fsSL https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.sh | sudo sh
# 或下載後直接執行（自動識別同目錄二進位檔）
sudo sh ./install.sh
```

Server：

```sh
curl -fsSL https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.sh | sudo sh -s -- server
```

Agent（使用管理後台顯示的 ID 與 token）：

```sh
curl -fsSL https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.sh | sudo sh -s -- agent --server https://example.com:9529 --agent-id example-agent-01 --token '<example-token>'
```

- 安裝預設覆蓋既有二進位檔與設定，若想保留現有設定請加 `--keep-config`
- Agent 連線非迴環 `http://` / `ws://` / `tcp://` 時請加 `--allow-insecure`
- 腳本語言依 `--lang zh|en`、`LANX_LANG` 或系統 locale 識別；後台複製的指令在簡/繁中頁面帶 `--lang zh`，其餘帶 `--lang en`
- 自動識別 `systemd`、`OpenRC`、`runit`、`SysVinit`，並持久化至 `/usr/local/bin/lanx`：

```sh
lanx status | start | stop | restart
lanx logs server   # 或 agent
lanx update        # 保留設定與資料庫，重新啟動服務
lanx uninstall     # 加 --purge 一併刪除設定、資料、日誌與 lanx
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

### 預設路徑

| 平台 | 二進位檔 | Agent 設定 | Server 設定 |
| --- | --- | --- | --- |
| Linux | `/usr/local/bin` | `/etc/lanx/agent.toml` | `/etc/lanx/server.toml`（資料庫 `/var/lib/lanx/lanx.db`） |
| macOS | `/usr/local/bin` | `/etc/lanx/agent.toml` | `/usr/local/bin/server.toml` |
| Windows | `%LOCALAPPDATA%\Lanx` | `%ProgramData%\Lanx\agent.toml` | `%LOCALAPPDATA%\Lanx\server.toml` |

可用 `--dir`/`-Dir` 或 `LANX_INSTALL_DIR` 變更安裝目錄，`--config`/`-Config` 或 `LANX_CONFIG` 變更設定檔路徑

首次安裝 server 會執行 `lanx-server --init-config` 並印出一次隨機管理員帳號密碼，請盡快登入修改

完整選項見 [scripts/install.sh](scripts/install.sh) 與 [scripts/install.ps1](scripts/install.ps1)

## 設定與執行

Lanx 從程式目錄下的 agent.toml 或 server.toml 讀取設定，透過設定 `LANX_CONFIG` 環境變數可手動指定設定檔

Agent 不接受命令列參數，Server 的參數可透過 `--help` 查看

- 對於 `lanx-agent`，非空 `LANX_CONFIG` 優先；否則使用執行檔旁的 `agent.toml`，若皆未找到則嘗試讀取預設路徑（Unix 為 `/etc/lanx/agent.toml`，Windows 為 `%ProgramData%\Lanx\agent.toml`），以上皆無法取得設定檔時會報錯並結束

- 對於 `lanx-server`，非空 `LANX_CONFIG` 優先；否則使用執行檔旁的 `server.toml`，若皆未找到則嘗試讀取預設路徑（Unix 為 `/etc/lanx/server.toml`，Windows 為 `%ProgramData%\Lanx\server.toml`），以上皆無法取得設定檔時會報錯並結束

使用 `lanx-server --init-config [PATH]` 可在指定目錄產生最小設定檔，未指定路徑時優先讀取 `LANX_CONFIG` 環境變數並產生於指定目錄，無環境變數則使用平台預設路徑（詳見上方）

透過 `lanx-server --init-config [PATH]` 初始化的設定預設綁定 WebUI `127.0.0.1:9528` 與 Agent `127.0.0.1:9529`，SQLite 資料庫指向設定檔旁的 `lanx.db`，預設不自動建立管理員帳戶

執行 `lanx-server --create-account [--username <USER>]` 可在尚無管理員帳戶時建立初始帳戶（未指定使用者名稱或密碼時隨機產生並印出一次）

若伺服器端設定未設定管理員憑證，後台登入將回傳 503

需驗證的 API 端點在設定 `admin_username` 與 `admin_password_hash` 之前無法使用，若開啟 `public_homepage = true` 則公開 API 仍可使用

設定檔支援的全部選項見 [configs/agent.example.toml](configs/agent.example.toml) 與 [configs/server.example.toml](configs/server.example.toml)

資料庫支援 SQLite（預設）與 MySQL，可透過 `LANX_DATABASE_URL` 覆蓋 `database`，透過 `LANX_SERVER_ROLE=all|api|worker` 控制背景任務；Kubernetes 多副本部署見 [deploy/k8s/](deploy/k8s/README_zh-Hant.md)

首次啟動會將 `password_hash` 遷入資料庫並從可寫設定中移除；重設已有管理員密碼使用 `lanx-server --reset-password --username <USER>`

## 手動建置

環境需求：Rust stable（edition 2024）、Node.js ≥ 22，以及建置前端與發布產物所需的 pnpm ≥ 11

```sh
# 建置前端與目前宿主目標的 release 二進位檔
npm run build
```

隨後前往 `dist/<target>/` 查看建置產物

需要手動建置其他平台的產物時，可使用 `npm run build:all` 建置該宿主所能產出的全部目標，產物路徑相同

具體需求詳見 [交叉建置（簡體中文）](docs/cross-build_zh-Hans.md)

手動建置 `lanx-server` 前需先準備好 `web/dist`，若使用建置腳本則會自動產生，無需手動處理

## 效能表現

| 元件 | 平台 | 體積 | 空載記憶體 | 活躍記憶體 | 峰值記憶體 | 控制代碼 / FD |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| `lanx-server` | WSL2 (`x86_64-musl`) | 17.5 MiB | 6.3 MiB RSS | 8.0 MiB RSS | 25.1 MiB | 18 |
| `lanx-agent` | WSL2 (`x86_64-musl`) | 6.1 MiB | 6.1 MiB RSS | 6.3 MiB RSS | 11.4 MiB | 3–6 |
| `lanx-server` | Windows 11 (`msvc`) | 15.8 MiB | 9.4 MiB WS（私有 3.2 MiB） | 10.3 MiB WS（私有 3.5 MiB） | 28.5 MiB | 116–120 |
| `lanx-agent` | Windows 11 (`msvc`) | 4.3 MiB | 18.6 MiB WS（私有 7.8 MiB） | 19.4 MiB WS（私有 8.3 MiB） | 19.4 MiB | 242–251 |

測試條件（Release 建置，啟用 `aws-lc-rs` / `prefer-post-quantum`，本機迴路 HTTP）：

- **空載**：`lanx-server` 啟動待機，無 Agent 連線且未登入；`lanx-agent` 已連上伺服器，0 個服務探測、30s 回報間隔
- **活躍**：1 個線上 Agent，5s 回報間隔 + 3 個本機服務探測（HTTP 與 TCP，間隔 5s）
- **峰值**：從啟動到活躍階段的處理程序全程峰值（Linux `VmHWM` / Windows `PeakWorkingSet64`）；伺服器端峰值含後台登入 Argon2id（`m=19 MiB`，併發上限 2）驗證的瞬時配置，完成後立即釋放

併發吞吐量參考（WSL2 `x86_64-musl` Release，`tokio` 非同步監聽 + SQLite WAL，本機迴路 HTTP，200 個 Agent，0 錯誤）：

| 場景 | 併發 | 吞吐量 | p50 | p99 | 記憶體 |
| --- | ---: | ---: | ---: | ---: | ---: |
| `POST /api/v1/report` | 50 | 6,950 req/s | 7.0 ms | 21.2 ms | 24.1 MiB RSS |
| `POST /api/v1/report` | 100 | 6,775 req/s | 13.7 ms | 51.3 ms | 29.4 MiB RSS |
| `POST /api/v1/report` | 200 | 6,539 req/s | 28.1 ms | 99.3 ms | 33.6 MiB RSS |
| `POST /api/v1/report` | 500 | 6,565 req/s | 69.3 ms | 208.3 ms | 41.5 MiB RSS |
| `GET /api/v1/health` | 1,000 | 22,942 req/s | 36.5 ms | 134.9 ms | 19.3 MiB RSS |

## 相容平台

| 系統 | 架構 | 說明 |
| --- | --- | --- |
| Linux | `x86_64`、`aarch64`、`i686`、`armv7`、`riscv64gc`、`powerpc64le`、`s390x` | `glibc ≥ 2.17`（`gnu`）與靜態 `musl`（`x86_64`、`aarch64`） |
| Windows | `x86_64`、`i686`、`aarch64` | Windows 10 / Windows Server 2016 及以上 |
| macOS | `x86_64`、`aarch64` | Apple Silicon 與 Intel |
| FreeBSD | `x86_64` | 提供 Release 預編譯二進位檔 |

## 文件

- [文件中心](docs/README_zh-Hant.md)
- [使用說明](docs/guide_zh-Hant.md)
- [Agent 協定與服務監控](docs/protocol-agent_zh-Hant.md)
- [交叉建置](docs/cross-build_zh-Hant.md)
- [HTTP API 與自訂前端](docs/http-api_zh-Hant.md)
- [Web 介面與後台](docs/ui_zh-Hant.md)
- [Web README（簡體中文）](web/README_zh-Hans.md)

## 回報與回饋

歡迎前往 [Issues](https://github.com/MarchSnow-1/Lanx/issues) 回報問題

回報時請說明作業系統、程式版本、重現步驟，並附上相關日誌或錯誤輸出

發布前請移除 token、管理員憑證、私鑰與其他敏感資訊，公開 issue 中請勿貼出可直接利用的漏洞細節或未脫敏的設定檔

## 致謝

 - hamster1963: Lanx 內建的預設 Web 面板二次開發自以 Apache-2.0 授權的 [NezhaDash](https://github.com/hamster1963/nezha-dash) 及 [NezhaDash-v2](https://github.com/hamster1963/nezha-dash-v2)

 - [nezhahq/admin-frontend](https://github.com/nezhahq/admin-frontend): 參考管理後台版面與介面元件

 其他內容詳見 [web/LICENSE](web/LICENSE) 與 [web/NOTICE_zh-Hans.md](web/NOTICE_zh-Hans.md)

## 授權條款

Lanx 採用 Apache License 2.0 授權，詳見 [LICENSE](LICENSE)
