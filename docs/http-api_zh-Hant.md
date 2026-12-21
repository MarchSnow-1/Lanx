# Lanx HTTP API 與自訂前端

[English](http-api_en-US.md) | [简体中文](http-api_zh-Hans.md) | [繁體中文](http-api_zh-Hant.md)

本文件說明 `lanx-server` 的 HTTP API、存取控制模型以及自訂前端掛載方式

## 設定

`lanx-server` 啟動時按以下順序選擇設定檔：

1. 命令列 `--config <PATH>`
2. 環境變數 `LANX_CONFIG`
3. 可執行檔同目錄的 `server.toml`
4. 平台預設路徑（Unix `/etc/lanx/server.toml`，Windows `%ProgramData%\Lanx\server.toml`）

可使用 `lanx-server --init-config [PATH]` 產生最小設定檔，包含隨機管理員使用者名稱、Argon2id 口令雜湊與預設 SQLite 資料庫路徑

## 存取模型

`lanx-server` 採用單管理員模型：

- `public_homepage = true` 時，`/api/v1/public/*` 無需登入即可存取，但受公開介面限流保護，且不回傳出口 IP、內網網卡 IP 或 MAC 位址等敏感網路欄位
- 公開主機介面只回傳 `public_note`，私有 `note` 僅在需工作階段的介面中回傳
- `public_homepage = false` 時，公開監控介面回傳 `401`，僅保留 `/api/v1/auth/*` 可用
- `/api/v1/agents*` 與 `/api/v1/admin/*` 始終要求有效管理員工作階段 Cookie

## 登入與工作階段

| 方法 | 路徑 | 說明 |
| --- | --- | --- |
| `GET` | `/api/v1/auth/methods` | 回傳目前啟用的登入認證方式 |
| `POST` | `/api/v1/auth/login` | 一次性校驗使用者名稱與口令（Argon2id）及所需的 Passkey、TOTP，受登入限流保護，成功後下發 `HttpOnly` 工作階段 Cookie |
| `POST` | `/api/v1/auth/login/password` | 分步登入的帳密步驟：校驗使用者名稱與口令（Argon2id），需要後續因素時回傳短期 `login_token` 與 `next`，否則直接下發工作階段 Cookie |
| `POST` | `/api/v1/auth/login/passkey` | 分步登入的 Passkey 步驟：攜帶 `login_token`（密碼未啟用時可省略）與斷言，成功後回傳下一步或工作階段 Cookie |
| `POST` | `/api/v1/auth/login/totp` | 分步登入的 TOTP 步驟：攜帶前一步的 `login_token`（無前置因素時可省略）與 6 位驗證碼，成功後下發工作階段 Cookie |
| `POST` | `/api/v1/auth/passkey/start` | 回傳登入通行金鑰的 WebAuthn 請求選項（challenge、rpId、allowCredentials） |
| `POST` | `/api/v1/auth/logout` | 吊銷目前工作階段並清除 Cookie |
| `GET` | `/api/v1/auth/session` | 回傳目前工作階段狀態（`authenticated`） |
| `POST` | `/api/v1/dev/quick-login` | 僅在啟用 `dev-quick-login` 編譯特性時可用，用於本機開發快速登入 |

需要多個認證方式時，登入按使用者名稱口令、Passkey、TOTP 的順序分步完成；中間步驟回傳 `login_token`，有效期 5 分鐘並綁定來源 IP，任一步完成後繼續使用該權杖提交下一因素。僅啟用一種認證方式時可以呼叫 `/api/v1/auth/login` 一次完成

未設定管理員憑證時，登入介面回傳 `503`

## 上報接入

Agent 透過 `POST /api/v1/agent/report`（或協定文件中的對應路徑）攜帶 `Authorization: Bearer <token>` 上報指標與探測結果，詳見 [Agent 協定與服務監控](protocol-agent_zh-Hant.md)

## 公開 API

以下介面在 `public_homepage = true` 時匿名可用，受限流保護：

