<div align="center">
  <h1 align="center">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="web/public/lanx-dark.svg" />
      <source media="(prefers-color-scheme: light)" srcset="web/public/lanx-light.svg" />
      <img src="web/public/lanx-light.svg" alt="Lanx" width="220" />
    </picture>
  </h1>

  <p>
    <strong>Rust</strong> で書かれた軽量サーバー監視エージェント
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
> セキュリティ上の理由から、Lanx はリモート SSH やファイル転送などの機能を提供しておらず、今後も提供する予定はありません。
>
> リモート操作機能が必要な場合は、別のプロジェクトを選択して導入してください。

## 概要

Lanx は Agent と Server の 2 つのコンポーネントで構成されています。

- `lanx-agent` は設定ファイルを読み込み、ホストのメトリクスを収集して Server に報告します。サーバー側で設定したターゲット一覧に基づく HTTP/HTTPS/TCP/ICMP サービスプローブを実行でき、設定可能な間隔でデータを送信します。

- `lanx-server` は Agent から報告されたデータを集約・保存し、サーバー監視やシンプルなサービスアラート（カスタム UpTime）などの機能を提供します。

サーバーはレポートの応答（Ack）でその Agent 向けのサービスプローブ対象一覧を配信するだけであり、Agent ホストへ任意のコマンドを発行したり、サーバーから Agent へ接続を開始したりすることはありません。

## インストール

リリースバイナリのファイル名は `lanx-agent-<version>-<target>[.exe]` および `lanx-server-<version>-<target>[.exe]` です。

### Linux / macOS

引数なしでの実行（TTY では対話メニュー、非対話環境では使用方法を表示）:

```sh
curl -fsSL https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.sh | sudo sh
# またはローカル実行（スクリプトと同じディレクトリのバイナリを自動検出）
sudo sh ./install.sh
```

Server:

```sh
curl -fsSL https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.sh | sudo sh -s -- server
```

Agent（管理画面で発行した ID とトークンを使用）:

```sh
curl -fsSL https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.sh | sudo sh -s -- agent --server https://example.com:9529 --agent-id example-agent-01 --token '<example-token>'
```

- インストール時は既定で既存のバイナリと設定ファイルを上書きします。既存の設定を保持したい場合は `--keep-config` を指定してください
- ループバック以外の `http://` / `ws://` / `tcp://` エンドポイントに接続する場合は `--allow-insecure` を指定してください
- 言語は `--lang zh|en`、`LANX_LANG`、またはシステムロケールに従います。WebUI からコピーしたコマンドは中国語ページでは `--lang zh`、それ以外では `--lang en` を付与します
- `systemd`、`OpenRC`、`runit`、`SysVinit` を自動検出し、`/usr/local/bin/lanx` に管理スクリプトを配置します:

