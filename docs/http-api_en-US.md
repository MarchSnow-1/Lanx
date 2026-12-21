# Lanx HTTP API and Custom Frontends

[English](http-api_en-US.md) | [简体中文](http-api_zh-Hans.md) | [繁體中文](http-api_zh-Hant.md)

This document describes the `lanx-server` HTTP API, access control model, and custom frontend mounting.

## Configuration

`lanx-server` selects its configuration file in the following order:

1. Command-line `--config <PATH>`
2. Environment variable `LANX_CONFIG`
3. `server.toml` next to the executable
4. Platform default path (`/etc/lanx/server.toml` on Unix, `%ProgramData%\Lanx\server.toml` on Windows)

Run `lanx-server --init-config [PATH]` to generate a minimal configuration with a random admin username, Argon2id password hash, and default SQLite database path.

## Access Model

`lanx-server` uses a single-admin model:

- When `public_homepage = true`, `/api/v1/public/*` is accessible without login, subject to public rate limiting, and omits sensitive network fields such as egress IPs, private NIC IPs, and MAC addresses
- Public agent endpoints return only `public_note`; the private `note` is returned only by endpoints that require a session
- When `public_homepage = false`, public monitoring endpoints return `401`, leaving only `/api/v1/auth/*` accessible
- `/api/v1/agents*` and `/api/v1/admin/*` always require a valid admin session cookie

## Authentication and Session

| Method | Path | Description |
| --- | --- | --- |
| `GET` | `/api/v1/auth/methods` | Return the currently enabled sign-in methods |
| `POST` | `/api/v1/auth/login` | Verify username/password (Argon2id) together with any required Passkey and TOTP in one request, protected by login rate limiting, and issue an `HttpOnly` session cookie |
| `POST` | `/api/v1/auth/login/password` | Password step of staged sign-in: verify username and password (Argon2id), returning a short-lived `login_token` and `next` when more factors remain, or issuing a session cookie directly |
| `POST` | `/api/v1/auth/login/passkey` | Passkey step of staged sign-in: carry `login_token` (optional when password is not required) and the assertion, returning the next step or issuing a session cookie |
| `POST` | `/api/v1/auth/login/totp` | TOTP step of staged sign-in: carry the `login_token` from the previous step (optional when no earlier factor exists) and the 6-digit code, issuing a session cookie on success |
| `POST` | `/api/v1/auth/passkey/start` | Return WebAuthn request options for sign-in passkeys (challenge, rpId, allowCredentials) |
| `POST` | `/api/v1/auth/logout` | Revoke the current session and clear the cookie |
| `GET` | `/api/v1/auth/session` | Return current session status (`authenticated`) |
| `POST` | `/api/v1/dev/quick-login` | Available only when compiled with the `dev-quick-login` feature for local development sign-in |

When multiple authentication factors are required, sign-in proceeds in username/password, Passkey, TOTP order; intermediate steps return a `login_token` valid for 5 minutes and bound to the source IP, and the token carries the completion of each step into the next factor. With a single factor, `/api/v1/auth/login` can complete sign-in in one request

If admin credentials are not configured, login returns `503`.

## Ingest

Agents report metrics and probe results to `POST /api/v1/agent/report` (or the corresponding protocol path) with `Authorization: Bearer <token>`. See [Agent Protocol and Service Monitoring](protocol-agent_en-US.md).

## Public APIs

Available anonymously when `public_homepage = true`, subject to rate limiting:

| Method | Path | Description |
| --- | --- | --- |
| `GET` | `/api/v1/public/config` | Site title, default locale, theme, public flags, and frontend display settings (`disable_cartoon`, `reduce_motion`) |
| `GET` | `/api/v1/public/agents` | Public server list and latest status summary (includes `public_note`; omits the private note, egress IPs, private NIC IPs, and MACs) |
| `GET` | `/api/v1/public/agents/{id}` | Public details for a single server |
| `GET` | `/api/v1/public/agents/{id}/history` | Server metric history |
| `GET` | `/api/v1/public/agents/{id}/online-history` | Server online status history |
| `GET` | `/api/v1/public/agents/{id}/traffic` | Server traffic statistics |
| `GET` | `/api/v1/public/agents/{id}/service-series` | Per-minute service latency series for the last 24 hours, limited to guest-visible servers and applicable services |
| `GET` | `/api/v1/public/services` | Public service probe list and status |

## Authenticated Monitoring APIs

Mirror the public monitoring endpoints and require an admin session cookie, used in private mode or by the admin UI:

| Method | Path | Description |
| --- | --- | --- |
| `GET` | `/api/v1/agents` | Server list |
| `GET` | `/api/v1/agents/{id}/history` | Server metric history |
| `GET` | `/api/v1/agents/{id}/online-history` | Server online status history |
| `GET` | `/api/v1/agents/{id}/traffic` | Server traffic statistics |
| `GET` | `/api/v1/agents/{id}/service-series` | Per-minute service latency series for the last 24 hours, including servers hidden from guests |
| `GET` | `/api/v1/services` | Service probe list and status, including servers hidden from guests |

## Admin APIs

All admin endpoints require an admin session cookie:

### Admin Profile

| Method | Path | Description |
| --- | --- | --- |
| `GET` | `/api/v1/admin/profile` | Read current admin username |
| `PUT` | `/api/v1/admin/profile` | Update admin username or password (verifies current password before computing a new Argon2id hash) |

### Agent Management and Machine Details