| 方法 | 路徑 | 說明 |
| --- | --- | --- |
| `GET` | `/api/v1/public/config` | 站點標題、預設語言、主題、公開開關與前端顯示設定（含 `disable_cartoon`、`reduce_motion`） |
| `GET` | `/api/v1/public/agents` | 公開主機清單與最新狀態摘要（含 `public_note`，不含私有備註、出口 IP、內網網卡 IP、MAC） |
| `GET` | `/api/v1/public/agents/{id}` | 單台主機公開詳情 |
| `GET` | `/api/v1/public/agents/{id}/history` | 主機監控歷史曲線 |
| `GET` | `/api/v1/public/agents/{id}/online-history` | 主機上線狀態歷史 |
| `GET` | `/api/v1/public/agents/{id}/traffic` | 主機流量統計 |
| `GET` | `/api/v1/public/agents/{id}/service-series` | 近 24 小時服務延遲分鐘級時序，僅包含對遊客可見的主機與生效服務 |
| `GET` | `/api/v1/public/services` | 公開服務探測清單與狀態 |

## 需工作階段的監控 API

以下介面與公開監控介面結構對應，需管理員工作階段 Cookie，用於私有站點模式或後台讀取：

| 方法 | 路徑 | 說明 |
| --- | --- | --- |
| `GET` | `/api/v1/agents` | 主機清單 |
| `GET` | `/api/v1/agents/{id}/history` | 主機監控歷史 |
| `GET` | `/api/v1/agents/{id}/online-history` | 主機上線歷史 |
| `GET` | `/api/v1/agents/{id}/traffic` | 主機流量統計 |
| `GET` | `/api/v1/agents/{id}/service-series` | 近 24 小時服務延遲分鐘級時序，包含對遊客隱藏的主機 |
| `GET` | `/api/v1/services` | 服務探測清單與狀態，包含對遊客隱藏的主機 |

## 管理 API

所有管理介面均需管理員工作階段 Cookie：

### 管理員資料

| 方法 | 路徑 | 說明 |
| --- | --- | --- |
| `GET` | `/api/v1/admin/profile` | 讀取目前管理員使用者名稱 |
| `PUT` | `/api/v1/admin/profile` | 更新管理員使用者名稱或密碼（校驗目前密碼後重新計算 Argon2id 雜湊） |

### Agent 管理與主機詳情

| 方法 | 路徑 | 說明 |
| --- | --- | --- |
| `GET` | `/api/v1/admin/agents` | 列出所有已設定 Agent |
| `POST` | `/api/v1/admin/agents` | 新增 Agent 並產生初始 token |
| `PUT` | `/api/v1/admin/agents/{id}` | 更新 Agent 名稱、私有備註、公開備註、分組、顯示順序、DDNS 綁定等中繼資料 |
| `DELETE` | `/api/v1/admin/agents/{id}` | 刪除 Agent |
| `POST` | `/api/v1/admin/agents/{id}/rotate-token` | 輪換 Agent token |
| `GET` | `/api/v1/admin/agents/{id}/install` | 取得帶目前服務端位址與 token 的安裝指令 |
| `GET` | `/api/v1/admin/agents/{id}/detail` | 讀取主機完整網路詳情（出口 IPv4/IPv6、各網卡 IP 與 MAC 位址） |

### 伺服器分組

| 方法 | 路徑 | 說明 |
| --- | --- | --- |
| `GET` | `/api/v1/admin/groups` | 列出伺服器分組 |
| `POST` | `/api/v1/admin/groups` | 建立或更新伺服器分組 |
| `POST` | `/api/v1/admin/groups/delete` | 刪除伺服器分組 |

### 服務探測

| 方法 | 路徑 | 說明 |
| --- | --- | --- |
| `GET` | `/api/v1/admin/services` | 列出服務探測目標 |
| `POST` | `/api/v1/admin/services` | 建立服務探測目標 |
| `PUT` | `/api/v1/admin/services/{id}` | 更新服務探測目標 |
| `DELETE` | `/api/v1/admin/services/{id}` | 刪除服務探測目標 |

### DDNS

