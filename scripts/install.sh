#!/bin/sh
# lanx-installer-self
# Lanx 通用安装与管理脚本：支持主流 Linux（Debian/Ubuntu、RHEL/CentOS/Alma/Rocky、Fedora、Arch、openSUSE、Alpine、Void 等）与 macOS
# 自动识别 init/任务管理器（systemd、OpenRC、runit、SysVinit），在未检测到托管环境时退回为仅安装二进制与配置并给出手动启动指引
# 二进制来源支持本地同目录预编译文件（--local 或脚本旁自动识别，跳过安装目录自身）与 GitHub Release（严格校验 SHA256SUMS）
# 所有安装命令默认覆盖已有二进制与配置（无需传 --force）；如需保留现有配置请传 --keep-config；update 子命令始终保留现有配置与数据库并仅原子替换二进制与重启服务
# 裸执行脚本（无参数）：交互终端下进入中文/英文菜单引导，非交互环境下打印裸执行与管理指引
# 执行安装或更新后脚本会持久化到 ${INSTALL_DIR}/lanx（默认 /usr/local/bin/lanx），后续可直接使用 lanx status/start/stop/restart/logs/update/install/uninstall 管理
# 环境变量：LANX_LANG（zh/en，未设置时按系统 locale 自动识别）、LANX_VERSION、LANX_BASE_URL、LANX_SCRIPT_URL、LANX_INSTALL_DIR、LANX_CONFIG、LANX_DATA_DIR、LANX_LOG_DIR、LANX_USER、LANX_SERVER、LANX_SERVERS、LANX_AGENT_ID、LANX_TOKEN、LANX_ROLE、LANX_ALLOW_INSECURE
#
# Universal Lanx installer and manager for mainstream Linux distributions (Debian/Ubuntu, RHEL/CentOS/Alma/Rocky, Fedora, Arch, openSUSE, Alpine, Void and more) and macOS
# Automatically detects the init/service manager (systemd, OpenRC, runit, SysVinit), falling back to binary-and-config installation with a manual startup command when none is present
# Binary sources support local prebuilt files beside the script (--local or auto-detection while skipping the install directory itself) and GitHub Releases (with strict SHA256SUMS verification)
# Install commands overwrite existing binaries and configurations by default (no --force needed); pass --keep-config to preserve an existing config; update always preserves config and database while atomically replacing the binary and restarting the service
# Running the script bare (with no arguments) opens an interactive menu on a TTY or prints usage and bare-run guidance when non-interactive
# After installing or updating, the script persists itself to ${INSTALL_DIR}/lanx (default /usr/local/bin/lanx) for ongoing management via lanx status/start/stop/restart/logs/update/install/uninstall
# Environment overrides: LANX_LANG (zh/en, auto-detected from locale when unset), LANX_VERSION, LANX_BASE_URL, LANX_SCRIPT_URL, LANX_INSTALL_DIR, LANX_CONFIG, LANX_DATA_DIR, LANX_LOG_DIR, LANX_USER, LANX_SERVER, LANX_SERVERS, LANX_AGENT_ID, LANX_TOKEN, LANX_ROLE, LANX_ALLOW_INSECURE

set -eu

REPO_SLUG="MarchSnow-1/Lanx"
DEFAULT_SCRIPT_URL="https://raw.githubusercontent.com/${REPO_SLUG}/main/scripts/install.sh"

normalize_lang() {
    case "${1:-}" in
        zh*|ZH*|Zh*|zH*) printf 'zh' ;;
        *) printf 'en' ;;
    esac
}

detect_initial_lang() {
    if [ -n "${LANX_LANG:-}" ]; then
        normalize_lang "$LANX_LANG"
        return 0
    fi
    _loc="${LC_ALL:-${LC_MESSAGES:-${LANG:-}}}"
    case "$_loc" in
        zh*|ZH*) printf 'zh' ;;
        *) printf 'en' ;;
    esac
}

SCRIPT_LANG=$(detect_initial_lang)

ACTION=""
ROLE="${LANX_ROLE:-}"
INSTALL_DIR="${LANX_INSTALL_DIR:-/usr/local/bin}"
CONFIG_PATH="${LANX_CONFIG:-}"
DATA_DIR="${LANX_DATA_DIR:-/var/lib/lanx}"
LOG_DIR="${LANX_LOG_DIR:-/var/log/lanx}"
RUN_USER="${LANX_USER:-}"
SERVER_URL="${LANX_SERVER:-}"
SERVERS_LIST="${LANX_SERVERS:-}"
AGENT_ID="${LANX_AGENT_ID:-}"
TOKEN="${LANX_TOKEN:-}"
VERSION="${LANX_VERSION:-}"
BASE_URL="${LANX_BASE_URL:-}"
SCRIPT_URL="${LANX_SCRIPT_URL:-$DEFAULT_SCRIPT_URL}"
ALLOW_INSECURE_DOWNLOAD="${LANX_ALLOW_INSECURE:-0}"
AGENT_ALLOW_INSECURE=0
BIN_OVERRIDE=""
USE_LOCAL=0
KEEP_CONFIG=0
SKIP_CHECKSUM=0
INSTALL_SERVICE=1
START_SERVICE=1
AUTO_UPDATE="${LANX_AUTO_UPDATE:-0}"
PURGE=0
DRY_RUN=0
TMP_DIR=""
TMP_FILE=""
ECHO_RESTORE=0
REPLY_VALUE=""
SCRIPT_FILE=""
SCRIPT_DIR=""

has_tty() {
    (: < /dev/tty) 2>/dev/null
}

cleanup() {
    if [ "$ECHO_RESTORE" = "1" ]; then
        stty echo < /dev/tty 2>/dev/null || true
    fi
    if [ -n "$TMP_FILE" ] && [ -e "$TMP_FILE" ]; then
        rm -f "$TMP_FILE"
    fi
    if [ -n "$TMP_DIR" ] && [ -d "$TMP_DIR" ]; then
        rm -rf "$TMP_DIR"
    fi
}
trap cleanup EXIT

say() {
    if [ "$SCRIPT_LANG" = "zh" ]; then
        printf '[lanx] %s\n' "$1"
    else
        printf '[lanx] %s\n' "$2"
    fi
}

warn() {
    if [ "$SCRIPT_LANG" = "zh" ]; then
        printf '[lanx] 警告：%s\n' "$1" >&2
    else
        printf '[lanx] warning: %s\n' "$2" >&2
    fi
}

die() {
    if [ "$SCRIPT_LANG" = "zh" ]; then
        printf '[lanx] 错误：%s\n' "$1" >&2
    else
        printf '[lanx] error: %s\n' "$2" >&2
    fi
    exit 1
}

read_value() {
    _prompt_zh="$1"
    _prompt_en="$2"
    _secret="${3:-0}"
    REPLY_VALUE=""
    if ! has_tty; then
        return 0
    fi
    if [ "$SCRIPT_LANG" = "zh" ]; then
        printf '[lanx] %s ' "$_prompt_zh" > /dev/tty
    else
        printf '[lanx] %s ' "$_prompt_en" > /dev/tty
    fi
    if [ "$_secret" = "1" ]; then
        if stty -echo < /dev/tty 2>/dev/null; then
            ECHO_RESTORE=1
        fi
        IFS= read -r REPLY_VALUE < /dev/tty || true
        if [ "$ECHO_RESTORE" = "1" ]; then
            stty echo < /dev/tty 2>/dev/null || true
            ECHO_RESTORE=0
            printf '\n' > /dev/tty
        fi
    else
        IFS= read -r REPLY_VALUE < /dev/tty || true
    fi
}

