# Agent 協定與服務監控

[English](protocol-agent_en-US.md) | [简体中文](protocol-agent_zh-Hans.md) | [繁體中文](protocol-agent_zh-Hant.md)

本頁說明 `lanx-agent` 與 `lanx-server` 之間的上報結構、確認與動作下發、本機服務探測以及加密 DNS region/IP 探測

## 1. 上報資料 (`AgentReport`)

可選欄位均使用 `serde(default)`，缺失時預設為 `null` 或空陣列

| 欄位 | 說明 |
| --- | --- |
| `schema_version` | 協定版本，目前為 `1` |
| `agent_id` | 1-128 位元組，字母或數字開頭，僅含字母、數字、`.`、`_`、`-` |
| `hostname`、`os`、`arch`、`agent_version` | 主機識別與軟體版本 |
| `os_name`、`os_version`、`cpu_model` | 可選主機詳情（分別上限 128、128、256 位元組） |
| `region` | 可選 region code，2-8 位大寫 ASCII 字母或數字 |
| `public_ip` | 可選公網 IP 字面值（來自 trace 探測） |
| `egress_ipv4`、`egress_ipv6` | 可選雙棧出口 IPv4 / IPv6 字面值（來自雙棧 trace 探測） |
| `timestamp_ms` | 採集時刻的 Unix 毫秒時間戳 |
| `metrics` | CPU、記憶體與 Swap、磁碟、網卡（含 `mac_address`、`ipv4_addrs`、`ipv6_addrs`）、`processes.total`、連線數、負載、執行時長 |
| `service_results` | 本機服務探測結果，最多 256 條 |

```json
{
  "schema_version": 1,
  "agent_id": "example-agent-01",
  "hostname": "example-host",
  "os": "linux",
  "arch": "x86_64",
  "agent_version": "0.1.0",
  "os_name": "Example Linux",
  "os_version": "example-1.0",
  "cpu_model": "Example CPU",
  "region": "EX",
  "public_ip": "192.0.2.10",
  "egress_ipv4": "192.0.2.10",
  "egress_ipv6": "2001:db8::10",
  "timestamp_ms": 1700000000000,
  "metrics": {
    "cpu": {"usage_percent": 12.5, "per_core_percent": [10.0, 15.0]},
    "memory": {"total_bytes": 8589934592, "used_bytes": 2147483648, "available_bytes": 6442450944, "swap_total_bytes": 0, "swap_used_bytes": 0},
    "disks": [{"name": "example-disk", "mount_point": "/", "total_bytes": 100000000000, "used_bytes": 40000000000, "available_bytes": 60000000000, "read_bytes": 1000000, "write_bytes": 2000000, "read_bytes_per_sec": 1024.0, "write_bytes_per_sec": 2048.0}],
    "networks": [{"interface": "example0", "rx_bytes": 10000, "tx_bytes": 20000, "rx_bytes_per_sec": 100.0, "tx_bytes_per_sec": 200.0, "mac_address": "02:00:00:00:00:01", "ipv4_addrs": ["192.0.2.10/24"], "ipv6_addrs": ["2001:db8::10/64"]}],
    "processes": {"total": 120},
    "connections": {"tcp": 12, "udp": 4},
    "load": {"one": 0.5, "five": 0.4, "fifteen": 0.3},
    "uptime_seconds": 86400
  },
  "service_results": [
    {"service_id": "svc-example-http", "ok": true, "latency_ms": 20, "checked_ms": 1700000000000, "message": null}
  ]
}
```

## 2. 上報確認與動作下發 (`ReportAck`)

服務端不向 agent 發起反向連線，也不下發任何控制指令；服務監控目標透過上報確認中的 `actions` 與 `actions_revision` 同步：

- 成功上報確認回傳 `ok: true`、`server_time_ms`、覆蓋目前 agent 的已啟用目標清單 `actions`（按 ID 升序，最多 256 條）及 `actions_revision`
- 認證確認與錯誤確認回傳空 `actions` 與 `actions_revision: 0`
- 上報失敗時，agent 關閉連線並按退避重試；重試會丟棄舊快照並重新採集指標與探測，不重放上次位元組

```json
{
  "ok": true,
  "server_time_ms": 1700000000000,
  "actions": [
    {"id": "svc-example-http", "name": "Example HTTP", "kind": "https", "target": "https://example.com/health", "interval_seconds": 60, "timeout_ms": 3000}
  ],
  "actions_revision": 1
}
```

## 3. 服務目標與本機探測

| 欄位 | 說明 |
| --- | --- |
| `id` / `name` | 服務識別（最多 64 位元組）與顯示名稱（最多 128 位元組） |
| `kind` | `http`、`https`、`tcp` 或 `icmp` |
| `target` | 探測目標（最多 512 位元組，無控制字元） |
| `interval_seconds` | 探測間隔，5 到 86400 秒 |
| `timeout_ms` | 單次逾時，500 到 30000 毫秒 |

- 並行上限：最多 8 個探測任務同時執行，系統 DNS 解析共享最多 4 個並行插槽，單目標最多解析 8 個位址
- HTTP(S)：GET 請求，不跟隨重新導向，停用代理，200-399 視為成功，僅讀取狀態列與最多 16 KiB 回應標頭
- TCP / ICMP：TCP 校驗連接埠連線，ICMP 傳送 echo（依賴作業系統權限與支援）
- 失敗 `message` 來自固定集合：`invalid target`、`timeout`、`request failed`、`unexpected status`、`connect failed`、`resolve failed`、`icmp unavailable`、`icmp failed`

## 4. region、雙棧出口 IP 與加密 DNS

agent 透過純 IP 加密 DNS（DoH / DoT / DoQ）解析並存取 `https://www.cloudflare.com/cdn-cgi/trace`，取得 `region`、`public_ip` 與雙棧 `egress_ipv4` / `egress_ipv6`：

- 啟動時探測一次，成功後每 24 小時重新整理；失敗保留舊值並在 10 分鐘後重試
- 內建解析器包含 Cloudflare、Google Public DNS 與 Quad9 的純 IP 端點（含 IPv6），不走系統 DNS、hosts 或明文回退
- 可在 agent 設定中設定 `region`（手動覆蓋，仍會執行 trace 以取得出口 IP）與 `dns_resolvers`（最多 32 項，支援 `https://IP[:port]/path`、`tls://IP[:port]`、`quic://IP[:port]`）

相關頁面：[HTTP API 與自訂前端](http-api_zh-Hant.md)、[交叉建置](cross-build_zh-Hant.md)
