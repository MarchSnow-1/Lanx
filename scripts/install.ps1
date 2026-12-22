# Lanx Windows 一键安装脚本，从 GitHub Release 下载 lanx-server.exe 或 lanx-agent.exe 并安装到本机；两个二进制正常启动都不自动生成配置
# 资产命名与 scripts/build.mjs 一致，为 lanx-server-<version>-<target>.exe 与 lanx-agent-<version>-<target>.exe，Windows 目标为 x86_64-pc-windows-msvc
# 控制台一键引用（角色用环境变量选择，其余值可在终端询问）：
#   $env:LANX_ROLE = 'server'; irm https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.ps1 -UseBasicParsing | iex
#   $env:LANX_ROLE = 'agent'; $env:LANX_SERVER = 'https://example.com:9528'; $env:LANX_AGENT_ID = 'example-agent-01'; $env:LANX_TOKEN = '<example-token>'; irm https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.ps1 -UseBasicParsing | iex
# 下载脚本后也可带参数运行：powershell -ExecutionPolicy Bypass -File .\install.ps1 -Role agent -Server https://example.com:9528 -AgentId example-agent-01 -Token '<example-token>'
# 参数：-Role server|agent、-Dir、-Config、-Server、-AgentId、-Token、-Version、-BaseUrl、-Force
# 环境变量：LANX_ROLE、LANX_INSTALL_DIR、LANX_CONFIG、LANX_SERVER、LANX_AGENT_ID、LANX_TOKEN、LANX_VERSION、LANX_BASE_URL、LANX_ALLOW_INSECURE
# 安装目录默认 %LOCALAPPDATA%\Lanx，缺失时用 %ProgramFiles%\Lanx；agent 配置默认 %ProgramData%\Lanx\agent.toml，server 配置默认安装目录旁的 server.toml
# server 配置由脚本调用 lanx-server.exe --init-config 生成（不自动创建管理员账户），随后在数据库为空时调用 --create-account 打印随机用户名与密码一次；配置已存在时保留不覆盖
# agent 配置由脚本写入；缺少 Server、AgentId 或 Token 时在终端询问，仍缺值则拒绝写入；请先在 WebUI 管理后台创建 agent
# -Config 或 LANX_CONFIG 指定 server 或 agent 配置路径；server 配置不在可执行文件旁时启动需设置 LANX_CONFIG
# -Force 只覆盖已有的 agent 配置，不覆盖 server 配置
# 下载后从同一 Release 的 SHA256SUMS 校验二进制，校验失败或缺少校验清单时拒绝安装并清理临时文件
# 下载基址必须为 https://；本地测试用 http:// 时需显式设置 LANX_ALLOW_INSECURE=1
# 卸载：删除安装目录下的 lanx-server.exe 或 lanx-agent.exe；agent 另删配置文件，server 另删配置的 server.toml（默认安装目录旁，或 -Config 指定路径）与数据库
#
# One-line Windows installer for Lanx that downloads lanx-server.exe or lanx-agent.exe from GitHub Releases and installs it on this machine; neither binary generates configuration on normal startup
# Asset names match scripts/build.mjs as lanx-server-<version>-<target>.exe and lanx-agent-<version>-<target>.exe, with x86_64-pc-windows-msvc as the Windows target
# One-line usage (the role comes from the environment and missing values are prompted on the terminal):
#   $env:LANX_ROLE = 'server'; irm https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.ps1 -UseBasicParsing | iex
#   $env:LANX_ROLE = 'agent'; $env:LANX_SERVER = 'https://example.com:9528'; $env:LANX_AGENT_ID = 'example-agent-01'; $env:LANX_TOKEN = '<example-token>'; irm https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts/install.ps1 -UseBasicParsing | iex
# The downloaded script also accepts parameters: powershell -ExecutionPolicy Bypass -File .\install.ps1 -Role agent -Server https://example.com:9528 -AgentId example-agent-01 -Token '<example-token>'
# Parameters: -Role server|agent, -Dir, -Config, -Server, -AgentId, -Token, -Version, -BaseUrl and -Force
# Environment overrides: LANX_ROLE, LANX_INSTALL_DIR, LANX_CONFIG, LANX_SERVER, LANX_AGENT_ID, LANX_TOKEN, LANX_VERSION, LANX_BASE_URL, LANX_ALLOW_INSECURE
# The install directory defaults to %LOCALAPPDATA%\Lanx and falls back to %ProgramFiles%\Lanx; the agent config defaults to %ProgramData%\Lanx\agent.toml and the server config defaults to server.toml beside the install directory
# The installer generates the server configuration via lanx-server.exe --init-config (without creating an admin account), then runs --create-account when no database exists yet to print a random admin username and password once; an existing configuration file is kept unchanged
# The installer writes the agent configuration; missing Server, AgentId or Token values are prompted on the terminal and refused when still empty; create the agent in the WebUI admin panel first
# -Config or LANX_CONFIG sets the server or agent config path; set LANX_CONFIG at startup when the server config is not beside the executable
# -Force applies only to an existing agent configuration and leaves a server configuration unchanged
# The binary is verified against SHA256SUMS from the same release after download; a failed verification or a missing checksum list refuses installation and cleans up temporary files
# The download base must use https://; an http:// base requires LANX_ALLOW_INSECURE=1 for local tests
# Uninstall: remove lanx-server.exe or lanx-agent.exe from the install directory; for agent also remove the config file, and for server also remove the configured server.toml (beside the install directory by default, or the -Config path) and database

