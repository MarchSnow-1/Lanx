# Agent Protocol and Service Monitoring

[English](protocol-agent_en-US.md) | [简体中文](protocol-agent_zh-Hans.md) | [繁體中文](protocol-agent_zh-Hant.md)

This page documents the report schema, report acknowledgements and action delivery, local service probes, and encrypted-DNS region/IP detection between `lanx-agent` and `lanx-server`

## 1. Report Data (`AgentReport`)

Optional fields use `serde(default)` and default to `null` or an empty array when omitted

| Field | Notes |
| --- | --- |
| `schema_version` | Protocol version, currently `1` |
| `agent_id` | 1-128 bytes, starts with alphanumeric, allows letters, digits, `.`, `_`, `-` |
| `hostname`, `os`, `arch`, `agent_version` | Host identity and software version |
| `os_name`, `os_version`, `cpu_model` | Optional host details (max 128, 128, 256 bytes respectively) |
| `region` | Optional region code, 2-8 uppercase ASCII letters or digits |
| `public_ip` | Optional public IP literal (from trace lookup) |
| `egress_ipv4`, `egress_ipv6` | Optional dual-stack egress IPv4 / IPv6 literals (from dual-stack trace lookups) |
| `timestamp_ms` | Unix timestamp in milliseconds when the snapshot was taken |
| `metrics` | CPU, memory/swap, disks, networks (including `mac_address`, `ipv4_addrs`, `ipv6_addrs`), `processes.total`, connections, load, uptime |
| `service_results` | Local service probe results, up to 256 entries |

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

## 2. Acknowledgements and Action Delivery (`ReportAck`)

The server never opens a reverse connection or sends control commands to the agent; service-monitoring targets are synced via `actions` and `actions_revision` in report acknowledgements:

- A successful report acknowledgement returns `ok: true`, `server_time_ms`, the enabled `actions` covering the agent (ascending by ID, max 256) and `actions_revision`
- Authentication and error acknowledgements return empty `actions` and `actions_revision: 0`
- On report failure, the agent closes the connection and retries with backoff; retries discard the old snapshot and collect fresh metrics and probes without replaying previous bytes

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

## 3. Service Targets and Local Probes

| Field | Notes |
| --- | --- |
| `id` / `name` | Service identifier (max 64 bytes) and display name (max 128 bytes) |
| `kind` | `http`, `https`, `tcp` or `icmp` |
| `target` | Probe target (max 512 bytes, no control characters) |
| `interval_seconds` | Probe interval, 5 to 86400 seconds |
| `timeout_ms` | Per-probe timeout, 500 to 30000 ms |

- Concurrency limits: at most 8 probe tasks running concurrently, system DNS lookups share at most 4 concurrent slots, and each target resolves up to 8 addresses
- HTTP(S): GET request, no redirects, proxy auto-detection disabled, 200-399 treated as success, reads status line and up to 16 KiB of headers only
- TCP / ICMP: TCP checks port connectivity; ICMP sends echo (requires OS support and permissions)
- Failure `message` comes from a fixed set: `invalid target`, `timeout`, `request failed`, `unexpected status`, `connect failed`, `resolve failed`, `icmp unavailable`, `icmp failed`

## 4. Region, Dual-Stack Egress IPs and Encrypted DNS

The agent resolves and queries `https://www.cloudflare.com/cdn-cgi/trace` over pure-IP encrypted DNS (DoH / DoT / DoQ) to obtain `region`, `public_ip` and dual-stack `egress_ipv4` / `egress_ipv6`:

- Runs once at startup and refreshes every 24 hours on success; failures keep the previous values and retry after 10 minutes
- Built-in resolvers include pure-IP endpoints from Cloudflare, Google Public DNS and Quad9 (including IPv6), with no system DNS, hosts file or plaintext fallback
- Agent config supports `region` (manual override; trace still runs for egress IPs) and `dns_resolvers` (max 32 entries: `https://IP[:port]/path`, `tls://IP[:port]`, `quic://IP[:port]`)

Related pages: [HTTP API and custom frontends](http-api_en-US.md), [Cross-building](cross-build_en-US.md)