| 方法 | 路徑 | 說明 |
| --- | --- | --- |
| `GET` | `/api/v1/admin/ddns` | 列出 DDNS 設定；不回傳 `access_secret`、`webhook_url`、`webhook_request_body` 與 `webhook_headers` |
| `GET` | `/api/v1/admin/ddns/providers` | 列出支援的 provider：`webhook`、`cloudflare`、`tencentcloud`、`he` |
| `POST` | `/api/v1/admin/ddns` | 建立或更新 DDNS 設定（攜帶 `id` 表示更新；更新時寫入態憑證留空保留已存值） |
| `POST` | `/api/v1/admin/ddns/batch-delete` | 批次刪除 DDNS 設定並解除 agent 綁定 |
| `POST` | `/api/v1/admin/ddns/{id}/delete` | 刪除單個 DDNS 設定並解除其 agent 綁定 |

- 後台 worker 每 15 秒掃描一次，讀取已啟用 DDNS 的 agent 最新上報的出口 IPv4 與 IPv6 位址，按設定開關更新 A 或 AAAA 記錄；位址缺失時刪除對應記錄，HE 以迴環位址清空記錄；同一期望狀態只更新一次，失敗後按設定的最大重試次數退避重試
- agent 中繼資料介面的 `enable_ddns` 與 `ddns_profiles` 欄位控制綁定：`ddns_profiles` 為 DDNS 設定識別清單，更新時按順序去重並校驗設定存在
- DDNS 設定會校驗名稱、provider、正規化後的 IDN 網域、1 到 10 的重試次數以及所選 provider 必需的憑證；webhook 位址沿用通知 webhook 的 HTTP(S) 校驗與逾時策略，範本支援 `#ip#`、`#domain#`、`#type#`、`#record#`、`#access_id#` 與 `#access_secret#` 佔位符
- 透過網卡取得位址時，`ipv4_match` 與 `ipv6_match` 選擇可用位址：為空取第一個可用位址，`@1`、`@2`、`@3` 等取第 N 個可用位址，其他值作為正規表示式比對位址；序號超出範圍或正規沒有比對時回落到第一個可用位址，`@0` 視為無位址，儲存時拒絕無法編譯的正規表示式

### 站點設定

| 方法 | 路徑 | 說明 |
| --- | --- | --- |
| `GET` | `/api/v1/admin/settings` | 讀取站點與前端執行時設定 |
| `PUT` | `/api/v1/admin/settings` | 更新站點設定（含 `site_title`、`default_locale`、`public_homepage`、`disable_cartoon`、`reduce_motion` 等） |

### 通知與告警

| 方法 | 路徑 | 說明 |
| --- | --- | --- |
| `GET` | `/api/v1/admin/notifications/channels` | 列出通知管道（支援 Bark、Custom Webhook） |
| `POST` | `/api/v1/admin/notifications/channels` | 建立通知管道 |
| `PUT` | `/api/v1/admin/notifications/channels/{id}` | 更新通知管道 |
| `DELETE` | `/api/v1/admin/notifications/channels/{id}` | 刪除通知管道 |
| `POST` | `/api/v1/admin/notifications/channels/{id}/test` | 傳送測試通知 |
| `GET` | `/api/v1/admin/notifications/groups` | 列出通知分組 |
| `POST` | `/api/v1/admin/notifications/groups` | 建立通知分組 |
| `PUT` | `/api/v1/admin/notifications/groups/{id}` | 更新通知分組 |
| `DELETE` | `/api/v1/admin/notifications/groups/{id}` | 刪除通知分組 |
| `GET` | `/api/v1/admin/notifications/rules` | 列出告警規則 |
| `POST` | `/api/v1/admin/notifications/rules` | 建立告警規則 |
| `PUT` | `/api/v1/admin/notifications/rules/{id}` | 更新告警規則（含單條件與 `AND`/`OR` 組合共 10 種規則類型及啟停狀態） |
| `DELETE` | `/api/v1/admin/notifications/rules/{id}` | 刪除告警規則 |

## 自訂前端

`lanx-server` 支援透過設定指定自訂靜態前端目錄，或使用內建編譯產物：

- 將建置後的靜態資源放入設定指定的目錄即可覆蓋預設前端
- 前端所有資料請求均透過同源 `/api/v1/*` 完成，部署在反向代理後時需透傳 `Host` 與 `X-Forwarded-Proto`