param(
    [string]$Role = $env:LANX_ROLE,
    [string]$Dir = $env:LANX_INSTALL_DIR,
    [string]$Config = $env:LANX_CONFIG,
    [string]$Server = $env:LANX_SERVER,
    [string]$Servers = $env:LANX_SERVERS,
    [string]$AgentId = $env:LANX_AGENT_ID,
    [string]$Token = $env:LANX_TOKEN,
    [string]$Version = $env:LANX_VERSION,
    [string]$BaseUrl = $env:LANX_BASE_URL,
    [switch]$Force
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$script:TempFile = $null
$script:TempChecksums = $null
$script:TempConfig = $null
# 直接以 install.ps1 文件执行时失败返回非零退出码；通过 iex 执行时只设置 LASTEXITCODE，避免关闭用户的 PowerShell 会话
#
# When install.ps1 runs directly as a script file, failures return a non-zero exit code; when it runs through iex only LASTEXITCODE is set so the user's PowerShell session stays open
$script:DirectScriptFile = ($MyInvocation.MyCommand.Name -eq 'install.ps1') -and (-not [string]::IsNullOrEmpty($MyInvocation.MyCommand.Path))

function Fail([string]$Message) {
    Write-Host ("[lanx] error: " + $Message) -ForegroundColor Red
    throw 'lanx-install-aborted'
}

function Write-Info([string]$Message) {
    Write-Host ("[lanx] " + $Message)
}

function Test-InteractiveInput {
    try {
        if ([Console]::IsInputRedirected) {
            return $false
        }
    } catch {
    }
    return [Environment]::UserInteractive
}

function Read-Value([string]$Prompt) {
    if (-not (Test-InteractiveInput)) {
        return ''
    }
    try {
        $value = Read-Host -Prompt $Prompt
    } catch {
        return ''
    }
    if ($null -eq $value) {
        return ''
    }
    return $value.Trim()
}

function Read-SecretValue([string]$Prompt) {
    if (-not (Test-InteractiveInput)) {
        return ''
    }
    try {
        $secure = Read-Host -Prompt $Prompt -AsSecureString
    } catch {
        return ''
    }
    if ($null -eq $secure) {
        return ''
    }
    $bstr = [System.Runtime.InteropServices.Marshal]::SecureStringToBSTR($secure)
    try {
        return [System.Runtime.InteropServices.Marshal]::PtrToStringBSTR($bstr)
    } finally {
        [System.Runtime.InteropServices.Marshal]::ZeroFreeBSTR($bstr)
    }
}

# 已校验的值不含控制字符，这里只需转义 TOML 基础字符串中的反斜杠与双引号
#
# Validated values contain no control characters, so only backslashes and double quotes need escaping for a TOML basic string
function ConvertTo-TomlBasicString([string]$Value) {
    return $Value.Replace('\', '\\').Replace('"', '\"')
}

# 直接用 .NET 的 SHA256 计算文件哈希，避免依赖 Get-FileHash 的命令发现与模块自动加载
#
# Compute a file SHA256 directly with .NET so the result does not depend on Get-FileHash command discovery or module auto-loading
function Get-Sha256Hex([string]$Path) {
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        $stream = [System.IO.File]::OpenRead($Path)
        try {
            $hashBytes = $sha.ComputeHash($stream)
        } finally {
            $stream.Dispose()
        }
    } finally {
        $sha.Dispose()
    }
    return ([System.BitConverter]::ToString($hashBytes)).Replace('-', '').ToLowerInvariant()
}

function Remove-TemporaryFiles {
    if ($script:TempFile -and (Test-Path -LiteralPath $script:TempFile)) {
        Remove-Item -LiteralPath $script:TempFile -Force -ErrorAction SilentlyContinue
    }
    if ($script:TempChecksums -and (Test-Path -LiteralPath $script:TempChecksums)) {
        Remove-Item -LiteralPath $script:TempChecksums -Force -ErrorAction SilentlyContinue
    }
    if ($script:TempConfig -and (Test-Path -LiteralPath $script:TempConfig)) {
        Remove-Item -LiteralPath $script:TempConfig -Force -ErrorAction SilentlyContinue
    }
}

try {
    if ([string]::IsNullOrWhiteSpace($Role)) {
        $Role = Read-Value 'Role to install (server or agent)'
    }
    $Role = $Role.Trim().ToLowerInvariant()
    if ($Role -ne 'server' -and $Role -ne 'agent') {
        Fail 'role is required: use -Role server or -Role agent, or set LANX_ROLE'
    }

    # 仅支持 Windows x86_64；脚本不执行下载得到的二进制，只把它放到安装目录
    #
    # Only Windows x86_64 is supported; the script does not execute the downloaded binary and only copies it into the install directory
    if ($env:OS -ne 'Windows_NT') {
        Fail 'this script installs Windows binaries; on Linux or macOS use scripts/install.sh'
    }
    $architecture = $env:PROCESSOR_ARCHITECTURE
    if (-not [string]::IsNullOrWhiteSpace($env:PROCESSOR_ARCHITEW6432)) {
        $architecture = $env:PROCESSOR_ARCHITEW6432
    }
    if ([string]::IsNullOrWhiteSpace($architecture) -or $architecture.ToUpperInvariant() -ne 'AMD64') {
        Fail ("unsupported Windows architecture " + $architecture + ": only x86_64 is available")
    }
    $target = 'x86_64-pc-windows-msvc'

    if (-not [string]::IsNullOrWhiteSpace($BaseUrl)) {
        $downloadBase = $BaseUrl.Trim().TrimEnd('/')
    } elseif (-not [string]::IsNullOrWhiteSpace($Version)) {
        $downloadBase = 'https://github.com/MarchSnow-1/Lanx/releases/download/' + $Version.Trim()
    } else {
        $downloadBase = 'https://github.com/MarchSnow-1/Lanx/releases/latest/download'
    }
    if ($downloadBase -cnotmatch '^https://') {
        if ($downloadBase -cmatch '^http://') {
            if ($env:LANX_ALLOW_INSECURE -ne '1') {
                Fail 'the download base must use https://; set LANX_ALLOW_INSECURE=1 explicitly to allow an http:// base for local tests'
            }
            Write-Info 'warning: LANX_ALLOW_INSECURE=1 allows http:// downloads and is meant for local tests only'
        } else {
            Fail 'the download base must use https://'
        }
    }
    $binName = 'lanx-' + $Role + '.exe'
    $requestedVersion = if ([string]::IsNullOrWhiteSpace($Version)) { '' } else { $Version.Trim() }
    $legacyAsset = 'lanx-' + $Role + '-' + $target + '.exe'
    $asset = if ($requestedVersion) { 'lanx-' + $Role + '-' + $requestedVersion + '-' + $target + '.exe' } else { $legacyAsset }

    if ([string]::IsNullOrWhiteSpace($Dir)) {
        if (-not [string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
            $Dir = Join-Path $env:LOCALAPPDATA 'Lanx'
        } elseif (-not [string]::IsNullOrWhiteSpace($env:ProgramFiles)) {
            $Dir = Join-Path $env:ProgramFiles 'Lanx'
        } else {
            Fail 'cannot determine an install directory: pass -Dir'
        }
    }
    $Dir = $Dir.Trim()
    if (-not [System.IO.Path]::IsPathRooted($Dir)) {
        $Dir = Join-Path (Get-Location).Path $Dir
    }

    $defaultAgentConfig = $null
    if ($Role -eq 'agent') {
        $programData = $env:ProgramData
        if ([string]::IsNullOrWhiteSpace($programData)) {
            $programData = 'C:\ProgramData'
        }
        $defaultAgentConfig = Join-Path (Join-Path $programData 'Lanx') 'agent.toml'
        if ([string]::IsNullOrWhiteSpace($Config)) {
            $Config = $defaultAgentConfig
        } else {
            $Config = $Config.Trim()
            if (-not [System.IO.Path]::IsPathRooted($Config)) {
                $Config = Join-Path (Get-Location).Path $Config
            }
        }
        if ((Test-Path -LiteralPath $Config -PathType Container)) {
            Fail ("configuration path is a directory: " + $Config)
        }
        if ((Test-Path -LiteralPath $Config) -and -not $Force) {
            Fail ("configuration already exists: " + $Config + "; pass -Force to overwrite")
        }
        # 在下载前确认配置目录存在且可写，缺权限时直接提示管理员权限或 -Config 覆盖
        #
        # Check that the configuration directory exists and is writable before downloading, so missing permissions are reported early with an Administrator or -Config hint
        $configDir = Split-Path -Parent $Config
        try {
            [void][System.IO.Directory]::CreateDirectory($configDir)
        } catch {
            Fail ("cannot create configuration directory " + $configDir + ": run PowerShell as Administrator or pass a writable -Config path")
        }
        $probe = Join-Path $configDir ('.lanx-write-test-' + [Guid]::NewGuid().ToString('N'))
        try {
            [System.IO.File]::WriteAllText($probe, '')
            Remove-Item -LiteralPath $probe -Force -ErrorAction SilentlyContinue
        } catch {
            Fail ("cannot write configuration directory " + $configDir + ": run PowerShell as Administrator or pass a writable -Config path")
        }
    } else {
        $serverConfigExplicit = -not [string]::IsNullOrWhiteSpace($Config)
        if ($serverConfigExplicit) {
            $Config = $Config.Trim()
            if (-not [System.IO.Path]::IsPathRooted($Config)) {
                $Config = Join-Path (Get-Location).Path $Config
            }
        } else {
            $Config = Join-Path $Dir 'server.toml'
        }
        if (Test-Path -LiteralPath $Config -PathType Container) {
            Fail ("configuration path is a directory: " + $Config)
        }
        $serverConfigExists = Test-Path -LiteralPath $Config
        if (-not $serverConfigExists -and $serverConfigExplicit) {
            # 显式路径在下载前确认配置目录可写，缺权限时直接提示管理员权限或 -Config 覆盖
            #
            # An explicit path checks that the configuration directory is writable before downloading, so missing permissions are reported early with an Administrator or -Config hint
            $configDir = Split-Path -Parent $Config
            try {
                [void][System.IO.Directory]::CreateDirectory($configDir)
            } catch {
                Fail ("cannot create configuration directory " + $configDir + ": run PowerShell as Administrator or pass a writable -Config path")
            }
            $probe = Join-Path $configDir ('.lanx-write-test-' + [Guid]::NewGuid().ToString('N'))
            try {
                [System.IO.File]::WriteAllText($probe, '')
                Remove-Item -LiteralPath $probe -Force -ErrorAction SilentlyContinue
            } catch {
                Fail ("cannot write configuration directory " + $configDir + ": run PowerShell as Administrator or pass a writable -Config path")
            }
        }
    }

    if ($Role -eq 'agent') {
        if ([string]::IsNullOrWhiteSpace($Server) -and [string]::IsNullOrWhiteSpace($Servers)) {
            $Server = Read-Value 'Server URL (create the agent in the WebUI admin panel first, for example https://example.com:9528)'
        }
        if ([string]::IsNullOrWhiteSpace($AgentId)) {
            $AgentId = Read-Value 'Agent id (create the agent in the WebUI admin panel first)'
        }
        if ([string]::IsNullOrWhiteSpace($Token)) {
            $Token = Read-SecretValue 'Agent token (input hidden; create the agent in the WebUI admin panel first)'
        }
        if (([string]::IsNullOrWhiteSpace($Server) -and [string]::IsNullOrWhiteSpace($Servers)) -or [string]::IsNullOrWhiteSpace($AgentId) -or [string]::IsNullOrWhiteSpace($Token)) {
            Fail 'missing agent configuration values: create the agent in the WebUI admin panel first, then pass -Server (or -Servers), -AgentId and -Token or set LANX_SERVER (or LANX_SERVERS), LANX_AGENT_ID and LANX_TOKEN'
        }
        $script:ResolvedServers = @()
        if (-not [string]::IsNullOrWhiteSpace($Servers)) {
            foreach ($entry in ($Servers -split ',')) {
                $trimmed = $entry.Trim()
                if (-not [string]::IsNullOrWhiteSpace($trimmed)) {
                    $script:ResolvedServers += $trimmed
                }
            }
            if ($script:ResolvedServers.Count -eq 0) {
                Fail 'invalid -Servers value: at least one server URL is required'
            }
        } else {
            $script:ResolvedServers = @($Server)
        }
        foreach ($serverUrl in $script:ResolvedServers) {
            if ($serverUrl -cnotmatch '\A(https?|wss?|tcp)://[!-~]+\z' -or $serverUrl -cmatch '["\\]') {
                Fail 'invalid server URL: use a http://, https://, ws://, wss:// or tcp:// URL without whitespace, quotes or backslashes'
            }
        }
        if ($AgentId -cnotmatch '\A[A-Za-z0-9][A-Za-z0-9._-]{0,127}\z') {
            Fail 'invalid agent id: use letters, digits, dot, underscore or hyphen, start with a letter or digit and stay within 128 characters'
        }
        if ($Token -cnotmatch '\A[!-~]{32,4096}\z') {
            Fail 'invalid token: use 32 to 4096 visible ASCII characters'
        }
    }

    $script:TempFile = Join-Path ([System.IO.Path]::GetTempPath()) ('lanx-install-' + [Guid]::NewGuid().ToString('N') + '.exe')
    # 旧版 Windows PowerShell 默认可能未启用 TLS 1.2，无法访问 GitHub Releases
    #
    # Older Windows PowerShell versions may not enable TLS 1.2 by default and fail to reach GitHub Releases
    if ($PSVersionTable.PSVersion.Major -lt 6) {
        try {
            [System.Net.ServicePointManager]::SecurityProtocol = [System.Net.SecurityProtocolType]::Tls12
        } catch {
        }
    }
    # 先下载 SHA256SUMS 以解析带版本号的资产名，并按精确版本、任意版本、旧版无版本的优先级匹配
    # Download SHA256SUMS first to resolve the versioned asset name in priority order: exact versioned, any versioned, then legacy unversioned
    $checksumsUrl = $downloadBase + '/SHA256SUMS'
    $script:TempChecksums = Join-Path ([System.IO.Path]::GetTempPath()) ('lanx-sha256sums-' + [Guid]::NewGuid().ToString('N') + '.txt')
    Write-Info ("downloading SHA256SUMS from " + $checksumsUrl)
    try {
        Invoke-WebRequest -Uri $checksumsUrl -OutFile $script:TempChecksums -UseBasicParsing -ErrorAction Stop
    } catch {
        Fail ("checksum list download failed: " + $checksumsUrl + "; installation was refused and temporary files were cleaned up; download the binary and SHA256SUMS from https://github.com/MarchSnow-1/Lanx/releases, verify the SHA256 and install it to " + (Join-Path $Dir $binName))
    }
    if (-not (Test-Path -LiteralPath $script:TempChecksums) -or ((Get-Item -LiteralPath $script:TempChecksums).Length -eq 0)) {
        Fail ("checksum list is empty: " + $checksumsUrl + "; installation was refused and temporary files were cleaned up")
    }
    $exactAsset = if ($requestedVersion) { 'lanx-' + $Role + '-' + $requestedVersion + '-' + $target + '.exe' } else { '' }
    $versionedPattern = '^lanx-' + [regex]::Escape($Role) + '-[^/\s]+-' + [regex]::Escape($target) + '\.exe$'
    $bestPriority = 99
    $expectedHash = $null
    foreach ($line in [System.IO.File]::ReadAllLines($script:TempChecksums)) {
        if ([string]::IsNullOrWhiteSpace($line)) {
            continue
        }
        $parts = $line.Trim() -split '\s+', 2
        if ($parts.Count -lt 2) {
            continue
        }
        $entryName = $parts[1].Trim()
        if ($entryName.StartsWith('*')) {
            $entryName = $entryName.Substring(1)
        }
        if ($entryName.StartsWith('./')) {
            $entryName = $entryName.Substring(2)
        }
        $priority = 99
        if ($exactAsset -and $entryName -ceq $exactAsset) {
            $priority = 1
        } elseif ($entryName -cmatch $versionedPattern) {
            $priority = 2
        } elseif ($entryName -ceq $legacyAsset) {
            $priority = 3
        }
        if ($priority -lt $bestPriority) {
            $bestPriority = $priority
            $asset = $entryName
            $expectedHash = $parts[0].Trim().ToLowerInvariant()
            if ($priority -eq 1) {
                break
            }
        }
    }
    if ([string]::IsNullOrEmpty($expectedHash)) {
        Fail ("SHA256SUMS has no entry for " + $Role + " (" + $target + "); installation was refused and temporary files were cleaned up; download and verify the binary manually from https://github.com/MarchSnow-1/Lanx/releases")
    }
    if ($expectedHash -notmatch '^[0-9a-f]{64}$') {
        Fail ("the SHA256SUMS entry for " + $asset + " is malformed; installation was refused and temporary files were cleaned up")
    }
    $assetUrl = $downloadBase + '/' + $asset
    Write-Info ("downloading " + $assetUrl)
    try {
        Invoke-WebRequest -Uri $assetUrl -OutFile $script:TempFile -UseBasicParsing -ErrorAction Stop
    } catch {
        Fail ("download failed: " + $assetUrl + "; check the network or download " + $asset + " manually from https://github.com/MarchSnow-1/Lanx/releases into " + (Join-Path $Dir $binName))
    }
    if (-not (Test-Path -LiteralPath $script:TempFile) -or ((Get-Item -LiteralPath $script:TempFile).Length -eq 0)) {
        Fail ("downloaded file is empty: " + $assetUrl)
    }
    try {
        $actualHash = Get-Sha256Hex $script:TempFile
    } catch {
        Fail ("cannot compute the SHA256 of " + $asset + ": " + $_.Exception.Message + "; installation was refused and temporary files were cleaned up")
    }
    if ($actualHash -ne $expectedHash) {
        Fail ("SHA256 verification failed for " + $asset + " (expected " + $expectedHash + ", got " + $actualHash + "); installation was refused and temporary files were cleaned up; download it again from https://github.com/MarchSnow-1/Lanx/releases")
    }
    Write-Info ("SHA256 verified: " + $asset)

    try {
        [void][System.IO.Directory]::CreateDirectory($Dir)
    } catch {
        Fail ("cannot create install directory " + $Dir + ": run PowerShell as Administrator or pass a writable -Dir")
    }
    $binPath = Join-Path $Dir $binName
    try {
        Copy-Item -LiteralPath $script:TempFile -Destination $binPath -Force -ErrorAction Stop
    } catch {
        Fail ("cannot install to " + $binPath + ": " + $_.Exception.Message)
    }
    Write-Info ("installed " + $binPath)

    $onPath = $false
    foreach ($entry in ($env:Path -split ';')) {
        if ($entry.TrimEnd('\') -ieq $Dir.TrimEnd('\')) {
            $onPath = $true
        }
    }
    if (-not $onPath) {
        Write-Info ("hint: add " + $Dir + " to PATH, or run the binary by its absolute path")
    }

    if ($Role -eq 'server') {
        if ($serverConfigExists) {
            Write-Info ("server configuration already exists at " + $Config + "; keeping it and not generating a new one")
            if ($serverConfigExplicit) {
                Write-Info ("start with LANX_CONFIG set: `$env:LANX_CONFIG = '" + $Config + "'; & '" + $binPath + "'")
            } else {
                Write-Info ("start: " + $binPath + " (it reads server.toml beside the executable)")
            }
            return
        }
        Write-Info ("generating server configuration " + $Config)
        $initFailed = $false
        try {
            & $binPath '--init-config' $Config
            if ($LASTEXITCODE -ne 0) {
                $initFailed = $true
            }
        } catch {
            $initFailed = $true
        }
        if ($initFailed) {
            Fail ("cannot generate server configuration at " + $Config + "; check directory permissions or run `"" + $binPath + "`" --init-config `"" + $Config + "`" manually")
        }
        if (-not (Test-Path -LiteralPath $Config -PathType Leaf) -or ((Get-Item -LiteralPath $Config).Length -eq 0)) {
            Fail ("lanx-server --init-config did not create the configuration file: " + $Config)
        }
        $cfgDir = Split-Path -Parent $Config
        if ([string]::IsNullOrWhiteSpace($cfgDir)) {
            $cfgDir = (Get-Location).Path
        }
        $dbBeside = Join-Path $cfgDir 'lanx.db'
        if (-not (Test-Path -LiteralPath $dbBeside -PathType Leaf)) {
            $prevLanxConfig = $env:LANX_CONFIG
            $createFailed = $false
            try {
                $env:LANX_CONFIG = $Config
                $null | & $binPath '--create-account'
                if ($LASTEXITCODE -ne 0) {
                    $createFailed = $true
                }
            } catch {
                $createFailed = $true
            } finally {
                if ($null -eq $prevLanxConfig) {
                    Remove-Item Env:LANX_CONFIG -ErrorAction SilentlyContinue
                } else {
                    $env:LANX_CONFIG = $prevLanxConfig
                }
            }
            if ($createFailed) {
                Fail ("cannot create initial admin account; run `"" + $binPath + "`" --create-account manually with LANX_CONFIG set to " + $Config)
            }
            Write-Info ("save the admin username and password printed above immediately; the password is shown only once")
        } else {
            Write-Info ("existing database detected at " + $dbBeside + "; skipped creating an initial admin account")
        }
        Write-Info ("to reset an existing admin password later run: lanx-server.exe --reset-password --username <USER>")
        if ($serverConfigExplicit) {
            Write-Info ("start with LANX_CONFIG set: `$env:LANX_CONFIG = '" + $Config + "'; & '" + $binPath + "'")
        } else {
            Write-Info ("start: " + $binPath + " (it reads server.toml beside the executable)")
        }
        Write-Info ("if the runtime user cannot read the configuration directory or file, run PowerShell as Administrator or point LANX_CONFIG at a readable configuration file")
        return
    }

    if ($script:ResolvedServers.Count -gt 1) {
        $escapedList = @()
        foreach ($s in $script:ResolvedServers) {
            $escapedList += ('"' + (ConvertTo-TomlBasicString $s) + '"')
        }
        $serverLine = 'servers = [' + ($escapedList -join ', ') + ']'
    } else {
        $serverToml = ConvertTo-TomlBasicString $script:ResolvedServers[0]
        $serverLine = "server = `"$serverToml`""
    }
    $agentIdToml = ConvertTo-TomlBasicString $AgentId
    $tokenToml = ConvertTo-TomlBasicString $Token
    $configText = "# Lanx Agent 配置文件，由安装脚本生成`n#`n# Lanx Agent configuration generated by the install script`n$serverLine`nagent_id = `"$agentIdToml`"`ntoken = `"$tokenToml`"`n"
    $configDir = Split-Path -Parent $Config
    $script:TempConfig = Join-Path $configDir ('.agent.toml.' + [Guid]::NewGuid().ToString('N') + '.tmp')
    try {
        $utf8 = New-Object System.Text.UTF8Encoding($false)
        [System.IO.File]::WriteAllText($script:TempConfig, $configText, $utf8)
        Move-Item -LiteralPath $script:TempConfig -Destination $Config -Force -ErrorAction Stop
        $script:TempConfig = $null
    } catch {
        Fail ("cannot write configuration " + $Config + ": " + $_.Exception.Message)
    }
    Write-Info ("wrote agent configuration " + $Config)

    if ($Config -ieq $defaultAgentConfig) {
        Write-Info ("start: " + $binPath)
    } else {
        Write-Info ("non-default path: start with LANX_CONFIG set to " + $Config + ", for example: `$env:LANX_CONFIG = '" + $Config + "'; & '" + $binPath + "'")
    }
} catch {
    if ($_.Exception.Message -ne 'lanx-install-aborted') {
        Write-Host ("[lanx] error: " + $_.Exception.Message) -ForegroundColor Red
    }
    $global:LASTEXITCODE = 1
    if ($script:DirectScriptFile) {
        exit 1
    }
} finally {
    Remove-TemporaryFiles
}
