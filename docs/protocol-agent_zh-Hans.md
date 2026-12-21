# Agent 协议与服务监控

[English](protocol-agent_en-US.md) | [简体中文](protocol-agent_zh-Hans.md) | [繁體中文](protocol-agent_zh-Hant.md)

本页说明 `lanx-agent` 与 `lanx-server` 之间的上报结构、确认与动作下发、本地服务探测以及加密 DNS region/IP 探测

## 1. 上报数据 (`AgentReport`)

可选字段均使用 `serde(default)`，缺失时默认为 `null` 或空数组

| 字段 | 说明 |
| --- | --- |
| `schema_version` | 协议版本，当前为 `1` |
| `agent_id` | 1-128 字节，字母或数字开头，仅含字母、数字、`.`、`_`、`-` |
| `hostname`、`os`、`arch`、`agent_version` | 主机标识与软件版本 |
| `os_name`、`os_version`、`cpu_model` | 可选主机详情（分别上限 128、128、256 字节） |
| `region` | 可选 region code，2-8 位大写 ASCII 字母或数字 |
| `public_ip` | 可选公网 IP 字面量（来自 trace 探测） |
| `egress_ipv4`、`egress_ipv6` | 可选双栈出口 IPv4 / IPv6 字面量（来自双栈 trace 探测） |
| `timestamp_ms` | 采集时刻的 Unix 毫秒时间戳 |
| `metrics` | CPU、内存与 Swap、磁盘、网卡（含 `mac_address`、`ipv4_addrs`、`ipv6_addrs`）、`processes.total`、连接数、负载、运行时长 |
| `service_results` | 本地服务探测结果，最多 256 条 |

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

## 2. 上报确认与动作下发 (`ReportAck`)

服务端不向 agent 发起反向连接，也不下发任何控制命令；服务监控目标通过上报确认中的 `actions` 与 `actions_revision` 同步：

- 成功上报确认返回 `ok: true`、`server_time_ms`、覆盖当前 agent 的已启用目标列表 `actions`（按 ID 升序，最多 256 条）及 `actions_revision`
- 认证确认与错误确认返回空 `actions` 与 `actions_revision: 0`
- 上报失败时，agent 关闭连接并按退避重试；重试会丢弃旧快照并重新采集指标与探测，不重放上次字节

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

## 3. 服务目标与本地探测

| 字段 | 说明 |
| --- | --- |
| `id` / `name` | 服务标识（最多 64 字节）与展示名称（最多 128 字节） |
| `kind` | `http`、`https`、`tcp` 或 `icmp` |
| `target` | 探测目标（最多 512 字节，无控制字符） |
| `interval_seconds` | 探测间隔，5 到 86400 秒 |
| `timeout_ms` | 单次超时，500 到 30000 毫秒 |

- 并发上限：最多 8 个探测任务同时运行，系统 DNS 解析共享最多 4 个并发槽位，单目标最多解析 8 个地址
- HTTP(S)：GET 请求，不跟随重定向，禁用代理，200-399 视为成功，仅读取状态行与最多 16 KiB 响应头
- TCP / ICMP：TCP 校验端口连接，ICMP 发送 echo（依赖操作系统权限与支持）
- 失败 `message` 来自固定集合：`invalid target`、`timeout`、`request failed`、`unexpected status`、`connect failed`、`resolve failed`、`icmp unavailable`、`icmp failed`

## 4. region、双栈出口 IP 与加密 DNS

agent 通过纯 IP 加密 DNS（DoH / DoT / DoQ）解析并访问 `https://www.cloudflare.com/cdn-cgi/trace`，获取 `region`、`public_ip` 与双栈 `egress_ipv4` / `egress_ipv6`：

- 启动时探测一次，成功后每 24 小时刷新；失败保留旧值并在 10 分钟后重试
- 内置解析器包含 Cloudflare、Google Public DNS 与 Quad9 的纯 IP 端点（含 IPv6），不走系统 DNS、hosts 或明文回退
- 可在 agent 配置中设置 `region`（手动覆盖，仍会运行 trace 以获取出口 IP）与 `dns_resolvers`（最多 32 项，支持 `https://IP[:port]/path`、`tls://IP[:port]`、`quic://IP[:port]`）

相关页面：[HTTP API 与自定义前端](http-api_zh-Hans.md)、[交叉构建](cross-build_zh-Hans.md)