detect_script_file() {
    case "${0:-}" in
        ""|-|sh|-sh|bash|-bash|ash|-ash|dash|-dash|zsh|-zsh|/dev/fd/*|/proc/self/fd/*)
            return 1
            ;;
    esac
    if [ -f "$0" ] && [ -r "$0" ] && grep -q '^# lanx-installer-self$' "$0" 2>/dev/null; then
        _dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
        SCRIPT_DIR="$_dir"
        SCRIPT_FILE="${_dir}/$(basename -- "$0")"
        return 0
    fi
    return 1
}

usage() {
    if [ "$SCRIPT_LANG" = "zh" ]; then
        cat <<'EOF'
Lanx 安装与管理脚本

裸执行：
  sudo sh ./install.sh
  curl -fsSL https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.sh | sudo sh

安装（默认覆盖已有配置，加 --keep-config 保留）：
  install.sh server [选项]
  install.sh agent --server URL --agent-id ID --token TOKEN [选项]

管理（安装后持久化为 /usr/local/bin/lanx）：
  lanx                          进入交互菜单
  lanx status [server|agent]    查看状态
  lanx start|stop|restart       启停/重启服务
  lanx logs [server|agent]      查看日志
  lanx update [server|agent]    更新二进制（保留配置）
  lanx uninstall [--purge]      卸载（--purge 删配置与数据）

常用选项：
  --lang zh|en           界面语言（默认按 LANX_LANG / locale 识别）
  --keep-config          安装时保留已有配置
  --local                仅使用本地二进制
  --bin FILE             指定二进制路径
  --version TAG          指定 Release 版本
  --allow-insecure       agent 写入 allow_insecure = true
  --dir DIR              安装目录（默认 /usr/local/bin）
  --config FILE          配置路径（默认 /etc/lanx/{server,agent}.toml）
  --user USER            运行用户（Linux 默认 lanx）
  --no-service           不注册系统服务
  --no-start             注册后不立即启动
  --auto-update          启用每日自动更新（systemd timer / cron）
  --no-auto-update       关闭并移除自动更新任务
  --dry-run              仅预览操作
  -h, --help             显示帮助
EOF
    else
        cat <<'EOF'
Lanx Installer & Manager

Bare run:
  sudo sh ./install.sh
  curl -fsSL https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.sh | sudo sh

Install (overwrites existing config by default; pass --keep-config to keep):
  install.sh server [options]
  install.sh agent --server URL --agent-id ID --token TOKEN [options]

Manage (persisted at /usr/local/bin/lanx):
  lanx                          Interactive menu
  lanx status [server|agent]    Show status
  lanx start|stop|restart       Control service
  lanx logs [server|agent]      Follow logs
  lanx update [server|agent]    Update binary (keeps config)
  lanx uninstall [--purge]      Uninstall (--purge removes config and data)

Options:
  --lang zh|en           Output language (auto-detected from LANX_LANG / locale)
  --keep-config          Preserve existing config on install
  --local                Use local binary only
  --bin FILE             Explicit binary path
  --version TAG          Specific Release tag
  --allow-insecure       Write allow_insecure = true for agent
  --dir DIR              Install directory (default /usr/local/bin)
  --config FILE          Config path (default /etc/lanx/{server,agent}.toml)
  --user USER            Service user (default lanx on Linux)
  --no-service           Skip service registration
  --no-start             Do not start after registering
  --auto-update          Enable daily auto-update (systemd timer / cron)
  --no-auto-update       Disable and remove auto-update job
  --dry-run              Preview actions only
  -h, --help             Show this help
EOF
    fi
}

reject_control_chars() {
    _label="$1"
    _val="$2"
    _lf='
'
    _cr=$(printf '\r')
    case "$_val" in
        *"$_lf"*|*"$_cr"*)
            die "$_label 不能包含换行符" "$_label must not contain newlines"
            ;;
    esac
}

require_value() {
    if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        die "参数 $1 缺少值" "missing value for $1"
    fi
}

toml_escape() {
    printf '%s' "$1" | awk '
        BEGIN { ORS = "" }
        {
            if (NR > 1) { printf "\\n" }
            gsub(/\\/, "\\\\")
            gsub(/"/, "\\\"")
            gsub(/\t/, "\\t")
            print
        }
    '
}

sh_dquote_escape() {
    printf '%s' "$1" | awk '
        BEGIN { ORS = "" }
        {
            gsub(/\\/, "\\\\")
            gsub(/"/, "\\\"")
            gsub(/\$/, "\\$")
            gsub(/`/, "\\`")
            print
        }
    '
}

file_sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | awk '{print $1}'
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | awk '{print $1}'
    elif command -v openssl >/dev/null 2>&1; then
        openssl dgst -sha256 "$1" | awk '{print $NF}'
    else
        return 1
    fi
}

run_cmd() {
    if [ "$DRY_RUN" = "1" ]; then
        printf '[dry-run]'
        for _arg in "$@"; do
            printf ' %s' "$_arg"
        done
        printf '\n'
        return 0
    fi
    "$@"
}

download() {
    _url="$1"
    _dest="$2"
    # https 地址下用 curl 的协议限制防止重定向降级到 http；wget 分支依赖调用前的 URL 校验
    # Restrict curl to https on https URLs to block downgrade redirects; wget relies on the prior URL check
    if command -v curl >/dev/null 2>&1; then
        case "$_url" in
            https://*) curl --proto '=https' --proto-redir '=https' -fsSL --retry 2 --connect-timeout 15 -o "$_dest" "$_url" ;;
            *) curl -fsSL --retry 2 --connect-timeout 15 -o "$_dest" "$_url" ;;
        esac
    elif command -v wget >/dev/null 2>&1; then
        wget -q -T 15 -O "$_dest" "$_url"
    else
        die '需要 curl 或 wget 才能下载' 'curl or wget is required to download'
    fi
}

is_musl_linux() {
    if [ -e /lib/ld-musl-x86_64.so.1 ] || [ -e /lib/ld-musl-aarch64.so.1 ]; then
        return 0
    fi
    if command -v ldd >/dev/null 2>&1 && ldd --version 2>&1 | grep -qi musl; then
        return 0
    fi
    return 1
}

detect_platform() {
    OS_NAME=$(uname -s 2>/dev/null || printf 'unknown')
    ARCH_RAW=$(uname -m 2>/dev/null || printf 'unknown')
    MUSL_TARGET=""
    case "$OS_NAME" in
        Linux)
            case "$ARCH_RAW" in
                x86_64|amd64)
                    ARCH_NORM="x86_64"
                    TARGET="x86_64-unknown-linux-gnu"
                    MUSL_TARGET="x86_64-unknown-linux-musl"
                    is_musl_linux && TARGET="$MUSL_TARGET"
                    ;;
                aarch64|arm64)
                    ARCH_NORM="aarch64"
                    TARGET="aarch64-unknown-linux-gnu"
                    MUSL_TARGET="aarch64-unknown-linux-musl"
                    is_musl_linux && TARGET="$MUSL_TARGET"
                    ;;
                i386|i486|i586|i686)
                    ARCH_NORM="i686"
                    TARGET="i686-unknown-linux-gnu"
                    ;;
                armv7l|armv7)
                    ARCH_NORM="armv7"
                    TARGET="armv7-unknown-linux-gnueabihf"
                    ;;
                riscv64)
                    ARCH_NORM="riscv64gc"
                    TARGET="riscv64gc-unknown-linux-gnu"
                    ;;
                ppc64le|powerpc64le)
                    ARCH_NORM="powerpc64le"
                    TARGET="powerpc64le-unknown-linux-gnu"
                    ;;
                s390x)
                    ARCH_NORM="s390x"
                    TARGET="s390x-unknown-linux-gnu"
                    ;;
                *)
                    die "不支持的 Linux 架构：$ARCH_RAW" "unsupported Linux architecture: $ARCH_RAW"
                    ;;
            esac
            [ -n "$RUN_USER" ] || RUN_USER="lanx"
            ;;
        FreeBSD)
            case "$ARCH_RAW" in
                x86_64|amd64)
                    ARCH_NORM="x86_64"
                    TARGET="x86_64-unknown-freebsd"
                    ;;
                *)
                    die "不支持的 FreeBSD 架构：$ARCH_RAW" "unsupported FreeBSD architecture: $ARCH_RAW"
                    ;;
            esac
            [ -n "$RUN_USER" ] || RUN_USER="root"
            ;;
        Darwin)
            case "$ARCH_RAW" in
                x86_64|amd64)
                    ARCH_NORM="x86_64"
                    TARGET="x86_64-apple-darwin"
                    ;;
                arm64|aarch64)
                    ARCH_NORM="aarch64"
                    TARGET="aarch64-apple-darwin"
                    ;;
                *)
                    die "不支持的 macOS 架构：$ARCH_RAW" "unsupported macOS architecture: $ARCH_RAW"
                    ;;
            esac
            [ -n "$RUN_USER" ] || RUN_USER="$(id -un)"
            ;;
        *)
            die '此脚本仅支持 Linux、FreeBSD 与 macOS，Windows 请使用 scripts/install.ps1' 'this script supports Linux, FreeBSD and macOS only; on Windows use scripts/install.ps1'
            ;;
    esac
}

detect_init_system() {
    INIT_SYSTEM="none"
    if [ "$OS_NAME" != "Linux" ]; then
        return 0
    fi
    if [ -d /run/systemd/system ] && command -v systemctl >/dev/null 2>&1; then
        INIT_SYSTEM="systemd"
    elif [ -x /sbin/openrc-run ] || command -v openrc-run >/dev/null 2>&1; then
        INIT_SYSTEM="openrc"
    elif [ -d /etc/sv ] && command -v sv >/dev/null 2>&1; then
        INIT_SYSTEM="runit"
    elif [ -d /etc/init.d ] && { command -v update-rc.d >/dev/null 2>&1 || command -v chkconfig >/dev/null 2>&1; }; then
        INIT_SYSTEM="sysvinit"
    fi
}

runit_service_dir() {
    if [ -d /var/service ]; then
        printf '%s' "/var/service/$1"
    elif [ -d /etc/runit/runsvdir/default ]; then
        printf '%s' "/etc/runit/runsvdir/default/$1"
    else
        printf '%s' "/var/service/$1"
    fi
}

ensure_root_if_needed() {
    if [ "$DRY_RUN" = "1" ]; then
        return 0
    fi
    if [ "$(id -u)" -ne 0 ]; then
        die '此操作需要 root 权限，请使用 sudo 或切换 root 后运行' 'root privileges are required; run with sudo or as root'
    fi
}

ensure_system_user() {
    _user="$1"
    if [ "$OS_NAME" != "Linux" ] || [ "$_user" = "root" ]; then
        return 0
    fi
    if id "$_user" >/dev/null 2>&1; then
        return 0
    fi
    say "创建系统用户与组：$_user" "creating system user and group: $_user"
    if command -v useradd >/dev/null 2>&1 && command -v groupadd >/dev/null 2>&1; then
        # 优先使用 groupadd/useradd，避免 Debian 的 Perl adduser 拒绝 -S 参数
        # Prefer groupadd/useradd because Debian's Perl adduser rejects -S
        if ! grep -q "^${_user}:" /etc/group 2>/dev/null; then
            run_cmd groupadd --system "$_user" || die "无法创建系统组 $_user" "failed to create system group $_user"
        fi
        _nologin="/sbin/nologin"
        [ -x /usr/sbin/nologin ] && _nologin="/usr/sbin/nologin"
        run_cmd useradd --system --no-create-home --gid "$_user" --shell "$_nologin" "$_user" || die "无法创建系统用户 $_user" "failed to create system user $_user"
    elif command -v adduser >/dev/null 2>&1 && command -v addgroup >/dev/null 2>&1; then
        if ! grep -q "^${_user}:" /etc/group 2>/dev/null; then
            run_cmd addgroup -S "$_user" || die "无法创建系统组 $_user" "failed to create system group $_user"
        fi
        run_cmd adduser -S -D -H -G "$_user" -s /sbin/nologin "$_user" || die "无法创建系统用户 $_user" "failed to create system user $_user"
    else
        die "找不到 useradd/groupadd 或 adduser/addgroup，请手动创建用户 $_user 或传 --user root" "neither useradd/groupadd nor adduser/addgroup is available; create $_user manually or pass --user root"
    fi
}

user_group() {
    _user="$1"
    if [ "$DRY_RUN" = "1" ] && ! id "$_user" >/dev/null 2>&1; then
        printf '%s' "$_user"
        return 0
    fi
    id -gn "$_user" 2>/dev/null || printf '%s' "$_user"
}

validate_server_url() {
    _url="$1"
    [ -n "$_url" ] || die 'server 地址不能为空' 'the server URL must not be empty'
    case "$_url" in
        http://*|https://*|ws://*|wss://*|tcp://*) ;;
        *) die "server 地址必须以 http://、https://、ws://、wss:// 或 tcp:// 开头：$_url" "the server URL must start with http://, https://, ws://, wss:// or tcp://: $_url" ;;
    esac
    case "$_url" in
        *[[:space:]]*) die 'server 地址不能包含空白字符' 'the server URL must not contain whitespace' ;;
    esac
}

validate_agent_inputs() {
    if [ -n "$SERVERS_LIST" ] && [ -n "$SERVER_URL" ]; then
        die '--server 与 --servers 不能同时使用' '--server and --servers cannot be used together'
    fi
    if [ -z "$SERVERS_LIST" ] && [ -z "$SERVER_URL" ] && has_tty; then
        read_value '输入 server 上报地址（例如 https://example.com:9529）：' 'Enter server URL (e.g. https://example.com:9529):'
        SERVER_URL="$REPLY_VALUE"
    fi
    if [ -z "$AGENT_ID" ] && has_tty; then
        read_value '输入 agent_id（管理后台创建节点时显示）：' 'Enter agent_id (shown in admin panel):'
        AGENT_ID="$REPLY_VALUE"
    fi
    if [ -z "$TOKEN" ] && has_tty; then
        read_value '输入 token（输入不回显）：' 'Enter token (hidden):' 1
        TOKEN="$REPLY_VALUE"
    fi
    if [ -z "$SERVERS_LIST" ] && [ -z "$SERVER_URL" ]; then
        die '缺少 --server 或 --servers' 'missing --server or --servers'
    fi
    if [ -z "$AGENT_ID" ]; then
        die '缺少 --agent-id' 'missing --agent-id'
    fi
    if [ -z "$TOKEN" ]; then
        die '缺少 --token（推荐用环境变量 LANX_TOKEN 传入）' 'missing --token (prefer LANX_TOKEN env var)'
    fi
    EFFECTIVE_SERVERS=""
    SERVER_COUNT=0
    if [ -n "$SERVERS_LIST" ]; then
        _old_ifs="$IFS"
        IFS=','
        for _item in $SERVERS_LIST; do
            _trimmed=$(printf '%s' "$_item" | sed 's/^[[:space:]]*//;s/[[:space:]]*$//')
            [ -n "$_trimmed" ] || continue
            validate_server_url "$_trimmed"
            if [ -n "$EFFECTIVE_SERVERS" ]; then
                EFFECTIVE_SERVERS="${EFFECTIVE_SERVERS},${_trimmed}"
            else
                EFFECTIVE_SERVERS="$_trimmed"
            fi
            SERVER_COUNT=$((SERVER_COUNT + 1))
        done
        IFS="$_old_ifs"
        [ "$SERVER_COUNT" -gt 0 ] || die '--servers 不能为空' '--servers must not be empty'
    else
        validate_server_url "$SERVER_URL"
        EFFECTIVE_SERVERS="$SERVER_URL"
        SERVER_COUNT=1
    fi
    if [ "${#AGENT_ID}" -gt 128 ]; then
        die 'agent_id 超过 128 字节' 'agent_id exceeds 128 bytes'
    fi
    if ! (LC_ALL=C; case "$AGENT_ID" in [A-Za-z0-9]*) exit 0 ;; *) exit 1 ;; esac); then
        die 'agent_id 必须以字母或数字开头' 'agent_id must start with a letter or digit'
    fi
    if ! (LC_ALL=C; case "$AGENT_ID" in *[!A-Za-z0-9._-]*) exit 1 ;; esac); then
        die 'agent_id 只能包含字母、数字、点、下划线和连字符' 'agent_id may contain only letters, digits, dot, underscore and hyphen'
    fi
    if [ "${#TOKEN}" -lt 32 ] || [ "${#TOKEN}" -gt 4096 ]; then
        die 'token 长度需为 32 到 4096 个可见 ASCII 字符' 'the token must be 32 to 4096 visible ASCII characters'
    fi
    if ! (LC_ALL=C; case "$TOKEN" in *[![:graph:]]*) exit 1 ;; esac); then
        die 'token 只能包含可见 ASCII 字符' 'the token may contain visible ASCII characters only'
    fi
}