| Method | Path | Description |
| --- | --- | --- |
| `GET` | `/api/v1/admin/agents` | List all configured agents |
| `POST` | `/api/v1/admin/agents` | Create an agent and generate an initial token |
| `PUT` | `/api/v1/admin/agents/{id}` | Update agent metadata such as name, private note, public note, group, display order, and DDNS bindings |
| `DELETE` | `/api/v1/admin/agents/{id}` | Delete an agent |
| `POST` | `/api/v1/admin/agents/{id}/rotate-token` | Rotate an agent token |
| `GET` | `/api/v1/admin/agents/{id}/install` | Get install command with current server URL and token |
| `GET` | `/api/v1/admin/agents/{id}/detail` | Read full machine network details (egress IPv4/IPv6, per-NIC IPs, and MAC addresses) |

### Server Groups

| Method | Path | Description |
| --- | --- | --- |
| `GET` | `/api/v1/admin/groups` | List server groups |
| `POST` | `/api/v1/admin/groups` | Create or update a server group |
| `POST` | `/api/v1/admin/groups/delete` | Delete a server group |

### Service Probes

| Method | Path | Description |
| --- | --- | --- |
| `GET` | `/api/v1/admin/services` | List service probe targets |
| `POST` | `/api/v1/admin/services` | Create a service probe target |
| `PUT` | `/api/v1/admin/services/{id}` | Update a service probe target |
| `DELETE` | `/api/v1/admin/services/{id}` | Delete a service probe target |

### DDNS

| Method | Path | Description |
| --- | --- | --- |
| `GET` | `/api/v1/admin/ddns` | List DDNS profiles; `access_secret`, `webhook_url`, `webhook_request_body`, and `webhook_headers` are not returned |
| `GET` | `/api/v1/admin/ddns/providers` | List supported providers: `webhook`, `cloudflare`, `tencentcloud`, `he` |
| `POST` | `/api/v1/admin/ddns` | Create or update a DDNS profile (an `id` updates the existing profile; empty write-only credentials keep their stored values on update) |
| `POST` | `/api/v1/admin/ddns/batch-delete` | Batch delete DDNS profiles and clear their agent bindings |
| `POST` | `/api/v1/admin/ddns/{id}/delete` | Delete one DDNS profile and clear its agent bindings |

- The background worker scans every 15 seconds, reads the latest reported egress IPv4 and IPv6 addresses of agents with DDNS enabled, and updates the A or AAAA records selected by each profile; a missing address deletes the corresponding record, while HE clears the record with a loopback address; an unchanged desired state is updated once, and failures are retried with backoff up to the profile's maximum retry count
- The `enable_ddns` and `ddns_profiles` fields of the agent metadata API control bindings: `ddns_profiles` is a list of DDNS profile identifiers, deduplicated in order and checked for existence on update
- DDNS profiles validate the name, provider, normalized IDN domains, retry count from 1 to 10, and the credentials required by the selected provider; webhook URLs use the same HTTP(S) validation and timeout policy as notification webhooks, and templates support the `#ip#`, `#domain#`, `#type#`, `#record#`, `#access_id#`, and `#access_secret#` placeholders
- When an address comes from a network interface, `ipv4_match` and `ipv6_match` select among usable addresses: an empty rule picks the first usable address, `@1`, `@2`, `@3` and similar pick the Nth usable address, and any other value is a regular expression matched against addresses; an out-of-range index or a regex with no match falls back to the first usable address, `@0` yields no address, and saving rejects regular expressions that fail to compile

### Site Settings

| Method | Path | Description |
| --- | --- | --- |
| `GET` | `/api/v1/admin/settings` | Read site and frontend runtime settings |
| `PUT` | `/api/v1/admin/settings` | Update site settings (`site_title`, `default_locale`, `public_homepage`, `disable_cartoon`, `reduce_motion`, etc.) |

### Notifications and Alerts

| Method | Path | Description |
| --- | --- | --- |
| `GET` | `/api/v1/admin/notifications/channels` | List notification channels (Bark, Custom Webhook) |
| `POST` | `/api/v1/admin/notifications/channels` | Create a notification channel |
| `PUT` | `/api/v1/admin/notifications/channels/{id}` | Update a notification channel |
| `DELETE` | `/api/v1/admin/notifications/channels/{id}` | Delete a notification channel |
| `POST` | `/api/v1/admin/notifications/channels/{id}/test` | Send a test notification |
| `GET` | `/api/v1/admin/notifications/groups` | List notification groups |
| `POST` | `/api/v1/admin/notifications/groups` | Create a notification group |
| `PUT` | `/api/v1/admin/notifications/groups/{id}` | Update a notification group |
| `DELETE` | `/api/v1/admin/notifications/groups/{id}` | Delete a notification group |
| `GET` | `/api/v1/admin/notifications/rules` | List alert rules |
| `POST` | `/api/v1/admin/notifications/rules` | Create an alert rule |
| `PUT` | `/api/v1/admin/notifications/rules/{id}` | Update an alert rule (10 single or `AND`/`OR` composite rule types, plus enable/disable state) |
| `DELETE` | `/api/v1/admin/notifications/rules/{id}` | Delete an alert rule |

## Custom Frontends

`lanx-server` supports serving a custom static frontend directory or using the embedded build:

- Place built static assets in the configured directory to override the default frontend
- All frontend data requests use same-origin `/api/v1/*`; when behind a reverse proxy, forward `Host` and `X-Forwarded-Proto`
