# Lanx 利用ガイド

[English](guide_en-US.md) | [简体中文](guide_zh-Hans.md) | [繁體中文](guide_zh-Hant.md) | [日本語](guide_ja-JP.md)

## 1. クイックデプロイ

### Server のインストール

Linux / macOS：

```sh
curl -fsSL https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.sh | sudo sh -s -- server
```

Windows（PowerShell）：

```powershell
$env:LANX_ROLE = 'server'; irm https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.ps1 -UseBasicParsing | iex
```

初回インストール時には `lanx-server --init-config` が自動実行され、ランダムな管理者ユーザー名とパスワードが一度だけ表示されます
ログイン後、セキュリティを高めるためにすぐ `/admin/profile` にアクセスしてパスワードを変更し、Passkey / TOTP を有効化してください

### Agent の追加とインストール

1. 管理コンソールにログインし、Agent の作成をクリックします
2. 管理コンソールからコピーしたインストールコマンドを対象ホストで実行するか、以下のコマンドを手動で実行します（各設定値は生成された内容に置き換えてください）：

```sh
curl -fsSL https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.sh | \
  sudo sh -s -- agent \
  --server https://example.com:9529 \
  --agent-id example-agent-01 \
  --token '<example-token>'
```

ループバック以外の平文 `http://` / `ws://` / `tcp://` に接続する場合は、非セキュアな接続を許可するため `--allow-insecure` を追加する必要があります

### 主な管理コマンド（Linux / macOS）

インストールスクリプトは `systemd`、`OpenRC`、`runit`、`SysVinit` を自動判別し、`/usr/local/bin/lanx` をインストールします：

```sh
lanx status
lanx start | stop | restart
lanx logs server   # または agent
lanx update        # 設定とデータベースを保持して再起動
lanx uninstall     # --purge を付けると設定、データ、ログ、lanx もまとめて削除
```

## 2. 待受アドレス、TLS、リバースプロキシ

初期設定ではローカルループバックのみを待ち受けます：

- `web_listen`：`127.0.0.1:9528`（WebUI、HTTP/WS レポート、管理 API）
- `http_listen` / `ws_listen` / `tcp_listen`：管理コンソールで個別に設定可能。空欄にすると対応する追加リスナーを無効化します
- `web_tls_cert` と `web_tls_key`：両方とも指定するか両方とも空欄にする必要があり、管理コンソールで変更後にプロセスを再起動すると反映されます

> `web_listen` または `web_tls_*` を変更した後は `lanx-server` の再起動が必要です。追加のレポートリスナー（HTTP / WS / TCP）は管理コンソールで保存すると新しいアドレスでホットリロードされます

Nginx リバースプロキシの例（WebUI + WebSocket）：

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

## 3. 手動設定時の Agent の主な設定項目

デフォルトの設定ファイルパス：Unix `/etc/lanx/agent.toml`（パーミッションは `0600` が必須）、Windows `%ProgramData%\Lanx\agent.toml`

すべてのフィールドは [configs/agent.example.toml](../configs/agent.example.toml) を参照してください。よく使うオプション項目は以下のとおりです：

| フィールド | デフォルト値 | 許容範囲 | 説明 |
| --- | --- | --- | --- |
| `interval_seconds` | `5` | 1–3600 | 収集とレポートの間隔（秒） |
| `timeout_seconds` | `5` | 1–60 | 1 回の接続・レポートのタイムアウト（秒） |
| `backoff_initial_seconds` | `1` | 1–60 | 初回再接続失敗後の待機秒数 |
| `backoff_max_seconds` | `10` | 1–3600、`backoff_initial_seconds` 以上 | 再接続バックオフ待機の上限秒数 |
| `backoff_multiplier` | `1.5` | 1.0–10.0 | 失敗ごとのバックオフ倍率（`1.0` で固定間隔） |
| `allow_insecure` | `false` | `true` / `false` | ループバック以外の平文 `http`/`ws`/`tcp` に接続する場合は有効化が必須 |
| `region` | 自動 | 2–8 桁の英大文字または数字 | リージョンコードを手動で上書き。空欄の場合は起動時および毎日 Cloudflare にリクエストして判定 |
| `ca_cert` | システムルート | PEM ファイルパス | 自己署名証明書環境で信頼する CA を指定 |

デフォルトのバックオフ系列は `1s → 2s → 3s → 5s → 8s → 10s` です。インストールスクリプトは `backoff_*` フィールドを書き込まず、未指定時はプログラム内のデフォルト値が適用されます

複数のレポート経路で自動フェイルオーバーを行う場合は、優先度順の `servers` リストを設定できます：

```toml
servers = [
  "https://example.com:9528",
  "wss://example.com:9528",
  "tcp://example.com:9531",
]
```

## 4. アップグレード、バックアップ、トラブルシューティング

### アップグレードとバックアップ

- Linux / macOS で `lanx update` を実行すると、データに影響を与えずに自動で更新・サービス再起動を行います
- 設定ファイル（`server.toml`）と SQLite データベース（Linux のデフォルトは `/var/lib/lanx/lanx.db`）を定期的にバックアップすることを推奨します

### 管理者パスワードの移行とリセット

- 初回起動時、`server.toml` に有効な `password_hash` / `admin_password_hash` が含まれ、データベースに管理者認証情報がまだない場合、`settings` テーブルへ自動移行し、設定ファイルが**書き込み可能**であれば `password_hash` 行のみを自動削除します。
- 読み取り専用マウント（Kubernetes `ConfigMap` など）では削除をスキップし、そのまま正常に起動します。
- パスワードを忘れた場合はリセットコマンドを実行します（**`--username` は必須**。省略時は終了コード `2` で拒否されます）：
  ```sh
  lanx-server --reset-password --username admin
  ```
  stdin から新パスワードを渡さない場合はランダムな強パスワードを 1 回だけ表示し、既存のログインセッションをすべて無効化します。

## 5. マルチレプリカ・Kubernetes（MySQL）デプロイ

- **データベース**：OpenSSL 不要の純 Rust MySQL コネクションプールアダプターを内蔵し、`mysql://user:pass@host:3306/lanx` をサポートします。Kubernetes `Secret` 経由で `LANX_DATABASE_URL` を設定すると `server.toml` の `database` を上書きできます。
- **セッションとリーダー選出**：管理者セッションは `admin_sessions` テーブルに永続化され（単機 SQLite の再起動維持・MySQL マルチレプリカ共有）、アラート評価と DDNS ワーカーは `worker_leases` で排他制御されます。
- **プロセスロール**：`LANX_SERVER_ROLE` は `all`（デフォルト）、`api`（バックグラウンドタスク無効）、`worker` を指定できます。
- **動的上報間隔とオフライン判定**：ロックフリー EMA 負荷に応じて上報間隔を `5s–60s` に伸縮し、「オフライン判定の連続未報告回数」（`offline_missed_reports`、デフォルト `3` 回、範囲 `2–50`）に連動してオフライン猶予期間を自動調整します。
- サンプルマニフェストは [`deploy/k8s/`](../deploy/k8s/README_en-US.md) を参照してください。

## 関連ドキュメント

- [ドキュメントハブ](README_ja-JP.md)
- [Agent プロトコルとサービス監視 (English)](protocol-agent_en-US.md)
- [HTTP API とカスタムフロントエンド (English)](http-api_en-US.md)
- [Web UI と管理コンソール](ui_ja-JP.md)
- [クロスビルド (English)](cross-build_en-US.md)