default_config_for_role() {
    if [ "$OS_NAME" = "Darwin" ] && [ "$1" = "server" ]; then
        printf '%s' "${INSTALL_DIR}/server.toml"
    else
        printf '%s' "/etc/lanx/$1.toml"
    fi
}

ensure_tmp_dir() {
    if [ -z "$TMP_DIR" ]; then
        TMP_DIR=$(mktemp -d "${TMPDIR:-/tmp}/lanx-install.XXXXXX") || die '无法创建临时目录' 'cannot create temporary directory'
    fi
}

verify_local_checksum() {
    _bin="$1"
    if [ "$SKIP_CHECKSUM" = "1" ]; then
        return 0
    fi
    _dir=$(dirname -- "$_bin")
    _name=$(basename -- "$_bin")
    _sums="${_dir}/SHA256SUMS"
    [ -f "$_sums" ] || return 0
    _expected=$(awk -v target="$_name" '
        { sub(/\r$/, "") }
        NF >= 2 {
            n = $2
            sub(/^\*/, "", n)
            sub(/^\.\//, "", n)
            if (n == target) { print tolower($1); exit }
        }
    ' "$_sums")
    [ -n "$_expected" ] || return 0
    _actual=$(file_sha256 "$_bin" || true)
    _actual=$(printf '%s' "$_actual" | tr 'A-F' 'a-f')
    if [ -z "$_actual" ]; then
        warn '缺少 SHA256 工具，跳过本地校验' 'no SHA256 tool found; skipping local checksum verification'
        return 0
    fi
    if [ "$_actual" != "$_expected" ]; then
        die "本地二进制 SHA256 校验失败：${_name}（期望 ${_expected}，实际 ${_actual}）" "local binary SHA256 mismatch for ${_name} (expected ${_expected}, got ${_actual})"
    fi
    say "本地 SHA256 校验通过：${_name}" "local SHA256 verified: ${_name}"
}

find_local_binary() {
    _bin_name="$1"
    if [ -n "$BIN_OVERRIDE" ]; then
        [ -f "$BIN_OVERRIDE" ] && [ -s "$BIN_OVERRIDE" ] || die "指定的二进制不存在或为空：$BIN_OVERRIDE" "specified binary is missing or empty: $BIN_OVERRIDE"
        printf '%s' "$BIN_OVERRIDE"
        return 0
    fi
    _search_dirs=""
    # 若当前脚本就是从安装目录运行的持久化 lanx，则跳过该目录避免把已安装二进制误当成来源文件
    # Skip the script directory when running from the persisted lanx copy inside INSTALL_DIR to avoid copying a binary onto itself
    if [ -n "$SCRIPT_DIR" ] && [ "$SCRIPT_DIR" != "$INSTALL_DIR" ]; then
        _search_dirs="$SCRIPT_DIR"
    fi
    if [ "$USE_LOCAL" = "1" ] && [ "$PWD" != "$INSTALL_DIR" ] && [ "$PWD" != "$SCRIPT_DIR" ]; then
        if [ -n "$_search_dirs" ]; then
            _search_dirs="${_search_dirs}:${PWD}"
        else
            _search_dirs="$PWD"
        fi
    fi
    [ -n "$_search_dirs" ] || return 1
    _old_ifs="$IFS"
    IFS=':'
    for _dir in $_search_dirs; do
        [ -n "$_dir" ] || continue
        for _cand in "${_dir}/${_bin_name}" "${_dir}/${_bin_name}-${TARGET}" "${_dir}/${_bin_name}-"*"-${TARGET}"; do
            [ -n "$_cand" ] || continue
            if [ -f "$_cand" ] && [ -s "$_cand" ]; then
                IFS="$_old_ifs"
                printf '%s' "$_cand"
                return 0
            fi
        done
        if [ -n "${MUSL_TARGET:-}" ]; then
            for _cand in "${_dir}/${_bin_name}-${MUSL_TARGET}" "${_dir}/${_bin_name}-"*"-${MUSL_TARGET}"; do
                [ -n "$_cand" ] || continue
                if [ -f "$_cand" ] && [ -s "$_cand" ]; then
                    IFS="$_old_ifs"
                    printf '%s' "$_cand"
                    return 0
                fi
            done
        fi
    done
    IFS="$_old_ifs"
    return 1
}

is_valid_sha256() {
    case "$1" in
        *[!0-9a-f]*) return 1 ;;
    esac
    [ "${#1}" -eq 64 ]
}

fetch_github_api() {
    _url="$1"
    _dest="$2"
    if command -v curl >/dev/null 2>&1; then
        curl --proto '=https' --proto-redir '=https' -fsSL --max-time 15 \
            -H 'Accept: application/vnd.github+json' \
            -H 'User-Agent: Lanx' \
            -o "$_dest" "$_url"
    elif command -v wget >/dev/null 2>&1; then
        wget -q -T 15 \
            --header='Accept: application/vnd.github+json' \
            --header='User-Agent: Lanx' \
            -O "$_dest" "$_url"
    else
        return 1
    fi
}

parse_release_tag_json() {
    _json_file="$1"
    if command -v jq >/dev/null 2>&1; then
        jq -r '.tag_name // empty' "$_json_file" 2>/dev/null || true
        return 0
    fi
    # 无 jq 时手动解析 JSON 中的 tag_name 字段
    # Manual POSIX fallback when jq is unavailable to extract tag_name from release JSON
    awk '
        { buf = buf $0 }
        END {
            if (match(buf, /"tag_name"[ \t]*:[ \t]*"[^"]+"/)) {
                s = substr(buf, RSTART, RLENGTH)
                sub(/^"tag_name"[ \t]*:[ \t]*"/, "", s)
                sub(/"$/, "", s)
                print s
            }
        }
    ' "$_json_file"
}

fetch_release_tag_from_page() {
    _page_url="https://github.com/${REPO_SLUG}/releases/latest"
    _loc=""
    if command -v curl >/dev/null 2>&1; then
        _loc=$(curl --proto '=https' -sS --max-time 15 -A 'Lanx' -I "$_page_url" 2>/dev/null | \
            awk 'tolower($1) == "location:" { sub(/\r$/, ""); print $2; exit }')
    elif command -v wget >/dev/null 2>&1; then
        _loc=$(wget --max-redirect=0 -S --spider -T 15 -U 'Lanx' "$_page_url" 2>&1 | \
            awk 'tolower($1) == "location:" { sub(/\r$/, ""); print $2; exit }')
    fi
    case "$_loc" in
        */releases/tag/*)
            _tag="${_loc#*/releases/tag/}"
            _tag="${_tag%%[\?#]*}"
            _tag="${_tag%/}"
            printf '%s' "$_tag"
            ;;
    esac
}

parse_asset_digest_json() {
    _json_file="$1"
    _target="$2"
    if command -v jq >/dev/null 2>&1; then
        _d=$(jq -r --arg name "$_target" '.assets[]? | select(.name == $name) | .digest // empty' "$_json_file" 2>/dev/null | head -n 1 || true)
        printf '%s' "$_d" | sed -n 's/^[Ss][Hh][Aa]256:\([0-9A-Fa-f]\{64\}\)$/\1/p' | tr 'A-F' 'a-f'
        return 0
    fi
    # 无 jq 时按资产对象块手动扫描 name 与 digest 字段（兼容紧凑与格式化 JSON）
    # Manual POSIX fallback scanning asset objects for matching name and sha256 digest (handles compact and formatted JSON)
    awk -v target="$_target" '
        BEGIN { in_match = 0; cur_name = ""; cur_digest = "" }
        function emit_if_ready() {
            if (cur_name == target && cur_digest != "") {
                print tolower(cur_digest)
                exit
            }
        }
        {
            line = $0
            sub(/\r$/, "", line)
            while (length(line) > 0) {
                if (match(line, /\{|\}|"name"[ \t]*:[ \t]*"[^"]+"|"digest"[ \t]*:[ \t]*"[Ss][Hh][Aa]256:[0-9A-Fa-f]+"/)) {
                    tok = substr(line, RSTART, RLENGTH)
                    line = substr(line, RSTART + RLENGTH)
                    if (tok == "{") {
                        cur_name = ""
                        cur_digest = ""
                    } else if (tok == "}") {
                        emit_if_ready()
                        cur_name = ""
                        cur_digest = ""
                    } else if (tok ~ /^"name"/) {
                        s = tok
                        sub(/^"name"[ \t]*:[ \t]*"/, "", s)
                        sub(/"$/, "", s)
                        cur_name = s
                    } else if (tok ~ /^"digest"/) {
                        s = tok
                        sub(/^"digest"[ \t]*:[ \t]*"[Ss][Hh][Aa]256:/, "", s)
                        sub(/"$/, "", s)
                        if (length(s) == 64) {
                            cur_digest = s
                        }
                    }
                    emit_if_ready()
                } else {
                    break
                }
            }
        }
    ' "$_json_file"
}

resolve_release_tag() {
    ensure_tmp_dir
    _release_json="${TMP_DIR}/release.json"
    if [ -n "$VERSION" ]; then
        RELEASE_TAG="$VERSION"
        return 0
    fi
    if fetch_github_api "https://api.github.com/repos/${REPO_SLUG}/releases/latest" "$_release_json" 2>/dev/null; then
        _tag=$(parse_release_tag_json "$_release_json")
        if [ -n "$_tag" ]; then
            RELEASE_TAG="$_tag"
            return 0
        fi
        rm -f "$_release_json"
    fi
    _tag=$(fetch_release_tag_from_page || true)
    if [ -n "$_tag" ]; then
        RELEASE_TAG="$_tag"
        return 0
    fi
    RELEASE_TAG=""
    return 1
}

normalize_semver_core() {
    printf '%s' "$1" | sed -n 's/^[Vv]*\([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\).*/\1/p'
}

extract_semver_major() {
    _core=$(normalize_semver_core "$1")
    [ -n "$_core" ] || return 0
    printf '%s' "${_core%%.*}"
}

version_file_for_role() {
    _r="$1"
    _cfg=$(default_config_for_role "$_r")
    printf '%s/.lanx-%s.version' "$(dirname -- "$_cfg")" "$_r"
}

record_installed_version() {
    _r="$1"
    _ver="$2"
    [ "$DRY_RUN" = "1" ] && return 0
    [ -n "$_ver" ] || return 0
    _vf=$(version_file_for_role "$_r")
    _vd=$(dirname -- "$_vf")
    [ -d "$_vd" ] || mkdir -p "$_vd" 2>/dev/null || return 0
    printf '%s\n' "$_ver" > "$_vf" 2>/dev/null || true
    chmod 0644 "$_vf" 2>/dev/null || true
}

detect_installed_version() {
    _r="$1"
    _vf=$(version_file_for_role "$_r")
    if [ -r "$_vf" ]; then
        _v=$(head -n 1 "$_vf" 2>/dev/null | tr -d ' \t\r\n')
        if [ -n "$(extract_semver_major "$_v")" ]; then
            printf '%s' "$_v"
            return 0
        fi
    fi
    _svc="lanx-${_r}"
    _log_line=""
    if [ "$INIT_SYSTEM" = "systemd" ] && command -v journalctl >/dev/null 2>&1; then
        _log_line=$(journalctl -u "$_svc" -n 80 --no-pager 2>/dev/null | grep 'starting: version=' | tail -n 1 || true)
    elif [ -r "${LOG_DIR}/${_svc}.log" ]; then
        _log_line=$(tail -n 80 "${LOG_DIR}/${_svc}.log" 2>/dev/null | grep 'starting: version=' | tail -n 1 || true)
    fi
    if [ -n "$_log_line" ]; then
        _v=$(printf '%s' "$_log_line" | sed -n 's/.*starting: version=\([^ ]*\).*/\1/p')
        if [ -n "$(extract_semver_major "$_v")" ]; then
            printf '%s' "$_v"
            return 0
        fi
    fi
    return 0
}

parse_same_major_tag_json() {
    _json_file="$1"
    _major="$2"
    if command -v jq >/dev/null 2>&1; then
        jq -r --arg major "$_major" '
            [ .[]?
              | select((.draft // false) == false and (.prerelease // false) == false)
              | .tag_name // empty
              | select(test("^[Vv]?" + $major + "\\.[0-9]+\\.[0-9]+$"))
              | {
                  tag: .,
                  parts: (sub("^[Vv]"; "") | split(".") | map(tonumber))
                }
            ]
            | sort_by(.parts[0], .parts[1], .parts[2])
            | last
            | .tag // empty
        ' "$_json_file" 2>/dev/null || true
        return 0
    fi
    # 无 jq 时按顶层对象块提取 tag_name/draft/prerelease 并按 semver 比较（兼容紧凑与格式化 JSON）
    # Manual POSIX fallback scanning top-level release objects for tag_name/draft/prerelease and picking the highest semver in the same major
    awk -v target_major="$_major" '
        function consider() {
            if (draft == "true" || prerelease == "true" || tag == "") return
            core = tag
            sub(/^[Vv]+/, "", core)
            if (core !~ /^[0-9]+\.[0-9]+\.[0-9]+$/) return
            n = split(core, p, ".")
            if (n != 3 || p[1] != target_major) return
            maj = p[1] + 0; min = p[2] + 0; pat = p[3] + 0
            if (!found || maj > bm || (maj == bm && min > bn) || (maj == bm && min == bn && pat > bp)) {
                found = 1; bm = maj; bn = min; bp = pat; best = tag
            }
        }
        BEGIN { depth = 0; in_str = 0; esc = 0; cur = ""; key = ""; want_val = 0; tag = ""; draft = "false"; prerelease = "false"; found = 0; best = "" }
        {
            len = length($0)
            for (i = 1; i <= len; i++) {
                c = substr($0, i, 1)
                if (in_str) {
                    if (esc) { cur = cur c; esc = 0 }
                    else if (c == "\\") { esc = 1 }
                    else if (c == "\"") {
                        in_str = 0
                        if (depth == 1) {
                            if (want_val == 1 && key == "tag_name") {
                                tag = cur
                                want_val = 0
                            } else if (want_val == 0) {
                                key = cur
                            }
                        }
                    } else {
                        cur = cur c
                    }
                    continue
                }
                if (c == "\"") { in_str = 1; cur = "" }
                else if (c == ":" && depth == 1) {
                    want_val = 1
                    val_buf = ""
                } else if ((c == "," || c == "}") && depth == 1) {
                    if (want_val == 1) {
                        if (key == "draft" && val_buf == "true") draft = "true"
                        if (key == "prerelease" && val_buf == "true") prerelease = "true"
                    }
                    want_val = 0
                    key = ""
                    val_buf = ""
                    if (c == "}") {
                        consider()
                        depth--
                    }
                } else if (c == "{") {
                    depth++
                    if (depth == 1) { tag = ""; draft = "false"; prerelease = "false"; key = ""; want_val = 0; val_buf = "" }
                } else if (c == "}") {
                    if (depth > 0) depth--
                } else if (depth == 1 && want_val == 1 && c != " " && c != "\t" && c != "\r" && c != "\n") {
                    val_buf = val_buf c
                }
            }
        }
        END { if (found) print best }
    ' "$_json_file" 2>/dev/null || true
}

resolve_latest_same_major_tag() {
    _major="$1"
    ensure_tmp_dir
    _releases_json="${TMP_DIR}/releases-list.json"
    rm -f "$_releases_json"
    if fetch_github_api "https://api.github.com/repos/${REPO_SLUG}/releases?per_page=100" "$_releases_json" 2>/dev/null; then
        _found=$(parse_same_major_tag_json "$_releases_json" "$_major")
        rm -f "$_releases_json"
        if [ -n "$_found" ]; then
            printf '%s' "$_found"
            return 0
        fi
    fi
    return 1
}

download_base_url() {
    if [ -n "$BASE_URL" ]; then
        _base="${BASE_URL%/}"
    elif [ -n "$VERSION" ]; then
        _base="https://github.com/${REPO_SLUG}/releases/download/${VERSION}"
    else
        _base="https://github.com/${REPO_SLUG}/releases/latest/download"
    fi
    case "$_base" in
        https://*) ;;
        http://*)
            if [ "$ALLOW_INSECURE_DOWNLOAD" = "1" ]; then
                warn 'LANX_ALLOW_INSECURE=1 允许通过 http:// 下载，仅用于本地测试' 'LANX_ALLOW_INSECURE=1 allows http:// downloads for local tests only'
            else
                die '下载基址必须为 https://；本地测试用 http:// 请显式设置 LANX_ALLOW_INSECURE=1' 'download base must use https://; set LANX_ALLOW_INSECURE=1 for local http tests'
            fi
            ;;
        *)
            die '下载基址必须为 https://' 'download base must use https://'
            ;;
    esac
    printf '%s' "$_base"
}

lookup_checksum_entry() {
    _sums_file="$1"
    _bin="$2"
    _ver="$3"
    _tgt="$4"
    # 按精确带版本 > 任意带版本 > 旧版无版本的优先级从 SHA256SUMS 解析资产名与期望哈希
    # Resolve asset name and expected hash from SHA256SUMS in priority order: exact versioned, any versioned, then legacy unversioned
    awk -v bin="$_bin" -v ver="$_ver" -v tgt="$_tgt" '
        BEGIN {
            best_prio = 99
            best_name = ""
            best_hash = ""
            prefix = bin "-"
            suffix = "-" tgt
            legacy = bin "-" tgt
            exact = (ver != "") ? (bin "-" ver "-" tgt) : ""
        }
        { sub(/\r$/, "") }
        NF >= 2 {
            n = $2
            sub(/^\*/, "", n)
            sub(/^\.\//, "", n)
            prio = 99
            if (exact != "" && n == exact) {
                prio = 1
            } else if (length(n) > length(prefix) + length(suffix) &&
                index(n, prefix) == 1 &&
                substr(n, length(n) - length(suffix) + 1) == suffix) {
                mid = substr(n, length(prefix) + 1, length(n) - length(prefix) - length(suffix))
                if (mid !~ /[\/[:space:]]/) {
                    prio = 2
                }
            } else if (n == legacy) {
                prio = 3
            }
            if (prio < best_prio) {
                best_prio = prio
                best_name = n
                best_hash = tolower($1)
                if (prio == 1) exit
            }
        }
        END {
            if (best_name != "") {
                printf "%s %s\n", best_name, best_hash
            }
        }
    ' "$_sums_file"
}

resolve_binary() {
    _role="$1"
    _bin_name="lanx-${_role}"
    RESOLVED_BIN=""
    if _local=$(find_local_binary "$_bin_name"); then
        say "使用本地二进制：${_local}" "using local binary: ${_local}"
        verify_local_checksum "$_local"
        RESOLVED_BIN="$_local"
        return 0
    fi
    if [ "$USE_LOCAL" = "1" ]; then
        die "本地未找到 ${_bin_name}（已传 --local，跳过联网下载）" "could not find local ${_bin_name} (--local skips downloading)"
    fi
    ensure_tmp_dir
    RELEASE_TAG=""
    _release_json="${TMP_DIR}/release.json"
    if [ -z "$BASE_URL" ]; then
        if [ "$DRY_RUN" != "1" ]; then
            if resolve_release_tag; then
                _base="https://github.com/${REPO_SLUG}/releases/download/${RELEASE_TAG}"
                say "锁定发布版本：${RELEASE_TAG}" "resolved release tag: ${RELEASE_TAG}"
            else
                _base=$(download_base_url)
            fi
        else
            _base=$(download_base_url)
        fi
    else
        _base=$(download_base_url)
    fi
    _tag_ver="${RELEASE_TAG:-$VERSION}"
    _sums_url="${_base}/SHA256SUMS"
    _sums="${TMP_DIR}/SHA256SUMS"
    if [ "$DRY_RUN" = "1" ]; then
        _preview_ver="${VERSION:-<version>}"
        _asset="${_bin_name}-${_preview_ver}-${TARGET}"
        _asset_url="${_base}/${_asset}"
        _dst="${TMP_DIR}/${_asset}"
        printf '[dry-run] download %s and verify SHA256 (SHA256SUMS or GitHub API digest)\n' "$_asset_url"
        RESOLVED_BIN="$_dst"
        return 0
    fi
    _asset=""
    _expected=""
    say "获取 SHA256SUMS" "fetching SHA256SUMS"
    if download "$_sums_url" "$_sums" 2>/dev/null && [ -s "$_sums" ]; then
        _entry=$(lookup_checksum_entry "$_sums" "$_bin_name" "$_tag_ver" "$TARGET")
        if [ -n "$_entry" ]; then
            _asset=${_entry%% *}
            _expected=${_entry#* }
        fi
    fi
    if [ -z "$_asset" ]; then
        if [ -n "$_tag_ver" ]; then
            _asset="${_bin_name}-${_tag_ver}-${TARGET}"
        else
            _asset="${_bin_name}-${TARGET}"
        fi
    fi
    case "$_asset" in
        */*|*" "*|"") die "解析到的资产名无效：${_asset}" "resolved asset name is invalid: ${_asset}" ;;
    esac
    _asset_url="${_base}/${_asset}"
    _dst="${TMP_DIR}/${_asset}"
    say "下载 ${_asset_url}" "downloading ${_asset_url}"
    if ! download "$_asset_url" "$_dst"; then
        # 当 SHA256SUMS 不可用时，若带版本号资产下载失败则回退尝试旧版无版本号资产名
        # When SHA256SUMS is unavailable and a versioned asset download fails, fall back to the legacy unversioned name
        if [ -z "$_expected" ] && [ -n "$_tag_ver" ] && [ "$_asset" != "${_bin_name}-${TARGET}" ]; then
            _asset="${_bin_name}-${TARGET}"
            _asset_url="${_base}/${_asset}"
            _dst="${TMP_DIR}/${_asset}"
            say "回退下载 ${_asset_url}" "falling back to ${_asset_url}"
            download "$_asset_url" "$_dst" || die "下载失败：${_asset_url}" "download failed: ${_asset_url}"
        else
            die "下载失败：${_asset_url}" "download failed: ${_asset_url}"
        fi
    fi
    [ -s "$_dst" ] || die "下载文件为空：${_asset_url}" "downloaded file is empty: ${_asset_url}"

    # 若 SHA256SUMS 不可用或缺少条目，在 GitHub Release 模式下回退解析 Release API 的 asset digest
    # Fall back to the GitHub Release API asset digest when SHA256SUMS is unavailable or missing the entry
    if [ -z "$_expected" ] && [ -z "$BASE_URL" ]; then
        if [ ! -s "$_release_json" ] && [ -n "$RELEASE_TAG" ]; then
            fetch_github_api "https://api.github.com/repos/${REPO_SLUG}/releases/tags/${RELEASE_TAG}" "$_release_json" 2>/dev/null || true
        fi
        if [ -s "$_release_json" ]; then
            _expected=$(parse_asset_digest_json "$_release_json" "$_asset")
        fi
    fi
    [ -n "$_expected" ] || die "无法获取 ${_asset} 的 SHA256（SHA256SUMS 与 Release digest 均不可用），已拒绝安装" "could not obtain SHA256 for ${_asset} (neither SHA256SUMS nor release digest available); installation refused"
    is_valid_sha256 "$_expected" || die "${_asset} 的期望 SHA256 格式无效，已拒绝安装" "malformed expected SHA256 for ${_asset}; installation refused"
    _actual=$(file_sha256 "$_dst" || true)
    _actual=$(printf '%s' "$_actual" | tr 'A-F' 'a-f')
    [ -n "$_actual" ] || die '缺少 SHA256 工具（sha256sum/shasum/openssl），已拒绝安装' 'no SHA256 tool available; installation refused'
    [ "$_actual" = "$_expected" ] || die "SHA256 校验失败：${_asset}（期望 ${_expected}，实际 ${_actual}），已中止安装" "SHA256 mismatch for ${_asset} (expected ${_expected}, got ${_actual}); installation aborted"
    say "SHA256 校验通过：${_asset}" "SHA256 verified: ${_asset}"
    RESOLVED_BIN="$_dst"
}

atomic_install_file() {
    _src="$1"
    _dst="$2"
    _mode="$3"
    _dir=$(dirname -- "$_dst")
    _name=$(basename -- "$_dst")
    if [ "$DRY_RUN" = "1" ]; then
        printf '[dry-run] install -m %s %s %s\n' "$_mode" "$_src" "$_dst"
        return 0
    fi
    mkdir -p "$_dir" || die "无法创建目录：$_dir" "cannot create directory: $_dir"
    # 同目录临时文件原子替换，避免更新运行中的二进制时触发 ETXTBSY
    # Write to a sibling temp file and rename atomically to avoid ETXTBSY when updating a running binary
    TMP_FILE=$(mktemp "${_dir}/.${_name}.XXXXXX") || die "无法在 $_dir 创建临时文件" "cannot create temporary file in $_dir"
    cp "$_src" "$TMP_FILE" || die "无法复制 $_src" "failed to copy $_src"
    chmod "$_mode" "$TMP_FILE" || die "无法设置权限 $_mode" "failed to chmod $_mode"
    mv -f "$TMP_FILE" "$_dst" || die "无法写入 $_dst" "failed to write $_dst"
    TMP_FILE=""
}

persist_lanx_cli() {
    _cli_path="${INSTALL_DIR}/lanx"
    if [ -n "$SCRIPT_FILE" ] && [ "$SCRIPT_FILE" = "$_cli_path" ]; then
        return 0
    fi
    if [ -n "$SCRIPT_FILE" ] && [ -f "$SCRIPT_FILE" ]; then
        say "持久化管理脚本到 ${_cli_path}" "persisting management script to ${_cli_path}"
        atomic_install_file "$SCRIPT_FILE" "$_cli_path" 0755
        return 0
    fi
    if [ "$USE_LOCAL" = "1" ]; then
        warn "本地模式未找到可读脚本文件，跳过持久化 ${_cli_path}" "no readable script file in local mode; skipped persisting ${_cli_path}"
        return 0
    fi
    case "$SCRIPT_URL" in
        https://*) ;;
        http://*)
            if [ "$ALLOW_INSECURE_DOWNLOAD" != "1" ]; then
                warn "脚本地址非 https://，跳过持久化 ${_cli_path}" "script URL is not https://; skipped persisting ${_cli_path}"
                return 0
            fi
            ;;
        *)
            warn "脚本地址无效，跳过持久化 ${_cli_path}" "invalid script URL; skipped persisting ${_cli_path}"
            return 0
            ;;
    esac
    if [ "$DRY_RUN" = "1" ]; then
        printf '[dry-run] persist script from %s to %s\n' "$SCRIPT_URL" "$_cli_path"
        return 0
    fi
    ensure_tmp_dir
    _tmp_script="${TMP_DIR}/lanx"
    if download "$SCRIPT_URL" "$_tmp_script" && [ -s "$_tmp_script" ] && grep -q '^# lanx-installer-self$' "$_tmp_script" 2>/dev/null; then
        say "持久化管理脚本到 ${_cli_path}" "persisting management script to ${_cli_path}"
        atomic_install_file "$_tmp_script" "$_cli_path" 0755
    else
        warn "无法下载持久化管理脚本，主程序安装不受影响；可手动保存 install.sh 到 ${_cli_path}" "could not download persistent management script; install succeeded; save install.sh to ${_cli_path} manually"
    fi
}

service_is_active() {
    _svc="$1"
    case "$INIT_SYSTEM" in
        systemd)
            systemctl is-active --quiet "$_svc" 2>/dev/null
            ;;
        openrc)
            [ -f "/etc/init.d/${_svc}" ] && rc-service "$_svc" status >/dev/null 2>&1
            ;;
        runit)
            _sdir=$(runit_service_dir "$_svc")
            [ -e "$_sdir" ] && sv status "$_svc" 2>/dev/null | grep -q '^run:'
            ;;
        sysvinit)
            [ -x "/etc/init.d/${_svc}" ] && "/etc/init.d/${_svc}" status >/dev/null 2>&1
            ;;
        *)
            return 1
            ;;
    esac
}

service_control() {
    _svc="$1"
    _op="$2"
    case "$INIT_SYSTEM" in
        systemd)
            run_cmd systemctl "$_op" "$_svc"
            ;;
        openrc)
            run_cmd rc-service "$_svc" "$_op"
            ;;
        runit)
            case "$_op" in
                start) run_cmd sv up "$_svc" ;;
                stop) run_cmd sv down "$_svc" ;;
                restart) run_cmd sv restart "$_svc" ;;
                status) run_cmd sv status "$_svc" ;;
            esac
            ;;
        sysvinit)
            if [ -x "/etc/init.d/${_svc}" ]; then
                run_cmd "/etc/init.d/${_svc}" "$_op"
            else
                die "未找到服务脚本 /etc/init.d/${_svc}" "service script not found: /etc/init.d/${_svc}"
            fi
            ;;
        *)
            warn "未检测到支持的服务管理器，请手动执行 $_op：$_svc" "no supported service manager detected; handle $_op manually for $_svc"
            return 1
            ;;
    esac
}

register_service() {
    _role="$1"
    _bin_path="$2"
    _cfg_path="$3"
    _run_user="$4"
    _run_group="$5"
    _svc="lanx-${_role}"
    _log_file="${LOG_DIR}/${_svc}.log"
    if [ "$_role" = "server" ]; then
        _workdir="$DATA_DIR"
        _desc="Lanx monitoring server"
    else
        _workdir="/"
        _desc="Lanx monitoring agent"
    fi
    _esc_bin=$(sh_dquote_escape "$_bin_path")
    _esc_cfg=$(sh_dquote_escape "$_cfg_path")
    _esc_log=$(sh_dquote_escape "$_log_file")
    _esc_wd=$(sh_dquote_escape "$_workdir")
    _esc_owner=$(sh_dquote_escape "${_run_user}:${_run_group}")

    case "$INIT_SYSTEM" in
        systemd)
            _unit="/etc/systemd/system/${_svc}.service"
            say "写入 systemd 服务：${_unit}" "writing systemd unit: ${_unit}"
            if [ "$DRY_RUN" = "1" ]; then
                printf '[dry-run] write %s && systemctl daemon-reload && systemctl enable %s\n' "$_unit" "$_svc"
            else
                _user_lines=""
                if [ "$_run_user" != "root" ]; then
                    _user_lines="User=${_run_user}
Group=${_run_group}"
                fi
                TMP_FILE=$(mktemp "${_unit}.XXXXXX") || die "无法在 /etc/systemd/system 创建临时文件" "cannot create temporary file in /etc/systemd/system"
                cat > "$TMP_FILE" <<EOF
[Unit]
Description=${_desc}
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
${_user_lines}
WorkingDirectory=${_workdir}
Environment="LANX_CONFIG=${_esc_cfg}"
ExecStart="${_esc_bin}"
Restart=always
RestartSec=5

[Install]
WantedBy=multi-user.target
EOF
                chmod 0644 "$TMP_FILE"
                mv -f "$TMP_FILE" "$_unit"
                TMP_FILE=""
                systemctl daemon-reload
                systemctl enable "$_svc" >/dev/null 2>&1 || systemctl enable "$_svc"
            fi
            ;;
        openrc)
            _init="/etc/init.d/${_svc}"
            say "写入 OpenRC 服务：${_init}" "writing OpenRC init script: ${_init}"
            if [ "$DRY_RUN" = "1" ]; then
                printf '[dry-run] write %s && rc-update add %s default\n' "$_init" "$_svc"
            else
                _user_line=""
                if [ "$_run_user" != "root" ]; then
                    _user_line="command_user=\"${_esc_owner}\""
                fi
                if [ "$_role" = "server" ]; then
                    _check_dirs="\"$(sh_dquote_escape "$DATA_DIR")\" \"$(sh_dquote_escape "$LOG_DIR")\""
                else
                    _check_dirs="\"$(sh_dquote_escape "$LOG_DIR")\""
                fi
                TMP_FILE=$(mktemp "${_init}.XXXXXX") || die "无法在 /etc/init.d 创建临时文件" "cannot create temporary file in /etc/init.d"
                cat > "$TMP_FILE" <<EOF
#!/sbin/openrc-run

name="${_svc}"
description="${_desc}"
command="${_esc_bin}"
${_user_line}
command_background="yes"
pidfile="/run/\${RC_SVCNAME}.pid"
directory="${_esc_wd}"
output_log="${_esc_log}"
error_log="${_esc_log}"
export LANX_CONFIG="${_esc_cfg}"

depend() {
    need net
    after firewall
}

start_pre() {
    checkpath --directory --owner "${_esc_owner}" --mode 0750 ${_check_dirs}
    checkpath --file --owner "${_esc_owner}" --mode 0640 "${_esc_log}"
}
EOF
                chmod 0755 "$TMP_FILE"
                mv -f "$TMP_FILE" "$_init"
                TMP_FILE=""
                rc-update add "$_svc" default >/dev/null 2>&1 || rc-update add "$_svc" default
            fi
            ;;
        runit)
            _sv_dir="/etc/sv/${_svc}"
            _link_path=$(runit_service_dir "$_svc")
            say "写入 runit 服务：${_sv_dir}" "writing runit service: ${_sv_dir}"
            if [ "$DRY_RUN" = "1" ]; then
                printf '[dry-run] write %s/run && ln -sfn %s %s\n' "$_sv_dir" "$_sv_dir" "$_link_path"
            else
                mkdir -p "$_sv_dir"
                _chpst_prefix=""
                if [ "$_run_user" != "root" ] && command -v chpst >/dev/null 2>&1; then
                    _chpst_prefix="chpst -u ${_esc_owner} "
                fi
                TMP_FILE=$(mktemp "${_sv_dir}/.run.XXXXXX")
                cat > "$TMP_FILE" <<EOF
#!/bin/sh
exec 2>&1
cd "${_esc_wd}" || exit 1
export LANX_CONFIG="${_esc_cfg}"
exec ${_chpst_prefix}"${_esc_bin}" >> "${_esc_log}" 2>&1
EOF
                chmod 0755 "$TMP_FILE"
                mv -f "$TMP_FILE" "${_sv_dir}/run"
                TMP_FILE=""
                ln -sfn "$_sv_dir" "$_link_path"
            fi
            ;;
        sysvinit)
            _init="/etc/init.d/${_svc}"
            say "写入 SysVinit 脚本：${_init}" "writing SysVinit script: ${_init}"
            if [ "$DRY_RUN" = "1" ]; then
                printf '[dry-run] write %s and register boot script\n' "$_init"
            else
                TMP_FILE=$(mktemp "${_init}.XXXXXX")
                cat > "$TMP_FILE" <<EOF
#!/bin/sh
### BEGIN INIT INFO
# Provides:          ${_svc}
# Required-Start:    \$network \$local_fs
# Required-Stop:     \$network \$local_fs
# Default-Start:     2 3 4 5
# Default-Stop:      0 1 6
# Short-Description: ${_desc}
### END INIT INFO

NAME="${_svc}"
DAEMON="${_esc_bin}"
CONFIG="${_esc_cfg}"
WORKDIR="${_esc_wd}"
LOGFILE="${_esc_log}"
PIDFILE="/run/\${NAME}.pid"
RUNUSER="${_run_user}"

start() {
    if [ -f "\$PIDFILE" ] && kill -0 "\$(cat "\$PIDFILE")" 2>/dev/null; then
        echo "\$NAME already running"
        return 0
    fi
    if command -v start-stop-daemon >/dev/null 2>&1; then
        start-stop-daemon --start --background --make-pidfile --pidfile "\$PIDFILE" \\
            --chdir "\$WORKDIR" --chuid "\$RUNUSER" --startas /bin/sh -- \\
            -c "LANX_CONFIG=\"\$CONFIG\" exec \"\$DAEMON\" >> \"\$LOGFILE\" 2>&1"
    else
        (cd "\$WORKDIR" && LANX_CONFIG="\$CONFIG" nohup "\$DAEMON" >> "\$LOGFILE" 2>&1 & echo \$! > "\$PIDFILE")
    fi
}

stop() {
    if [ -f "\$PIDFILE" ]; then
        kill "\$(cat "\$PIDFILE")" 2>/dev/null || true
        rm -f "\$PIDFILE"
    fi
}

status() {
    if [ -f "\$PIDFILE" ] && kill -0 "\$(cat "\$PIDFILE")" 2>/dev/null; then
        echo "\$NAME is running (pid \$(cat "\$PIDFILE"))"
        return 0
    fi
    echo "\$NAME is not running"
    return 1
}

case "\$1" in
    start) start ;;
    stop) stop ;;
    restart) stop; sleep 1; start ;;
    status) status ;;
    *) echo "Usage: \$0 {start|stop|restart|status}"; exit 1 ;;
esac
EOF
                chmod 0755 "$TMP_FILE"
                mv -f "$TMP_FILE" "$_init"
                TMP_FILE=""
                if command -v update-rc.d >/dev/null 2>&1; then
                    update-rc.d "$_svc" defaults >/dev/null 2>&1 || true
                elif command -v chkconfig >/dev/null 2>&1; then
                    chkconfig --add "$_svc" >/dev/null 2>&1 || true
                fi
            fi
            ;;
        *)
            return 0
            ;;
    esac
}

register_auto_update() {
    _role="$1"
    _svc="lanx-${_role}"
    _cli_path="${INSTALL_DIR}/lanx"
    _update_log="${LOG_DIR}/${_svc}-update.log"
    _esc_cli=$(sh_dquote_escape "$_cli_path")
    _esc_ulog=$(sh_dquote_escape "$_update_log")

    if [ "$INIT_SYSTEM" = "systemd" ]; then
        _u_svc="/etc/systemd/system/${_svc}-update.service"
        _u_timer="/etc/systemd/system/${_svc}-update.timer"
        say "启用每日自动更新定时器：${_svc}-update.timer" "enabling daily auto-update timer: ${_svc}-update.timer"
        if [ "$DRY_RUN" = "1" ]; then
            printf '[dry-run] write %s and %s, enable --now %s-update.timer\n' "$_u_svc" "$_u_timer" "$_svc"
            return 0
        fi
        TMP_FILE=$(mktemp "${_u_svc}.XXXXXX")
        cat > "$TMP_FILE" <<EOF
[Unit]
Description=Update ${_svc}
Wants=${_svc}.service

[Service]
Type=oneshot
ExecStart="${_esc_cli}" update ${_role} --lang ${SCRIPT_LANG}
EOF
        chmod 0644 "$TMP_FILE"
        mv -f "$TMP_FILE" "$_u_svc"
        TMP_FILE=""
        TMP_FILE=$(mktemp "${_u_timer}.XXXXXX")
        cat > "$TMP_FILE" <<EOF
[Unit]
Description=Run ${_svc} update daily

[Timer]
OnCalendar=daily
Persistent=true
RandomizedDelaySec=4h

[Install]
WantedBy=timers.target
EOF
        chmod 0644 "$TMP_FILE"
        mv -f "$TMP_FILE" "$_u_timer"
        TMP_FILE=""
        systemctl daemon-reload
        systemctl enable --now "${_svc}-update.timer" >/dev/null 2>&1 || systemctl enable --now "${_svc}-update.timer"
        return 0
    fi

    _cron_dir=""
    if [ -d /etc/periodic/daily ]; then
        _cron_dir="/etc/periodic/daily"
    elif [ -d /etc/cron.daily ]; then
        _cron_dir="/etc/cron.daily"
    fi
    if [ -n "$_cron_dir" ]; then
        _cron_file="${_cron_dir}/${_svc}-update"
        say "启用每日自动更新任务：${_cron_file}" "enabling daily auto-update job: ${_cron_file}"
        if [ "$DRY_RUN" = "1" ]; then
            printf '[dry-run] write %s (mode 0755)\n' "$_cron_file"
            return 0
        fi
        TMP_FILE=$(mktemp "${_cron_dir}/.${_svc}-update.XXXXXX")
        cat > "$TMP_FILE" <<EOF
#!/bin/sh
if [ -x "${_esc_cli}" ]; then
    "${_esc_cli}" update ${_role} --lang ${SCRIPT_LANG} >> "${_esc_ulog}" 2>&1
fi
EOF
        chmod 0755 "$TMP_FILE"
        mv -f "$TMP_FILE" "$_cron_file"
        TMP_FILE=""
        return 0
    fi

    warn "未检测到 systemd 或 daily cron 目录，跳过自动更新配置（可手动定时运行 ${INSTALL_DIR}/lanx update ${_role}）" "neither systemd nor a daily cron directory was found; skipped auto-update (schedule ${INSTALL_DIR}/lanx update ${_role} manually)"
}

remove_auto_update() {
    _svc="$1"
    if [ "$INIT_SYSTEM" = "systemd" ]; then
        if [ -f "/etc/systemd/system/${_svc}-update.timer" ] || [ -f "/etc/systemd/system/${_svc}-update.service" ]; then
            run_cmd systemctl disable --now "${_svc}-update.timer" 2>/dev/null || true
            run_cmd rm -f "/etc/systemd/system/${_svc}-update.timer" "/etc/systemd/system/${_svc}-update.service"
            run_cmd systemctl daemon-reload 2>/dev/null || true
        fi
    fi
    for _cdir in /etc/periodic/daily /etc/cron.daily; do
        if [ -e "${_cdir}/${_svc}-update" ]; then
            run_cmd rm -f "${_cdir}/${_svc}-update"
        fi
    done
}

remove_service_unit() {
    _svc="$1"
    remove_auto_update "$_svc"
    case "$INIT_SYSTEM" in
        systemd)
            if [ -f "/etc/systemd/system/${_svc}.service" ]; then
                run_cmd systemctl stop "$_svc" 2>/dev/null || true
                run_cmd systemctl disable "$_svc" 2>/dev/null || true
                run_cmd rm -f "/etc/systemd/system/${_svc}.service"
                run_cmd systemctl daemon-reload 2>/dev/null || true
            fi
            ;;
        openrc)
            if [ -f "/etc/init.d/${_svc}" ]; then
                run_cmd rc-service "$_svc" stop 2>/dev/null || true
                run_cmd rc-update del "$_svc" default 2>/dev/null || true
                run_cmd rm -f "/etc/init.d/${_svc}"
            fi
            ;;
        runit)
            _link_path=$(runit_service_dir "$_svc")
            if [ -L "$_link_path" ] || [ -d "$_link_path" ]; then
                run_cmd sv down "$_svc" 2>/dev/null || true
                run_cmd rm -rf "$_link_path"
            fi
            [ -d "/etc/sv/${_svc}" ] && run_cmd rm -rf "/etc/sv/${_svc}"
            ;;
        sysvinit)
            if [ -f "/etc/init.d/${_svc}" ]; then
                run_cmd "/etc/init.d/${_svc}" stop 2>/dev/null || true
                if command -v update-rc.d >/dev/null 2>&1; then
                    run_cmd update-rc.d -f "$_svc" remove >/dev/null 2>&1 || true
                elif command -v chkconfig >/dev/null 2>&1; then
                    run_cmd chkconfig --del "$_svc" >/dev/null 2>&1 || true
                fi
                run_cmd rm -f "/etc/init.d/${_svc}"
            fi
            ;;
    esac
}

write_server_config() {
    _bin_path="$1"
    _cfg_path="$2"
    _cfg_dir=$(dirname -- "$_cfg_path")
    _run_user="$3"
    _run_group="$4"
    _should_write=1
    if [ -e "$_cfg_path" ] && [ "$KEEP_CONFIG" = "1" ]; then
        say "保留已有 server 配置：${_cfg_path}" "keeping existing server configuration: ${_cfg_path}"
        _should_write=0
    fi
    if [ "$_should_write" = "0" ]; then
        return 0
    fi
    if [ "$DRY_RUN" = "1" ]; then
        [ -e "$_cfg_path" ] && printf '[dry-run] rm -f %s\n' "$_cfg_path"
        printf '[dry-run] %s --init-config %s\n' "$_bin_path" "$_cfg_path"
        printf '[dry-run] set database = "sqlite://%s/lanx.db" and chmod 0600 %s\n' "$DATA_DIR" "$_cfg_path"
        printf '[dry-run] LANX_CONFIG=%s %s --create-account </dev/null\n' "$_cfg_path" "$_bin_path"
        return 0
    fi
    if [ -e "$_cfg_path" ]; then
        say "覆盖已有 server 配置：${_cfg_path}" "overwriting existing server configuration: ${_cfg_path}"
        rm -f "$_cfg_path"
    fi
    say "生成 server 最小配置：${_cfg_path}" "generating minimal server configuration: ${_cfg_path}"
    "$_bin_path" --init-config "$_cfg_path" || die "无法生成配置：${_cfg_path}" "failed to initialize configuration: ${_cfg_path}"
    if [ "$OS_NAME" = "Linux" ]; then
        _db_dsn="sqlite://${DATA_DIR}/lanx.db"
        TMP_FILE=$(mktemp "${_cfg_dir}/.server.toml.XXXXXX")
        LANX_NEW_DB="$_db_dsn" awk '
            /^database[ \t]*=/ && !done {
                val = ENVIRON["LANX_NEW_DB"]
                gsub(/\\/, "\\\\", val)
                gsub(/"/, "\\\"", val)
                print "database = \"" val "\""
                done = 1
                next
            }
            { print }
        ' "$_cfg_path" > "$TMP_FILE"
        mv -f "$TMP_FILE" "$_cfg_path"
        TMP_FILE=""
    fi
    chown "${_run_user}:${_run_group}" "$_cfg_path" 2>/dev/null || true
    chmod 0600 "$_cfg_path" || die "无法设置配置权限 0600：${_cfg_path}" "failed to chmod 0600 ${_cfg_path}"
    _db_file="${DATA_DIR}/lanx.db"
    if [ "$OS_NAME" != "Linux" ]; then
        _db_file="${_cfg_dir}/lanx.db"
    fi
    if [ ! -e "$_db_file" ]; then
        LANX_CONFIG="$_cfg_path" "$_bin_path" --create-account </dev/null || die "无法创建初始管理员账户" "failed to create initial admin account"
        chown "${_run_user}:${_run_group}" "$_db_file" "${_db_file}-wal" "${_db_file}-shm" 2>/dev/null || true
        say '请立即保存上方打印的管理员用户名与密码（密码仅显示一次）' 'save the admin username and password printed above immediately (shown only once)'
    else
        say '检测到已有数据库，已跳过创建初始管理员账户' 'existing database detected; skipped creating an initial admin account'
    fi
    say '忘记密码可执行：lanx-server --reset-password --username <用户名>' 'to reset an existing admin password run: lanx-server --reset-password --username <USER>'
}

write_agent_config() {
    _cfg_path="$1"
    _cfg_dir=$(dirname -- "$_cfg_path")
    _run_user="$2"
    _run_group="$3"
    if [ -e "$_cfg_path" ] && [ "$KEEP_CONFIG" = "1" ]; then
        say "保留已有 agent 配置：${_cfg_path}" "keeping existing agent configuration: ${_cfg_path}"
        return 0
    fi
    validate_agent_inputs
    if [ "$SERVER_COUNT" -gt 1 ]; then
        _servers_toml=""
        _old_ifs="$IFS"
        IFS=','
        for _u in $EFFECTIVE_SERVERS; do
            _esc=$(toml_escape "$_u")
            if [ -n "$_servers_toml" ]; then
                _servers_toml="${_servers_toml}, \"${_esc}\""
            else
                _servers_toml="\"${_esc}\""
            fi
        done
        IFS="$_old_ifs"
        _server_line="servers = [${_servers_toml}]"
    else
        _server_line="server = \"$(toml_escape "$EFFECTIVE_SERVERS")\""
    fi
    _esc_id=$(toml_escape "$AGENT_ID")
    _esc_tok=$(toml_escape "$TOKEN")
    _insecure_line=""
    if [ "$AGENT_ALLOW_INSECURE" = "1" ]; then
        _insecure_line="allow_insecure = true"
    else
        _old_ifs="$IFS"
        IFS=','
        for _u in $EFFECTIVE_SERVERS; do
            case "$_u" in
                http://127.*|http://localhost*|http://\[::1\]*|ws://127.*|ws://localhost*|ws://\[::1\]*|tcp://127.*|tcp://localhost*|tcp://\[::1\]*) ;;
                http://*|ws://*|tcp://*)
                    warn "检测到非回环明文地址（${_u}），未传 --allow-insecure 时 lanx-agent 会拒绝启动" "non-loopback plaintext URL detected (${_u}); lanx-agent will refuse to start without --allow-insecure"
                    break
                    ;;
            esac
        done
        IFS="$_old_ifs"
    fi
    if [ "$DRY_RUN" = "1" ]; then
        printf '[dry-run] write agent config to %s (overwrite=%s, allow_insecure=%s)\n' "$_cfg_path" "$((1 - KEEP_CONFIG))" "$AGENT_ALLOW_INSECURE"
        return 0
    fi
    [ -e "$_cfg_path" ] && say "覆盖已有 agent 配置：${_cfg_path}" "overwriting existing agent configuration: ${_cfg_path}"
    TMP_FILE=$(mktemp "${_cfg_dir}/.agent.toml.XXXXXX")
    chmod 0600 "$TMP_FILE"
    cat > "$TMP_FILE" <<EOF
# Lanx Agent 配置文件，由通用安装脚本生成
#
# Lanx Agent configuration generated by the universal installer
${_server_line}
agent_id = "${_esc_id}"
token = "${_esc_tok}"
${_insecure_line}
EOF
    mv -f "$TMP_FILE" "$_cfg_path"
    TMP_FILE=""
    chown "${_run_user}:${_run_group}" "$_cfg_path" 2>/dev/null || true
    chmod 0600 "$_cfg_path" || die "无法设置配置权限 0600：${_cfg_path}" "failed to chmod 0600 ${_cfg_path}"
    say "已写入 agent 配置：${_cfg_path}（权限 0600）" "wrote agent configuration: ${_cfg_path} (mode 0600)"
}

stop_existing_service() {
    _svc="$1"
    [ "$INSTALL_SERVICE" = "1" ] && [ "$INIT_SYSTEM" != "none" ] || return 0
    case "$INIT_SYSTEM" in
        systemd)
            [ -f "/etc/systemd/system/${_svc}.service" ] || return 0
            ;;
        openrc)
            [ -f "/etc/init.d/${_svc}" ] || return 0
            ;;
        runit)
            [ -e "$(runit_service_dir "$_svc")" ] || return 0
            ;;
        sysvinit)
            [ -x "/etc/init.d/${_svc}" ] || return 0
            ;;
        *)
            return 0
            ;;
    esac
    # 覆盖二进制与服务脚本前先停止旧服务，避免 OpenRC 等管理器残留 started 状态或 pidfile 失步
    # Stop any existing service before replacing the binary and service script to avoid stale started state or pidfile mismatch
    say "停止已有服务：${_svc}" "stopping existing service: ${_svc}"
    if [ "$DRY_RUN" = "1" ]; then
        say "[dry-run] stop ${_svc}" "[dry-run] stop ${_svc}"
        return 0
    fi
    case "$INIT_SYSTEM" in
        systemd) systemctl stop "$_svc" >/dev/null 2>&1 || true ;;
        openrc) rc-service "$_svc" stop >/dev/null 2>&1 || true ;;
        runit) sv down "$_svc" >/dev/null 2>&1 || true ;;
        sysvinit) "/etc/init.d/${_svc}" stop >/dev/null 2>&1 || true ;;
    esac
}

do_install() {
    _role="$1"
    ensure_root_if_needed
    _cfg_path="$CONFIG_PATH"
    [ -n "$_cfg_path" ] || _cfg_path=$(default_config_for_role "$_role")
    _cfg_dir=$(dirname -- "$_cfg_path")
    _bin_name="lanx-${_role}"
    _svc="lanx-${_role}"
    _bin_path="${INSTALL_DIR}/${_bin_name}"

    reject_control_chars "--dir" "$INSTALL_DIR"
    reject_control_chars "--config" "$_cfg_path"
    reject_control_chars "--data-dir" "$DATA_DIR"
    reject_control_chars "--log-dir" "$LOG_DIR"
    reject_control_chars "--user" "$RUN_USER"

    if [ "$_role" = "agent" ] && { [ ! -e "$_cfg_path" ] || [ "$KEEP_CONFIG" != "1" ]; }; then
        validate_agent_inputs
    fi

    resolve_binary "$_role"
    ensure_system_user "$RUN_USER"
    _run_group=$(user_group "$RUN_USER")

    stop_existing_service "$_svc"

    say "安装 ${_bin_name} 到 ${_bin_path}" "installing ${_bin_name} to ${_bin_path}"
    atomic_install_file "$RESOLVED_BIN" "$_bin_path" 0755
    if [ -n "$RELEASE_TAG" ]; then
        record_installed_version "$_role" "$RELEASE_TAG"
    elif [ -n "$VERSION" ]; then
        record_installed_version "$_role" "$VERSION"
    fi

    run_cmd mkdir -p "$_cfg_dir" "$LOG_DIR"
    if [ "$DRY_RUN" != "1" ]; then
        if [ "$(basename -- "$_cfg_dir")" = "lanx" ]; then
            chown "${RUN_USER}:${_run_group}" "$_cfg_dir" 2>/dev/null || true
            chmod 0700 "$_cfg_dir"
        fi
        chown "${RUN_USER}:${_run_group}" "$LOG_DIR" 2>/dev/null || true
        chmod 0750 "$LOG_DIR"
    fi

    if [ "$_role" = "server" ]; then
        run_cmd mkdir -p "$DATA_DIR"
        if [ "$DRY_RUN" != "1" ]; then
            chown "${RUN_USER}:${_run_group}" "$DATA_DIR" 2>/dev/null || true
            chmod 0700 "$DATA_DIR"
        fi
        write_server_config "$_bin_path" "$_cfg_path" "$RUN_USER" "$_run_group"
    else
        write_agent_config "$_cfg_path" "$RUN_USER" "$_run_group"
    fi

    if [ "$INSTALL_SERVICE" = "1" ] && [ "$INIT_SYSTEM" != "none" ]; then
        register_service "$_role" "$_bin_path" "$_cfg_path" "$RUN_USER" "$_run_group"
        if [ "$START_SERVICE" = "1" ]; then
            say "启动服务：${_svc}" "starting service: ${_svc}"
            service_control "$_svc" start || die "服务启动失败，请运行 lanx logs ${_role} 查看日志" "failed to start ${_svc}; check logs with lanx logs ${_role}"
        else
            say "已跳过启动（--no-start），稍后运行：lanx start ${_role}" "start skipped (--no-start); run later: lanx start ${_role}"
        fi
    elif [ "$INSTALL_SERVICE" = "1" ]; then
        warn "未检测到 systemd/OpenRC/runit/SysVinit，请手动启动：LANX_CONFIG=${_cfg_path} ${_bin_path}" "no supported service manager detected; start manually: LANX_CONFIG=${_cfg_path} ${_bin_path}"
    fi

    persist_lanx_cli
    if [ "$AUTO_UPDATE" = "1" ]; then
        register_auto_update "$_role"
    else
        remove_auto_update "$_svc"
    fi
    say "完成！后续可直接使用 lanx 管理（lanx status | restart | logs | update | uninstall）" "done! manage with lanx (lanx status | restart | logs | update | uninstall)"
    if [ "$_role" = "server" ]; then
        say "默认监听：WebUI 127.0.0.1:9528，Agent 127.0.0.1:9529；配置：${_cfg_path}；数据目录：${DATA_DIR}" "default listeners: WebUI 127.0.0.1:9528, Agent 127.0.0.1:9529; config: ${_cfg_path}; data dir: ${DATA_DIR}"
        say "如需非回环明文访问（无 TLS 或反代），在对应段把 listen 改为 0.0.0.0:端口 并添加 allow_insecure = true" "for non-loopback plain access without TLS or a reverse proxy, bind 0.0.0.0:<port> and set allow_insecure = true"
    fi
}

selected_roles() {
    _arg="$1"
    case "$_arg" in
        server|agent)
            printf '%s' "$_arg"
            ;;
        all|"")
            _found=""
            [ -x "${INSTALL_DIR}/lanx-server" ] && _found="server"
            if [ -x "${INSTALL_DIR}/lanx-agent" ]; then
                _found="${_found:+$_found }agent"
            fi
            printf '%s' "$_found"
            ;;
        *)
            die "无效目标：$_arg（仅支持 server、agent 或 all）" "invalid target: $_arg (expected server, agent or all)"
            ;;
    esac
}

do_update() {
    ensure_root_if_needed
    _targets=$(selected_roles "$ROLE")
    if [ -z "$_targets" ]; then
        die "在 ${INSTALL_DIR} 未发现已安装的 lanx-server 或 lanx-agent" "no installed lanx-server or lanx-agent found in ${INSTALL_DIR}"
    fi
    KEEP_CONFIG=1
    _orig_version="$VERSION"
    _orig_release_tag="$RELEASE_TAG"
    for _r in $_targets; do
        VERSION="$_orig_version"
        RELEASE_TAG="$_orig_release_tag"
        _bin_name="lanx-${_r}"
        _bin_path="${INSTALL_DIR}/${_bin_name}"
        _svc="lanx-${_r}"
        _was_running=0
        if [ "$INIT_SYSTEM" != "none" ] && service_is_active "$_svc"; then
            _was_running=1
        fi
        if [ -z "$VERSION" ] && [ -z "$BASE_URL" ]; then
            _cur_ver=$(detect_installed_version "$_r")
            _cur_major=$(extract_semver_major "$_cur_ver")
            if [ -n "$_cur_major" ]; then
                if resolve_release_tag; then
                    _latest_major=$(extract_semver_major "$RELEASE_TAG")
                    if [ -n "$_latest_major" ] && [ "$_latest_major" != "$_cur_major" ]; then
                        warn "检测到 latest 版本 ${RELEASE_TAG} 与当前 ${_bin_name} ${_cur_ver} 主版本不同，拒绝跨主版本自动更新；正在查找 v${_cur_major}.x 最新版本" "latest release ${RELEASE_TAG} has a different major version from installed ${_bin_name} ${_cur_ver}; refusing cross-major auto-update and searching for the latest v${_cur_major}.x release"
                        _same_major_tag=$(resolve_latest_same_major_tag "$_cur_major" || true)
                        if [ -z "$_same_major_tag" ]; then
                            warn "未找到 v${_cur_major}.x 的可用版本，已跳过 ${_bin_name} 更新；如需跨主版本升级请显式传入 --version ${RELEASE_TAG}" "no compatible v${_cur_major}.x release found; skipped updating ${_bin_name} (pass --version ${RELEASE_TAG} to force a cross-major upgrade)"
                            continue
                        fi
                        _cur_core=$(normalize_semver_core "$_cur_ver")
                        _same_core=$(normalize_semver_core "$_same_major_tag")
                        if [ -n "$_cur_core" ] && [ "$_cur_core" = "$_same_core" ]; then
                            say "${_bin_name} 已是 v${_cur_major}.x 最新版本（${_same_major_tag}），跳过更新" "${_bin_name} is already on the latest v${_cur_major}.x release (${_same_major_tag}); skipping update"
                            continue
                        fi
                        say "回退更新 ${_bin_name} 到同主版本最新：${_same_major_tag}" "falling back to latest same-major release for ${_bin_name}: ${_same_major_tag}"
                        VERSION="$_same_major_tag"
                        RELEASE_TAG="$_same_major_tag"
                    else
                        _cur_core=$(normalize_semver_core "$_cur_ver")
                        _lat_core=$(normalize_semver_core "$RELEASE_TAG")
                        if [ -n "$_cur_core" ] && [ "$_cur_core" = "$_lat_core" ]; then
                            say "${_bin_name} 已是最新版本（${RELEASE_TAG}），跳过更新" "${_bin_name} is already on the latest release (${RELEASE_TAG}); skipping update"
                            continue
                        fi
                    fi
                fi
            else
                warn "未能识别 ${_bin_name} 当前版本，跳过主版本检查并继续更新" "could not determine installed ${_bin_name} version; skipping major-version guard"
            fi
        fi
        resolve_binary "$_r"
        say "更新 ${_bin_name}（保留现有配置与数据库）" "updating ${_bin_name} (preserving config and database)"
        atomic_install_file "$RESOLVED_BIN" "$_bin_path" 0755
        if [ -n "$RELEASE_TAG" ]; then
            record_installed_version "$_r" "$RELEASE_TAG"
        elif [ -n "$VERSION" ]; then
            record_installed_version "$_r" "$VERSION"
        fi
        if [ "$INIT_SYSTEM" != "none" ] && [ "$_was_running" = "1" ]; then
            say "重启服务：${_svc}" "restarting service: ${_svc}"
            service_control "$_svc" restart || die "重启 ${_svc} 失败，请运行 lanx logs ${_r} 查看日志" "failed to restart ${_svc}; inspect with lanx logs ${_r}"
        fi
    done
    VERSION="$_orig_version"
    RELEASE_TAG="$_orig_release_tag"
    persist_lanx_cli
    say '更新完成' 'update complete'
}

do_status() {
    _targets=$(selected_roles "$ROLE")
    if [ -z "$_targets" ]; then
        say "未在 ${INSTALL_DIR} 检测到已安装的 lanx-server 或 lanx-agent" "no installed lanx-server or lanx-agent found in ${INSTALL_DIR}"
        return 0
    fi
    printf '[lanx] init: %s\n' "$INIT_SYSTEM"
    for _r in $_targets; do
        _svc="lanx-${_r}"
        _bin_path="${INSTALL_DIR}/${_svc}"
        _cfg_path="${CONFIG_PATH:-$(default_config_for_role "$_r")}"
        printf '[lanx] %s: bin=%s config=%s\n' "$_svc" "$_bin_path" "$_cfg_path"
        if [ "$INIT_SYSTEM" != "none" ]; then
            service_control "$_svc" status || true
        elif command -v pidof >/dev/null 2>&1 && _pids=$(pidof "$_svc" 2>/dev/null); then
            printf '[lanx] %s running (pid: %s)\n' "$_svc" "$_pids"
        else
            printf '[lanx] %s not managed by init\n' "$_svc"
        fi
    done
}

do_service_op() {
    _op="$1"
    ensure_root_if_needed
    _targets=$(selected_roles "$ROLE")
    [ -n "$_targets" ] || die "未检测到已安装的 lanx-server 或 lanx-agent" "no installed lanx-server or lanx-agent found"
    for _r in $_targets; do
        service_control "lanx-${_r}" "$_op" || true
    done
}

do_logs() {
    _targets=$(selected_roles "$ROLE")
    [ -n "$_targets" ] || die "未检测到已安装的 lanx-server 或 lanx-agent" "no installed lanx-server or lanx-agent found"
    _r=$(printf '%s' "$_targets" | awk '{print $1}')
    _svc="lanx-${_r}"
    if [ "$INIT_SYSTEM" = "systemd" ]; then
        journalctl -u "$_svc" -n 100 -f
    else
        _log_file="${LOG_DIR}/${_svc}.log"
        [ -f "$_log_file" ] || die "日志文件不存在：${_log_file}" "log file not found: ${_log_file}"
        tail -n 100 -f "$_log_file"
    fi
}

do_uninstall() {
    ensure_root_if_needed
    _targets=$(selected_roles "$ROLE")
    if [ -z "$_targets" ] && [ "$PURGE" != "1" ]; then
        die "未在 ${INSTALL_DIR} 检测到已安装的 lanx-server 或 lanx-agent" "no installed lanx-server or lanx-agent found in ${INSTALL_DIR}"
    fi
    for _r in $_targets; do
        _svc="lanx-${_r}"
        _bin_path="${INSTALL_DIR}/${_svc}"
        _cfg_path="${CONFIG_PATH:-$(default_config_for_role "$_r")}"
        say "卸载 ${_svc}" "uninstalling ${_svc}"
        remove_service_unit "$_svc"
        [ -e "$_bin_path" ] && run_cmd rm -f "$_bin_path"
        if [ "$PURGE" = "1" ]; then
            [ -e "$_cfg_path" ] && run_cmd rm -f "$_cfg_path"
            [ -e "${LOG_DIR}/${_svc}.log" ] && run_cmd rm -f "${LOG_DIR}/${_svc}.log"
            [ "$_r" = "server" ] && [ -d "$DATA_DIR" ] && run_cmd rm -rf "$DATA_DIR"
        else
            say "已保留配置（如要彻底清理请加 --purge）：${_cfg_path}" "config preserved (pass --purge to remove): ${_cfg_path}"
        fi
    done
    if [ "$PURGE" = "1" ] && [ ! -e "${INSTALL_DIR}/lanx-server" ] && [ ! -e "${INSTALL_DIR}/lanx-agent" ]; then
        [ -e "${INSTALL_DIR}/lanx" ] && run_cmd rm -f "${INSTALL_DIR}/lanx"
    fi
    say '卸载完成' 'uninstall complete'
}

interactive_menu() {
    if [ "$SCRIPT_LANG" = "zh" ]; then
        cat <<'EOF'
=== Lanx 管理菜单 ===
  1) 安装/覆盖服务端 (server)
  2) 安装/覆盖客户端 (agent)
  3) 更新（保留配置）
  4) 查看状态
  5) 启动服务
  6) 重启服务
  7) 停止服务
  8) 查看日志
  9) 卸载
  0) 退出
EOF
    else
        cat <<'EOF'
=== Lanx Manager ===
  1) Install/overwrite server
  2) Install/overwrite agent
  3) Update (keep config)
  4) Status
  5) Start
  6) Restart
  7) Stop
  8) Logs
  9) Uninstall
  0) Exit
EOF
    fi
    read_value '请选择：' 'Choice:'
    case "$REPLY_VALUE" in
        1) ACTION="install"; ROLE="server" ;;
        2) ACTION="install"; ROLE="agent" ;;
        3) ACTION="update" ;;
        4) ACTION="status" ;;
        5) ACTION="start" ;;
        6) ACTION="restart" ;;
        7) ACTION="stop" ;;
        8) ACTION="logs" ;;
        9) ACTION="uninstall" ;;
        0|"") exit 0 ;;
        *) die "无效选项：$REPLY_VALUE" "invalid choice: $REPLY_VALUE" ;;
    esac
}

detect_script_file || true

while [ $# -gt 0 ]; do
    case "$1" in
        install|update|status|start|stop|restart|logs|uninstall|help)
            if [ -z "$ACTION" ]; then
                ACTION="$1"
                shift
                continue
            fi
            die "动作参数重复：$1" "duplicate action: $1"
            ;;
        server|agent|all)
            if [ -n "$ROLE" ] && [ "$ROLE" != "$1" ]; then
                die "角色参数冲突：$ROLE / $1" "conflicting role arguments: $ROLE / $1"
            fi
            ROLE="$1"
            shift
            ;;
        --lang) require_value "$@"; SCRIPT_LANG=$(normalize_lang "$2"); shift 2 ;;
        --lang=*) SCRIPT_LANG=$(normalize_lang "${1#--lang=}"); shift ;;
        --role) require_value "$@"; ROLE="$2"; shift 2 ;;
        --role=*) ROLE="${1#--role=}"; shift ;;
        --dir|--install-dir) require_value "$@"; INSTALL_DIR="$2"; shift 2 ;;
        --dir=*|--install-dir=*) INSTALL_DIR="${1#*=}"; shift ;;
        --config) require_value "$@"; CONFIG_PATH="$2"; shift 2 ;;
        --config=*) CONFIG_PATH="${1#--config=}"; shift ;;
        --data-dir) require_value "$@"; DATA_DIR="$2"; shift 2 ;;
        --data-dir=*) DATA_DIR="${1#--data-dir=}"; shift ;;
        --log-dir) require_value "$@"; LOG_DIR="$2"; shift 2 ;;
        --log-dir=*) LOG_DIR="${1#--log-dir=}"; shift ;;
        --user) require_value "$@"; RUN_USER="$2"; shift 2 ;;
        --user=*) RUN_USER="${1#--user=}"; shift ;;
        --server) require_value "$@"; SERVER_URL="$2"; shift 2 ;;
        --server=*) SERVER_URL="${1#--server=}"; shift ;;
        --servers) require_value "$@"; SERVERS_LIST="$2"; shift 2 ;;
        --servers=*) SERVERS_LIST="${1#--servers=}"; shift ;;
        --agent-id) require_value "$@"; AGENT_ID="$2"; shift 2 ;;
        --agent-id=*) AGENT_ID="${1#--agent-id=}"; shift ;;
        --token) require_value "$@"; TOKEN="$2"; shift 2 ;;
        --token=*) TOKEN="${1#--token=}"; shift ;;
        --version) require_value "$@"; VERSION="$2"; shift 2 ;;
        --version=*) VERSION="${1#--version=}"; shift ;;
        --base-url) require_value "$@"; BASE_URL="$2"; shift 2 ;;
        --base-url=*) BASE_URL="${1#--base-url=}"; shift ;;
        --bin) require_value "$@"; BIN_OVERRIDE="$2"; shift 2 ;;
        --bin=*) BIN_OVERRIDE="${1#--bin=}"; shift ;;
        --local) USE_LOCAL=1; shift ;;
        --keep-config) KEEP_CONFIG=1; shift ;;
        --force) KEEP_CONFIG=0; shift ;;
        --allow-insecure) AGENT_ALLOW_INSECURE=1; shift ;;
        --skip-checksum) SKIP_CHECKSUM=1; shift ;;
        --no-service) INSTALL_SERVICE=0; shift ;;
        --no-start) START_SERVICE=0; shift ;;
        --auto-update) AUTO_UPDATE=1; shift ;;
        --no-auto-update) AUTO_UPDATE=0; shift ;;
        --purge) PURGE=1; shift ;;
        --dry-run) DRY_RUN=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) die "未知参数：$1（使用 --help 查看用法）" "unknown argument: $1 (see --help)" ;;
    esac
done

if [ -z "$ACTION" ]; then
    if [ -n "$ROLE" ]; then
        ACTION="install"
    elif has_tty; then
        interactive_menu
    else
        usage
        exit 0
    fi
fi

if [ "$ACTION" = "help" ]; then
    usage
    exit 0
fi

detect_platform
detect_init_system

case "$ACTION" in
    install)
        if [ -z "$ROLE" ]; then
            read_value '选择安装角色（server 或 agent）：' 'Choose role (server or agent):'
            ROLE="$REPLY_VALUE"
        fi
        case "$ROLE" in
            server|agent) do_install "$ROLE" ;;
            *) die "无效角色：$ROLE（仅支持 server 或 agent）" "invalid role: $ROLE (expected server or agent)" ;;
        esac
        ;;
    update) do_update ;;
    status) do_status ;;
    start|stop|restart) do_service_op "$ACTION" ;;
    logs) do_logs ;;
    uninstall) do_uninstall ;;
    *) die "未知动作：$ACTION" "unknown action: $ACTION" ;;
esac
