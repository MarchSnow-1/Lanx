# Lanx 使用說明

[English](guide_en-US.md) | [简体中文](guide_zh-Hans.md) | [繁體中文](guide_zh-Hant.md)

## 1. 快速部署

### 安裝 Server

Linux / macOS：

```sh
curl -fsSL https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.sh | sudo sh -s -- server
```

Windows（PowerShell）：

```powershell
$env:LANX_ROLE = 'server'; irm https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.ps1 -UseBasicParsing | iex
```

首次安裝會自動執行 `lanx-server --init-config` 並列印一次隨機管理員使用者名稱與密碼
請在登入後立即前往 `/admin/profile` 修改密碼並啟用 Passkey / TOTP 以提高安全性

### 新增並安裝 Agent

1. 登入後台，點擊建立 Agent
2. 在被控端執行後台複製的安裝指令，或手動執行如下指令(對應設定項需自行替換為產生的內容)：

```sh
curl -fsSL https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.sh | \
  sudo sh -s -- agent \
  --server https://example.com:9529 \
  --agent-id example-agent-01 \
  --token '<example-token>'
```

連線非迴環的明文 `http://` / `ws://` / `tcp://` 時需額外加入 `--allow-insecure` 以允許非安全連線

### 常用管理指令（Linux / macOS）

安裝腳本會自動識別 `systemd`、`OpenRC`、`runit`、`SysVinit` 並安裝 `/usr/local/bin/lanx`：

```sh
lanx status
lanx start | stop | restart
lanx logs server   # 或 agent
lanx update        # 保留設定與資料庫並重新啟動
lanx uninstall     # 加 --purge 一併刪除設定、資料、日誌與 lanx
```

## 2. 監聽位址、TLS 與反向代理

預設初始化設定僅監聽本機迴環：

- `web_listen`：`127.0.0.1:9528`（WebUI、HTTP/WS 上報與管理 API）
- `http_listen` / `ws_listen` / `tcp_listen`：後台可單獨設定；留空表示關閉對應額外監聽
- `web_tls_cert` 與 `web_tls_key`：必須同時填寫或同時留空，可在後台修改後重新啟動行程生效

> 修改 `web_listen` 或 `web_tls_*` 後需重新啟動 `lanx-server` 生效；額外上報監聽（HTTP / WS / TCP）在後台儲存後按新位址熱重載

Nginx 反向代理範例（WebUI + WebSocket）：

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

## 3. 手動設定時的 Agent 常用設定

預設設定路徑：Unix `/etc/lanx/agent.toml`（權限須為 `0600`），Windows `%ProgramData%\Lanx\agent.toml`

完整欄位見 [configs/agent.example.toml](../configs/agent.example.toml)，常用可選項如下：

| 欄位 | 預設值 | 允許範圍 | 說明 |
| --- | --- | --- | --- |
| `interval_seconds` | `5` | 1–3600 | 採集與上報間隔（秒） |
| `timeout_seconds` | `5` | 1–60 | 單次連線/上報逾時（秒） |
| `backoff_initial_seconds` | `1` | 1–60 | 首次重連失敗後的等待秒數 |
| `backoff_max_seconds` | `10` | 1–3600，且不小於 `backoff_initial_seconds` | 重連退避等待上限秒數 |
| `backoff_multiplier` | `1.5` | 1.0–10.0 | 每次失敗後的退避倍率（`1.0` 為固定間隔） |
| `allow_insecure` | `false` | `true` / `false` | 連線非迴環明文 `http`/`ws`/`tcp` 時必須開啟 |
| `region` | 自動 | 2–8 位大寫字母或數字 | 手動覆蓋地區碼；留空時每日及每次啟動時請求 CloudFlare 判斷 |
| `ca_cert` | 系統根 | PEM 檔案路徑 | 自簽憑證場景指定信任的 CA |

預設退避序列為 `1s → 2s → 3s → 5s → 8s → 10s`，安裝腳本不寫入 `backoff_*` 欄位，缺省時由程式內預設值兜底

如需多上報管道自動故障轉移，可設定 `servers` 優先順序清單：

```toml
servers = [
  "https://example.com:9528",
  "wss://example.com:9528",
  "tcp://example.com:9531",
]
```

## 4. 升級、備份與排障

### 升級與備份

- Linux / macOS 執行 `lanx update` 會自動更新並重新啟動服務，不影響資料
- 建議定期備份設定檔（`server.toml`）與 SQLite 資料庫（Linux 預設 `/var/lib/lanx/lanx.db`）

## 相關文件

- [文件中心](README_zh-Hant.md)
- [Agent 協定與服務監控](protocol-agent_zh-Hant.md)
- [HTTP API 與自訂前端](http-api_zh-Hant.md)
- [Web 介面與管理後台](ui_zh-Hant.md)
- [交叉建置](cross-build_zh-Hant.md)
