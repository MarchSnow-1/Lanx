# Kubernetes 多副本部署参考

[English](README_en-US.md) | [简体中文](README_zh-Hans.md) | [繁體中文](README_zh-Hant.md)

本目录提供一套最小的 `lanx-server` 无状态多副本部署清单（[lanx-server.yaml](lanx-server.yaml)），配合共享 MySQL（8.0+ / TiDB / RDS）使用：

1. **配置与密钥分离**：
   - 非敏感配置放在 `ConfigMap`（只读挂载 `/etc/lanx/server.toml`）；
   - 数据库连接串放在 `Secret`，通过 `LANX_DATABASE_URL` 环境变量覆盖。
2. **管理员账号初始化与密码重置**：
   - `lanx-server` **不会**在启动时自动生成管理员密码；首次空库部署需先通过带 `[admin]` 的配置（含 Argon2id `password_hash`）启动一次完成入库。
   - `--reset-password` **仅用于重置已存在的管理员账号**（不允许直接创建或重命名账号），且**必须显式指定 `--username`**：
     ```sh
     # 未从 stdin 传入密码时，会自动生成一次随机强密码并打印到终端
     kubectl exec -it deploy/lanx-server -- lanx-server --reset-password --username admin
     # 或显式指定密码（避免出现在命令参数里）
     printf 'your-strong-password\n' | kubectl exec -i deploy/lanx-server -- lanx-server --reset-password --username admin
     ```
   - 重置后会立即清空 `admin_sessions` 中的全部旧会话。
3. **负载均衡与 TLS**：
   - 建议在 Ingress / LoadBalancer 终结 TLS，内部 Pod 走明文 HTTP；
   - HTTP `/api/v1/report` 保持 `Connection: close`，在 K8s Service 多副本间天然均匀分布；
   - `readinessProbe` / `livenessProbe` 指向 `GET /api/v1/health`（纯异步零阻塞快路径）。
4. **后台任务选主**：
   - `LANX_SERVER_ROLE=all` 时所有 Pod 都会参与 `worker_leases` 租约抢占，同一时刻只有一个 Pod 执行告警评估与 DDNS 同步；
   - 也可以拆成两组 Deployment：对外流量设 `LANX_SERVER_ROLE=api`，后台任务单副本设 `LANX_SERVER_ROLE=worker`。
