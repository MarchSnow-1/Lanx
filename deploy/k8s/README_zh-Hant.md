# Kubernetes 多副本部署參考

[English](README_en-US.md) | [简体中文](README_zh-Hans.md) | [繁體中文](README_zh-Hant.md)

本目錄提供一套最小的 `lanx-server` 無狀態多副本部署清單（[lanx-server.yaml](lanx-server.yaml)），配合共享 MySQL（8.0+ / TiDB / RDS）使用：

1. **設定與金鑰分離**：
   - 非敏感設定放在 `ConfigMap`（唯讀掛載 `/etc/lanx/server.toml`）；
   - 資料庫連線字串放在 `Secret`，透過 `LANX_DATABASE_URL` 環境變數覆蓋。
2. **管理員帳號初始化與密碼重設**：
   - `lanx-server` **不會**在啟動時自動產生管理員密碼；首次空庫部署需先透過帶 `[admin]` 的設定（含 Argon2id `password_hash`）啟動一次完成入庫。
   - `--reset-password` **僅用於重設已存在的管理員帳號**（不允許直接建立或重新命名帳號），且**必須明確指定 `--username`**：
     ```sh
     # 未從 stdin 傳入密碼時，會自動產生一次隨機強密碼並印出到終端
     kubectl exec -it deploy/lanx-server -- lanx-server --reset-password --username admin
     # 或明確指定密碼（避免出現在指令參數中）
     printf 'your-strong-password\n' | kubectl exec -i deploy/lanx-server -- lanx-server --reset-password --username admin
     ```
   - 重設後會立即清空 `admin_sessions` 中的全部舊工作階段。
3. **負載平衡與 TLS**：
   - 建議在 Ingress / LoadBalancer 終結 TLS，內部 Pod 走明文 HTTP；
   - HTTP `/api/v1/report` 保持 `Connection: close`，在 K8s Service 多副本間自然均勻分布；
   - `readinessProbe` / `livenessProbe` 指向 `GET /api/v1/health`（純非同步零阻塞快路徑）。
4. **背景任務選主**：
   - `LANX_SERVER_ROLE=all` 時所有 Pod 都會參與 `worker_leases` 租約搶占，同一時刻只有一個 Pod 執行告警評估與 DDNS 同步；
   - 也可以拆成兩組 Deployment：對外流量設 `LANX_SERVER_ROLE=api`，背景任務單副本設 `LANX_SERVER_ROLE=worker`。
