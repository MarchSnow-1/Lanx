# Kubernetes Multi-Replica Reference

[English](README_en-US.md) | [简体中文](README_zh-Hans.md) | [繁體中文](README_zh-Hant.md)

This directory provides a minimal stateless multi-replica Kubernetes manifest for `lanx-server` ([lanx-server.yaml](lanx-server.yaml)), backed by a shared MySQL database (8.0+ / TiDB / RDS):

1. **Config & Secret separation**:
   - Store non-sensitive settings in a `ConfigMap` mounted read-only at `/etc/lanx/server.toml`.
   - Store the database DSN in a `Secret` and override `database` via `LANX_DATABASE_URL`.
2. **Admin bootstrap & password reset**:
   - `lanx-server` does **not** auto-generate admin credentials on startup. On a fresh empty database, bootstrap once with `[admin]` (including an Argon2id `password_hash`) in config so it is persisted to the database.
   - `--reset-password` **only resets an existing admin account** (it refuses to create or rename an account) and **requires an explicit `--username`**:
     ```sh
     # Without stdin, a strong random password is generated and printed once
     kubectl exec -it deploy/lanx-server -- lanx-server --reset-password --username admin
     # Or pipe an explicit password via stdin
     printf 'your-strong-password\n' | kubectl exec -i deploy/lanx-server -- lanx-server --reset-password --username admin
     ```
   - Existing rows in `admin_sessions` are cleared immediately after reset.
3. **Load balancing & TLS**:
   - Terminate TLS at Ingress / LoadBalancer and run plain HTTP inside the cluster.
   - HTTP `/api/v1/report` keeps `Connection: close`, distributing traffic evenly across replicas.
   - Point `readinessProbe` and `livenessProbe` at `GET /api/v1/health` (pure async fast path).
4. **Background worker election**:
   - With `LANX_SERVER_ROLE=all`, all pods compete on `worker_leases` so only one replica runs alert evaluation and DDNS sync per tick.
   - Alternatively split into two Deployments: `LANX_SERVER_ROLE=api` for public traffic and a single-replica `LANX_SERVER_ROLE=worker` for background tasks.
