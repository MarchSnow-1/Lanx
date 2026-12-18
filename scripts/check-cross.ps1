# 对 Agent 做关闭 TLS 的跨目标 cargo check，用于验证核心代码的跨平台可编译性
# 用法：pwsh ./scripts/check-cross.ps1 [-Targets x86_64-unknown-linux-gnu,aarch64-apple-darwin]
#
# Run cross-target cargo check on the Agent without TLS to verify that the core code compiles across platforms
# Usage: pwsh ./scripts/check-cross.ps1 [-Targets x86_64-unknown-linux-gnu,aarch64-apple-darwin]
param(
    [string[]]$Targets = @(
        'x86_64-unknown-linux-gnu',
        'aarch64-unknown-linux-gnu',
        'x86_64-unknown-linux-musl',
        'aarch64-unknown-linux-musl',
        'i686-unknown-linux-gnu',
        'armv7-unknown-linux-gnueabihf',
        'riscv64gc-unknown-linux-gnu',
        'powerpc64le-unknown-linux-gnu',
        's390x-unknown-linux-gnu',
        'x86_64-apple-darwin',
        'aarch64-apple-darwin',
        'x86_64-pc-windows-msvc',
        'i686-pc-windows-msvc',
        'aarch64-pc-windows-msvc',
        'x86_64-unknown-freebsd'
    )
)

$ErrorActionPreference = 'Stop'
$failed = @()
foreach ($target in $Targets) {
    Write-Output "checking agent (no TLS) for $target"
    cargo check -p lanx-agent --no-default-features --target $target
    if ($LASTEXITCODE -ne 0) {
        $failed += $target
    }
}

if ($failed.Count -gt 0) {
    Write-Error ("cross check failed for: " + ($failed -join ', '))
    exit 1
}
Write-Output "all $($Targets.Count) targets passed cargo check"