```sh
lanx status | start | stop | restart
lanx logs server   # または agent
lanx update        # 設定とデータベースを保持してサービスを再起動
lanx uninstall     # --purge を付けると設定・データ・ログ・lanx も削除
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

### デフォルトパス

| プラットフォーム | バイナリ | Agent 設定 | Server 設定 |
| --- | --- | --- | --- |
| Linux | `/usr/local/bin` | `/etc/lanx/agent.toml` | `/etc/lanx/server.toml`（DB: `/var/lib/lanx/lanx.db`） |
| macOS | `/usr/local/bin` | `/etc/lanx/agent.toml` | `/usr/local/bin/server.toml` |
| Windows | `%LOCALAPPDATA%\Lanx` | `%ProgramData%\Lanx\agent.toml` | `%LOCALAPPDATA%\Lanx\server.toml` |

インストール先は `--dir`/`-Dir` または `LANX_INSTALL_DIR`、設定ファイルパスは `--config`/`-Config` または `LANX_CONFIG` で変更できます。

Server の初回インストール時には `lanx-server --init-config` が実行され、ランダムな管理者ユーザー名とパスワードが一度だけ表示されます。ログイン後すぐにパスワードを変更してください。

全オプションについては [scripts/install.sh](scripts/install.sh) および [scripts/install.ps1](scripts/install.ps1) を参照してください。

## 設定と実行

Lanx はプログラムディレクトリ内の `agent.toml` / `server.toml`、または環境変数 `LANX_CONFIG` で指定されたパスから設定を読み込みます。

Agent はコマンドライン引数を受け取りません。Server の引数は `--help` で確認できます。

- `lanx-agent`: 空でない `LANX_CONFIG` が最優先。次に実行ファイルと同じディレクトリの `agent.toml`、どちらもなければ既定パス（Unix: `/etc/lanx/agent.toml`、Windows: `%ProgramData%\Lanx\agent.toml`）を参照します。いずれにも存在しない場合はエラー終了します。

- `lanx-server`: 空でない `LANX_CONFIG` が最優先。次に実行ファイルと同じディレクトリの `server.toml`、どちらもなければ既定パス（Unix: `/etc/lanx/server.toml`、Windows: `%LOCALAPPDATA%\Lanx\server.toml`）を参照します。いずれにも存在しない場合はエラー終了します。

`lanx-server --init-config [PATH]` を実行すると、指定したパスに最小構成の設定ファイルを生成します。パス省略時は `LANX_CONFIG`、次にプラットフォームの既定パスが使用されます。

生成される設定では既定で WebUI を `127.0.0.1:9528`、Agent を `127.0.0.1:9529` にバインドし、設定ファイル横の `lanx.db` を SQLite データベースとして使用します。管理者アカウントは自動作成されません。

管理者アカウントが存在しない状態で `lanx-server --create-account [--username <USER>]` を実行すると初期アカウントを作成できます（ユーザー名・パスワード省略時はランダム生成され、一度だけ表示されます）。

管理者資格情報が未設定の場合、管理者ログインは 503 を返します。

`admin_username` と `admin_password_hash` を設定するまで認証必須の API は利用できません。`public_homepage = true` を有効にしている場合、公開 API は引き続き利用可能です。

全設定項目については [configs/agent.example.toml](configs/agent.example.toml) および [configs/server.example.toml](configs/server.example.toml) を参照してください。

データベースは SQLite（既定）と MySQL に対応し、`LANX_DATABASE_URL` で `database` を上書き、`LANX_SERVER_ROLE=all|api|worker` でバックグラウンドタスクを制御できます。Kubernetes マルチレプリカ構成は [deploy/k8s/](deploy/k8s/README_en-US.md) を参照してください

初回起動時に `password_hash` をデータベースへ移行し、書き込み可能な設定ファイルから削除します。既存管理者のパスワードリセットは `lanx-server --reset-password --username <USER>` を実行します

## ソースからのビルド

必要な環境: Rust stable (edition 2024)、フロントエンドおよびリリース成果物のビルドには Node.js ≥ 22 および pnpm ≥ 11。

```sh
# 現在のホストターゲット向けにフロントエンドとリリースバイナリをビルド
npm run build
```

ビルド成果物は `dist/<target>/` に出力されます。

他のプラットフォーム向け成果物は `npm run build:all` で現在のホストが対応する全ターゲットをビルドでき、同じディレクトリ構成で出力されます。

詳細は [クロスビルド (English)](docs/cross-build_en-US.md) を参照してください（開発者向けドキュメントは英語版のみ提供しています）。

`lanx-server` を手動でビルドする場合は、事前に `web/dist` をビルドしておく必要があります。ビルドスクリプトを使用すると自動的に生成されます。

## パフォーマンス

| コンポーネント | プラットフォーム | バイナリ | アイドル時メモリ | アクティブ時メモリ | ピークメモリ | ハンドル / FD |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| `lanx-server` | WSL2 (`x86_64-musl`) | 17.5 MiB | 6.3 MiB RSS | 8.0 MiB RSS | 25.1 MiB | 18 |
| `lanx-agent` | WSL2 (`x86_64-musl`) | 6.1 MiB | 6.1 MiB RSS | 6.3 MiB RSS | 11.4 MiB | 3–6 |
| `lanx-server` | Windows 11 (`msvc`) | 15.8 MiB | 9.4 MiB WS (3.2 MiB Private) | 10.3 MiB WS (3.5 MiB Private) | 28.5 MiB | 116–120 |
| `lanx-agent` | Windows 11 (`msvc`) | 4.3 MiB | 18.6 MiB WS (7.8 MiB Private) | 19.4 MiB WS (8.3 MiB Private) | 19.4 MiB | 242–251 |

テスト条件（Release ビルド、`aws-lc-rs` / `prefer-post-quantum` 有効、ループバック HTTP）:

- **アイドル時**: `lanx-server` は Agent 未接続・未ログインで待機、`lanx-agent` はサービスプローブ 0 件・報告間隔 30 秒で接続
- **アクティブ時**: オンライン Agent 1 台が 5 秒間隔で報告し、ローカルサービスプローブ 3 件（HTTP、TCP）を 5 秒間隔で実行
- **ピーク**: 起動からアクティブ負荷までのプロセス生存期間ピーク（Linux は `VmHWM`、Windows は `PeakWorkingSet64`）。サーバーのピークは管理画面ログイン時の Argon2id 一時割り当て（`m=19 MiB`、同時実行上限 2）を反映しており、処理後は即座に解放されます

同時スループット参考値（WSL2 `x86_64-musl` Release、`tokio` 非同期リスナー + SQLite WAL、ループバック HTTP、Agent 200 台、エラー 0 件）：

| シナリオ | 同時数 | スループット | p50 | p99 | メモリ |
| --- | ---: | ---: | ---: | ---: | ---: |
| `POST /api/v1/report` | 50 | 6,950 req/s | 7.0 ms | 21.2 ms | 24.1 MiB RSS |
| `POST /api/v1/report` | 100 | 6,775 req/s | 13.7 ms | 51.3 ms | 29.4 MiB RSS |
| `POST /api/v1/report` | 200 | 6,539 req/s | 28.1 ms | 99.3 ms | 33.6 MiB RSS |
| `POST /api/v1/report` | 500 | 6,565 req/s | 69.3 ms | 208.3 ms | 41.5 MiB RSS |
| `GET /api/v1/health` | 1,000 | 22,942 req/s | 36.5 ms | 134.9 ms | 19.3 MiB RSS |

## 対応プラットフォーム

| OS | アーキテクチャ | 備考 |
| --- | --- | --- |
| Linux | `x86_64`, `aarch64`, `i686`, `armv7`, `riscv64gc`, `powerpc64le`, `s390x` | `glibc ≥ 2.17` (`gnu`) および静的リンク `musl` (`x86_64`, `aarch64`) |
| Windows | `x86_64`, `i686`, `aarch64` | Windows 10 / Windows Server 2016 以降 |
| macOS | `x86_64`, `aarch64` | Apple Silicon および Intel Mac |
| FreeBSD | `x86_64` | ビルド済みリリースバイナリあり |

## ドキュメント

> 開発者向けドキュメント（クロスビルド、プロトコル、HTTP API）は英語版を参照してください。

- [ドキュメントハブ](docs/README_ja-JP.md)
- [利用ガイド](docs/guide_ja-JP.md)
- [Agent プロトコルとサービス監視 (English)](docs/protocol-agent_en-US.md)
- [クロスビルド (English)](docs/cross-build_en-US.md)
- [HTTP API とカスタムフロントエンド (English)](docs/http-api_en-US.md)
- [Web UI と管理画面](docs/ui_ja-JP.md)
- [Web フロントエンド README](web/README.md)

## フィードバック

不具合報告や提案は [Issues](https://github.com/MarchSnow-1/Lanx/issues) までお寄せください。

報告の際は、OS・バージョン・再現手順・関連ログやエラー出力を添えてください。

投稿前にトークン、管理者資格情報、秘密鍵などの機密情報を削除し、そのまま悪用できる脆弱性詳細やマスクしていない設定ファイルを公開 Issue に貼らないでください。

## 謝辞

- hamster1963: Lanx 組み込みのデフォルト Web ダッシュボードは Apache-2.0 ライセンスの下で [NezhaDash](https://github.com/hamster1963/nezha-dash) および [NezhaDash-v2](https://github.com/hamster1963/nezha-dash-v2) をベースにしています。

- [nezhahq/admin-frontend](https://github.com/nezhahq/admin-frontend): 管理画面のレイアウトおよび UI コンポーネントの参考にしています。

その他の詳細は [web/LICENSE](web/LICENSE) および [web/NOTICE.md](web/NOTICE.md) を参照してください。

## ライセンス

Lanx は Apache License 2.0 の下でライセンスされています。詳細は [LICENSE](LICENSE) を参照してください。
