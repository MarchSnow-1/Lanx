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

## 関連ドキュメント

- [ドキュメントハブ](README_ja-JP.md)
- [Agent プロトコルとサービス監視 (English)](protocol-agent_en-US.md)
- [HTTP API とカスタムフロントエンド (English)](http-api_en-US.md)
- [Web UI と管理コンソール](ui_ja-JP.md)
- [クロスビルド (English)](cross-build_en-US.md)
