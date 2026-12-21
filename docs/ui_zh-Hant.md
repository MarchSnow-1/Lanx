# Web 介面與管理後台

[English](ui_en-US.md) | [简体中文](ui_zh-Hans.md) | [繁體中文](ui_zh-Hant.md)

本文件說明 Lanx Web 前端與管理後台的路由結構、互動行為與隱私邊界

## 1. 前台路由與版面

| 路由 | 頁面 | 說明 |
| --- | --- | --- |
| `/` | 首頁概覽 | 主機清單、狀態卡片、分組篩選與即時指標 |
| `/server/:id` | 主機詳情 | 單台主機的 CPU、記憶體、磁碟、網路歷史與行程/上線狀態 |
| `/network` | 網路與服務探測 | 服務探測狀態與延遲檢視 |
| `/login` | 登入頁 | 單管理員登入入口 |

- 頂欄顯示 `Lanx` 品牌標識；頁尾顯示 `Lanx v<version> - GitHub`
- 語言預設跟隨瀏覽器並在本機持久化，站點設定中的預設語言僅在訪客未手動選擇時生效
- 主題切換支援直接點擊觸發圓形擴散動畫；開啟 `reduce_motion` 後切換為即時生效
- 已登入管理員在頂欄可直接透過使用者圖示進入 `/admin`，或點擊 `LogOut` 登出
- 流量與即時速率統計自動過濾虛擬網卡與迴環介面，並標註自開機以來的累計上傳/下載量

## 2. 管理後台路由

所有 `/admin/*` 路由均受登入守衛保護，未登入時自動跳轉 `/login`：

| 路由 | 頁面 | 說明 |
| --- | --- | --- |
| `/admin` | 伺服器管理 | Agent 清單、新增/刪除、token 輪換、安裝指令、主機詳情彈窗（支援一鍵複製出口 IP、網卡 IP 與 MAC）以及伺服器編輯彈窗中的 DDNS 設定綁定 |
| `/admin/service` | 服務探測 | HTTP/HTTPS/TCP/ICMP 探測目標設定 |
| `/admin/notification` | 通知與告警 | Bark / Custom Webhook 管道設定、通知分組、視覺化 `AND`/`OR` 告警規則建構器與表格級啟停開關 |
| `/admin/ddns` | DDNS | DDNS 設定清單、新增/編輯、刪除與批次刪除，按 provider 填寫憑證與 webhook 欄位、網域、IPv4/IPv6 開關與最大重試次數 |
| `/admin/server-group` | 伺服器分組 | 分組管理與主機歸屬 |
| `/admin/profile` | 管理員資料 | 修改目前管理員使用者名稱與密碼 |
| `/admin/settings` | 站點設定 | 站點標題、預設語言、公開開關、`disable_cartoon`、`reduce_motion` 等 |
| `/admin/settings/frontends` | 前端管理 | 自訂前端目錄設定 |
| `/admin/settings/backup` | 備份 | 佔位頁面 |
| `/admin/settings/database` | 資料庫 | 佔位頁面 |

- 採用單管理員模型，不提供多使用者、定時任務、NAT、WAF、API Token 與 OAuth 相關頁面
- 主機詳情彈窗與管理面板支援對稱寬度調整

## 3. 隱私與安全邊界

- 公開介面（`/api/v1/public/*`）與未登入前台不回傳也不顯示出口 IP、內網網卡 IP 與 MAC 位址；未登入機器詳情頁只顯示公開備註（標籤為「備註」），登入後分別顯示私有備註與公開備註，空備註以 `-` 表示
- 完整網路詳情僅在管理員登入後透過 `/api/v1/admin/agents/{id}/detail` 取得並在後台「主機詳情」彈窗中顯示
- DDNS 管理介面不回傳寫入態憑證（`access_secret`、`webhook_url`、`webhook_request_body`、`webhook_headers`），編輯時這些欄位留空保留已存值
