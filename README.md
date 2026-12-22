<div align="center">
  <h1 align="center">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="web/public/lanx-dark.svg" />
      <source media="(prefers-color-scheme: light)" srcset="web/public/lanx-light.svg" />
      <img src="web/public/lanx-light.svg" alt="Lanx" width="220" />
    </picture>
  </h1>

  <p>
    A lightweight server agent written in <strong>Rust</strong>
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
> For security reasons, Lanx does not and will not provide features such as remote SSH or file transfer.
>
> If you need remote control capabilities, please choose another project to deploy.

## Overview

Lanx consists of two parts: Agent and Server:

- `lanx-agent` reads its configuration, collects host metrics, and reports them to the Server. It supports running HTTP/HTTPS/TCP/ICMP service probes based on the target list configured on the server, and uploads data at a configurable interval.

- `lanx-server` aggregates and stores the data reported by Agents, providing server monitoring, simple service alerting (custom UpTime), and related features.

The server only delivers the service probe target list for the reporting Agent in report acknowledgements; it never issues commands to Agent hosts or initiates connections to Agents.

## Installation

Release binaries are named `lanx-agent-<version>-<target>[.exe]` and `lanx-server-<version>-<target>[.exe]`.

### Linux / macOS

Bare run (interactive menu on TTY, usage guide when non-interactive):

```sh
curl -fsSL https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.sh | sudo sh
# or run locally (auto-detects binaries beside the script)
sudo sh ./install.sh
```

Server:

```sh
curl -fsSL https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.sh | sudo sh -s -- server
```

Agent (use the ID and token from the admin panel):

```sh
curl -fsSL https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.sh | sudo sh -s -- agent --server https://example.com:9529 --agent-id example-agent-01 --token '<example-token>'
```

- Install overwrites existing binaries and configs by default; pass `--keep-config` to preserve an existing config
- Pass `--allow-insecure` when an agent connects to a non-loopback `http://` / `ws://` / `tcp://` endpoint
- Language follows `--lang zh|en`, `LANX_LANG`, or system locale; commands copied from the WebUI pass `--lang zh` for Chinese pages and `--lang en` otherwise
- Auto-detects `systemd`, `OpenRC`, `runit`, and `SysVinit`, and persists to `/usr/local/bin/lanx`:

```sh
lanx status | start | stop | restart
lanx logs server   # or agent
lanx update        # keeps config and database, restarts services
lanx uninstall     # add --purge to remove config, data, logs and lanx
```

### Windows (PowerShell)

Server:

```powershell
$env:LANX_ROLE = 'server'; irm https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.ps1 -UseBasicParsing | iex
```

Agent:

```powershell
$env:LANX_ROLE = 'agent'; $env:LANX_SERVER = 'https://example.com:9528'; $env:LANX_AGENT_ID = 'example-agent-01'; $env:LANX_TOKEN = '<example-token>'; irm https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.ps1 -UseBasicParsing | iex
```

### Default paths

| Platform | Binary | Agent config | Server config |
| --- | --- | --- | --- |
| Linux | `/usr/local/bin` | `/etc/lanx/agent.toml` | `/etc/lanx/server.toml` (DB: `/var/lib/lanx/lanx.db`) |
| macOS | `/usr/local/bin` | `/etc/lanx/agent.toml` | `/usr/local/bin/server.toml` |
| Windows | `%LOCALAPPDATA%\Lanx` | `%ProgramData%\Lanx\agent.toml` | `%LOCALAPPDATA%\Lanx\server.toml` |

Use `--dir`/`-Dir` or `LANX_INSTALL_DIR` to change the install directory, and `--config`/`-Config` or `LANX_CONFIG` to change the config path.

First server install runs `lanx-server --init-config` and prints a random admin username and password once — log in and change the password right away.

See [scripts/install.sh](scripts/install.sh) and [scripts/install.ps1](scripts/install.ps1) for all options.

## Configuration and Running

Lanx reads configuration from `agent.toml` or `server.toml` in the program directory, or from the path specified by the `LANX_CONFIG` environment variable.

Agent accepts no command-line arguments; Server arguments can be viewed with `--help`.

- For `lanx-agent`, a non-empty `LANX_CONFIG` takes precedence; otherwise it uses `agent.toml` beside the executable, and if neither is found it tries the default path (`/etc/lanx/agent.toml` on Unix, `%ProgramData%\Lanx\agent.toml` on Windows). If no configuration file is found in any of these locations, it exits with an error.

- For `lanx-server`, a non-empty `LANX_CONFIG` takes precedence; otherwise it uses `server.toml` beside the executable, and if neither is found it tries the default path (`/etc/lanx/server.toml` on Unix, `%ProgramData%\Lanx\server.toml` on Windows). If no configuration file is found in any of these locations, it exits with an error.

Run `lanx-server --init-config [PATH]` to generate a minimal configuration file at the specified path. When no path is given, it prefers `LANX_CONFIG` and falls back to the platform default path (see above).

The configuration generated by `lanx-server --init-config [PATH]` binds WebUI on `127.0.0.1:9528` and Agent on `127.0.0.1:9529` by default, points SQLite to `lanx.db` beside the configuration file, and does not create an admin account automatically.

Run `lanx-server --create-account [--username <USER>]` to create the initial admin account when none exists (omitted username or password is generated randomly and printed once).

If admin credentials are not configured on the server, admin login returns 503.

Authenticated API endpoints are unavailable until `admin_username` and `admin_password_hash` are configured; public APIs remain available if `public_homepage = true` is enabled.

