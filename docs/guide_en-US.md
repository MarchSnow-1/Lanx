# Lanx Usage Guide

[English](guide_en-US.md) | [简体中文](guide_zh-Hans.md) | [繁體中文](guide_zh-Hant.md)

## 1. Quick Deployment

### Install Server

Linux / macOS:

```sh
curl -fsSL https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.sh | sudo sh -s -- server
```

Windows (PowerShell):

```powershell
$env:LANX_ROLE = 'server'; irm https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.ps1 -UseBasicParsing | iex
```

The first install automatically runs `lanx-server --init-config` and prints a random admin username and password once.
After signing in, visit `/admin/profile` right away to change the password and enable Passkey / TOTP for better security.

### Create and Install Agent

1. Sign in to the admin console and click Create Agent.
2. Run the copied command on the target host, or run the command below manually (replace the placeholders with the generated values):

```sh
curl -fsSL https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.sh | \
  sudo sh -s -- agent \
  --server https://example.com:9529 \
  --agent-id example-agent-01 \
  --token '<example-token>'
```

Add `--allow-insecure` when connecting to a non-loopback plaintext `http://`, `ws://`, or `tcp://` endpoint to allow insecure connections.

### Common Management Commands (Linux / macOS)

The installer detects `systemd`, `OpenRC`, `runit`, or `SysVinit` and installs `/usr/local/bin/lanx`:

```sh
lanx status
lanx start | stop | restart
lanx logs server   # or agent
lanx update        # keeps config and database, then restarts
lanx uninstall     # add --purge to remove config, data, logs, and lanx
```

## 2. Listen Addresses, TLS, and Reverse Proxy

A freshly initialized config listens on loopback only:

- `web_listen`: `127.0.0.1:9528` (WebUI, HTTP/WS reporting, and APIs)
- `http_listen` / `ws_listen` / `tcp_listen`: optional extra report listeners configured in the admin console; leave empty to disable
- `web_tls_cert` and `web_tls_key`: must both be set or both be empty; restart `lanx-server` after changing

> Changes to `web_listen` or `web_tls_*` require restarting `lanx-server`. Extra report listeners (HTTP / WS / TCP) reload dynamically on save.

Minimal Nginx reverse proxy example (WebUI + WebSocket):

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

## 3. Common Agent Options (Manual Config)

Default config paths: `/etc/lanx/agent.toml` on Unix (must be mode `0600`), `%ProgramData%\Lanx\agent.toml` on Windows.

See [configs/agent.example.toml](../configs/agent.example.toml) for all fields. Commonly tuned options:

| Field | Default | Range | Notes |
| --- | --- | --- | --- |
| `interval_seconds` | `5` | 1–3600 | Collection and report interval (seconds) |
| `timeout_seconds` | `5` | 1–60 | Per-operation connect/report timeout (seconds) |
| `backoff_initial_seconds` | `1` | 1–60 | Initial reconnect wait after failure (seconds) |
| `backoff_max_seconds` | `10` | 1–3600, at least `backoff_initial_seconds` | Maximum reconnect backoff wait (seconds) |
| `backoff_multiplier` | `1.5` | 1.0–10.0 | Multiplier per consecutive failure (`1.0` keeps a fixed wait) |
| `allow_insecure` | `false` | `true` / `false` | Required for non-loopback plaintext `http`/`ws`/`tcp` |
| `region` | auto | 2–8 uppercase letters or digits | Manual region override; when unset, detected via Cloudflare on each startup and daily |
| `ca_cert` | system roots | PEM path | Custom CA certificate for self-signed TLS |

The default reconnect backoff sequence is `1s → 2s → 3s → 5s → 8s → 10s`. The installer leaves `backoff_*` unset so the built-in defaults apply.

For automatic multi-channel failover, configure a priority-ordered `servers` list:

```toml
servers = [
  "https://example.com:9528",
  "wss://example.com:9528",
  "tcp://example.com:9531",
]
```

## 4. Upgrades, Backups, and Troubleshooting

### Upgrades & Backups

- On Linux / macOS, `lanx update` updates the binary and restarts the service without affecting your data.
- Back up `server.toml` and the SQLite database (`/var/lib/lanx/lanx.db` by default on Linux) regularly.

### Admin Password Migration & Reset

- On first startup, if `server.toml` contains a valid `password_hash` / `admin_password_hash` and the database does not yet store admin credentials, `lanx-server` writes them to the `settings` table and removes the `password_hash` line from the config file **if writable**.
- Read-only mounts (such as a Kubernetes `ConfigMap`) skip removal cleanly without failing startup.
- To reset a forgotten password (**`--username` is mandatory**; omitting it exits with code `2` and prints usage):
  ```sh
  lanx-server --reset-password --username admin
  ```
  When no password is piped via stdin, a strong random password is generated and printed once, and all existing sessions are cleared.

## 5. Multi-Replica & Kubernetes (MySQL) Deployment

- **Database**: Includes a pure-Rust pooled MySQL driver (no OpenSSL dependency) supporting `mysql://user:pass@host:3306/lanx`. Set `LANX_DATABASE_URL` (via a Kubernetes `Secret`) to override `database` in `server.toml`.
- **Sessions & Leader Election**: Admin sessions are stored in `admin_sessions` (survives single-node SQLite restarts and is shared across MySQL replicas). Background alert evaluation and DDNS workers coordinate via `worker_leases` so only one replica executes per tick.
- **Process Role**: `LANX_SERVER_ROLE` accepts `all` (default), `api` (serve traffic only, no background workers), or `worker`.
- **Adaptive Interval & Offline Threshold**: The server dynamically scales report intervals (`5s–60s`) with lock-free EMA load tracking; the `offline_missed_reports` setting (default `3`, range `2–20`) automatically scales the offline grace window.
- See [`deploy/k8s/`](../deploy/k8s/README_en-US.md) for a minimal manifest example.

## Related Documentation

- [Documentation Hub](README_en-US.md)
- [Agent Protocol & Service Monitoring](protocol-agent_en-US.md)
- [HTTP API & Custom Frontend](http-api_en-US.md)
- [Web UI & Admin Console](ui_en-US.md)
- [Cross-Building](cross-build_en-US.md)
