# Web UI and Admin Console

[English](ui_en-US.md) | [简体中文](ui_zh-Hans.md) | [繁體中文](ui_zh-Hant.md)

This document describes the routes, interactions, and privacy boundaries of the Lanx Web frontend and admin console.

## 1. Frontend Routes and Layout

| Route | Page | Description |
| --- | --- | --- |
| `/` | Home Overview | Server list, status cards, group filters, and live metrics |
| `/server/:id` | Server Detail | CPU, memory, disk, network history, and online history for a single server |
| `/network` | Network and Probes | Service probe status and latency view |
| `/login` | Sign In | Single-admin sign-in page |

- The header displays the `Lanx` brand; the footer displays `Lanx v<version> - GitHub`
- Language defaults to the browser locale and persists locally; the site default locale applies only before a visitor chooses a language
- Theme toggle switches directly on click with a circular reveal animation, or switches instantly when `reduce_motion` is enabled
- Signed-in admins can click the user icon in the header to open `/admin` directly or click `LogOut` to sign out
- Traffic and live speed metrics automatically filter out virtual and loopback interfaces, and label upload/download totals as since-boot

## 2. Admin Console Routes

All `/admin/*` routes are guarded and redirect to `/login` when unauthenticated:

| Route | Page | Description |
| --- | --- | --- |
| `/admin` | Servers | Agent list, create/delete, token rotation, install command, Machine Details dialog (one-click copy for egress IPs, NIC IPs, and MACs), and DDNS profile binding in the server edit dialog |
| `/admin/service` | Service Probes | HTTP/HTTPS/TCP/ICMP probe target configuration |
| `/admin/notification` | Notifications and Alerts | Bark / Custom Webhook channels, notification groups, visual `AND`/`OR` alert rule builder, and table-level enable switches |
| `/admin/ddns` | DDNS | DDNS profile list, create/edit, delete and batch delete, with provider-specific credentials, webhook fields, domains, IPv4/IPv6 switches, and maximum retry attempts |
| `/admin/server-group` | Server Groups | Group management and server assignment |
| `/admin/profile` | Profile | Update admin username and password |
| `/admin/settings` | Settings | Site title, default locale, public homepage toggle, `disable_cartoon`, `reduce_motion`, etc. |
| `/admin/settings/frontends` | Frontends | Custom frontend directory configuration |
| `/admin/settings/backup` | Backup | Placeholder page |
| `/admin/settings/database` | Database | Placeholder page |

- Uses a single-admin model and does not provide multi-user, tasks, NAT, WAF, API tokens, or OAuth pages
- The Machine Details dialog and admin panels support symmetrical width resizing

## 3. Privacy and Security Boundaries

- Public endpoints (`/api/v1/public/*`) and the unauthenticated frontend neither return nor display egress IPs, private NIC IPs, or MAC addresses; the signed-out machine detail page shows only the public note under the label Note, while signed-in pages show private and public notes separately and render an empty note as `-`
- Full network details are fetched only when authenticated via `/api/v1/admin/agents/{id}/detail` and shown in the admin Machine Details dialog
- DDNS management endpoints do not return write-only credentials (`access_secret`, `webhook_url`, `webhook_request_body`, `webhook_headers`); leaving those fields empty while editing keeps the stored values