See [configs/agent.example.toml](configs/agent.example.toml) and [configs/server.example.toml](configs/server.example.toml) for all supported configuration options.

Supports SQLite (default) and MySQL; override `database` with `LANX_DATABASE_URL` and control background workers with `LANX_SERVER_ROLE=all|api|worker`. See [deploy/k8s/](deploy/k8s/README_en-US.md) for Kubernetes multi-replica deployment.

On first startup, `password_hash` is migrated into the database and removed if writable. Reset an existing admin password with `lanx-server --reset-password --username <USER>`.

## Building from Source

Requirements: Rust stable (edition 2024), Node.js ≥ 22, and pnpm ≥ 11 for building the frontend and release artifacts.

```sh
# Build the frontend and release binaries for the current host target
npm run build
```

Then check the build artifacts under `dist/<target>/`.

To build artifacts for other platforms, run `npm run build:all` to build all targets supported by the current host; artifacts are written to the same directory layout.

See [Cross-Building](docs/cross-build_en-US.md) for details.

When building `lanx-server` manually, `web/dist` must be built beforehand; using the build script generates it automatically.

## Performance

| Component | Platform | Binary | Idle Memory | Active Memory | Peak Memory | Handles / FDs |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| `lanx-server` | WSL2 (`x86_64-musl`) | 16.5 MiB | 5.4 MiB RSS | 6.5 MiB RSS | 24.2 MiB | 7 |
| `lanx-agent` | WSL2 (`x86_64-musl`) | 6.0 MiB | 6.0 MiB RSS | 6.3 MiB RSS | 11.3 MiB | 3 |
| `lanx-server` | Windows 11 (`msvc`) | 14.9 MiB | 7.8 MiB WS (1.4 MiB Private) | 8.6 MiB WS (1.6 MiB Private) | 26.9 MiB | 77 |
| `lanx-agent` | Windows 11 (`msvc`) | 4.3 MiB | 18.6 MiB WS (8.2 MiB Private) | 19.6 MiB WS (8.6 MiB Private) | 20.1 MiB | 244–246 |

Test conditions (Release builds with `aws-lc-rs` / `prefer-post-quantum`, loopback HTTP):

- **Idle**: `lanx-server` listening with no connected Agent and no login; `lanx-agent` connected with 0 service probes and a 30s report interval
- **Active**: 1 online Agent reporting every 5s with 3 local service probes (HTTP and TCP) on a 5s interval
- **Peak**: process lifetime peak (`VmHWM` on Linux, `PeakWorkingSet64` on Windows) from startup through active load; the server peak reflects the transient Argon2id allocation during dashboard login (`m=19 MiB`, concurrency capped at 2), immediately released afterward

Concurrent report ingestion reference (Windows 11 Release, SQLite WAL with 4 read-only connections, single-transaction ingest, 2s service snapshot cache, loopback HTTP, 5 service targets, 3-run median, 0 errors):

| Concurrent Agents | Throughput | p50 | p99 | Memory |
| ---: | ---: | ---: | ---: | ---: |
| 50 | 2,151 req/s | 24.0 ms | 31.1 ms | 11.5 MiB WS |
| 100 | 1,996 req/s | 42.0 ms | 59.1 ms | 13.2 MiB WS |
| 200 | 1,445 req/s | 118.8 ms | 158.7 ms | 16.2 MiB WS |
| 400 | 896 req/s | 382.6 ms | 530.8 ms | 18.1 MiB WS |

## Supported Platforms

| OS | Architectures | Notes |
| --- | --- | --- |
| Linux | `x86_64`, `aarch64`, `i686`, `armv7`, `riscv64gc`, `powerpc64le`, `s390x` | `glibc ≥ 2.17` (`gnu`) and static `musl` (`x86_64`, `aarch64`) |
| Windows | `x86_64`, `i686`, `aarch64` | Windows 10 / Windows Server 2016 or newer |
| macOS | `x86_64`, `aarch64` | Apple Silicon and Intel Macs |
| FreeBSD | `x86_64` | Prebuilt release binary available |

## Documentation

- [Documentation Hub](docs/README_en-US.md)
- [Usage Guide](docs/guide_en-US.md)
- [Agent Protocol & Service Monitoring](docs/protocol-agent_en-US.md)
- [Cross-Building](docs/cross-build_en-US.md)
- [HTTP API & Custom Frontend](docs/http-api_en-US.md)
- [Web UI & Admin Console](docs/ui_en-US.md)
- [Web Frontend README](web/README.md)

## Feedback

Feel free to report issues on [Issues](https://github.com/MarchSnow-1/Lanx/issues).

When reporting an issue, please include your operating system, program version, reproduction steps, and relevant logs or error output.

Before posting, please remove tokens, admin credentials, private keys, and other sensitive information, and do not post directly exploitable vulnerability details or unredacted configuration files in public issues.

## Acknowledgements

 - hamster1963: Lanx's built-in default Web dashboard is derived from [NezhaDash](https://github.com/hamster1963/nezha-dash) and [NezhaDash-v2](https://github.com/hamster1963/nezha-dash-v2) under the Apache-2.0 license.

 - [nezhahq/admin-frontend](https://github.com/nezhahq/admin-frontend): Referenced for the admin console layout and UI components.

 See [web/LICENSE](web/LICENSE) and [web/NOTICE.md](web/NOTICE.md) for other details.

## License

Lanx is licensed under the Apache License 2.0. See [LICENSE](LICENSE) for details.
