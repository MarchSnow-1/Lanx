# Cross-building

[English](cross-build_en-US.md) | [简体中文](cross-build_zh-Hans.md) | [繁體中文](cross-build_zh-Hant.md)

## Build and dev commands

| Command | Description |
| --- | --- |
| `npm run build` | Build `web/dist` first, then build release binaries for the host target into `dist/<target>/` |
| `npm run build:all` | Build every release target the host can produce, printing reasons for skipped or failed targets |
| `npm run dev` | Fast debug build (with `dev-quick-login` feature) and launch host server + one host `lanx-agent` |
| `npm run dev -- --wsl --tls` | Same as `npm run dev` with optional flags: `--wsl` launches an additional Linux `lanx-agent` in WSL against the host server, and `--tls` puts the Web listener behind a self-signed HTTPS certificate for browser passkey testing; use either flag alone or both together |

`scripts/build.mjs` release target matrix:

- Windows: `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc`
- Linux: `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu` (`cargo-zigbuild` + `zig`, glibc 2.17 baseline)
- macOS: `x86_64-apple-darwin`, `aarch64-apple-darwin` (linked on macOS hosts only)

## Compile-check matrix

[`scripts/check-cross.ps1`](../scripts/check-cross.ps1) and [`scripts/check-cross.sh`](../scripts/check-cross.sh) run `cargo check -p lanx-agent --no-default-features` for:

| Target |
| --- |
| `x86_64-unknown-linux-gnu` |
| `aarch64-unknown-linux-gnu` |
| `x86_64-unknown-linux-musl` |
| `aarch64-unknown-linux-musl` |
| `i686-unknown-linux-gnu` |
| `armv7-unknown-linux-gnueabihf` |
| `riscv64gc-unknown-linux-gnu` |
| `powerpc64le-unknown-linux-gnu` |
| `s390x-unknown-linux-gnu` |
| `x86_64-apple-darwin` |
| `aarch64-apple-darwin` |
| `x86_64-pc-windows-msvc` |
| `i686-pc-windows-msvc` |
| `aarch64-pc-windows-msvc` |
| `x86_64-unknown-freebsd` |

## Platform collection differences

- Base metrics (CPU, memory/swap, disks, networks, load, uptime, `processes.total`) and host details (`os_name`, `os_version`, `cpu_model`) come from `sysinfo`; unavailable fields are `null`
- TCP/UDP connection counts: Linux reads `/proc/net/{tcp,tcp6,udp,udp6}`, Windows uses `netstat2`, macOS and other targets return `null`
- Region, public IP and dual-stack egress IPs come from the encrypted-DNS Cloudflare trace (see [Agent protocol and service monitoring](protocol-agent_en-US.md)), independent of platform metric APIs

## Manual cross-building

Run `npm run build:web` to generate `web/dist` before building `lanx-server` (embedded at compile time)

With `cargo-zigbuild` (`zig` on `PATH`, or set `CARGO_ZIGBUILD` / `ZIG`):

```sh
npm run build:web
cargo zigbuild --release -p lanx-agent --target x86_64-unknown-linux-gnu.2.17
cargo zigbuild --release -p lanx-agent --target aarch64-unknown-linux-gnu.2.17
cargo zigbuild --release -p lanx-server --target x86_64-unknown-linux-gnu.2.17
cargo zigbuild --release -p lanx-server --target aarch64-unknown-linux-gnu.2.17
```

With `cross` (requires Docker, configured in `Cross.toml`):

```sh
npm run build:web
cross build --release -p lanx-agent --target aarch64-unknown-linux-gnu
cross build --release -p lanx-server --target aarch64-unknown-linux-gnu
```

With agent transport TLS disabled (`http://`, `ws://`, `tcp://` only; HTTPS probes return a fixed unavailable result):

```sh
rustup target add aarch64-unknown-linux-musl
cargo build --release -p lanx-agent --no-default-features --target aarch64-unknown-linux-musl
```

## Toolchain notes

- Default builds include C/assembly code from `rustls`/`ring` and bundled SQLite in `lanx-server`; even with the agent `tls` feature disabled, encrypted-DNS lookup still compiles `rustls`/`ring` and QUIC, so a target C/assembler toolchain is always required
- macOS targets can only be final-linked on macOS hosts; Windows targets are best built natively on Windows with MSVC
