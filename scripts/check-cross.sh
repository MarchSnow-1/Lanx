#!/bin/sh
# 对 Agent 做关闭 TLS 的跨目标 cargo check，用于验证核心代码的跨平台可编译性
# 需要先为每个目标执行 rustup target add
#
# Run cross-target cargo check on the Agent without TLS to verify that the core code compiles across platforms
# Run rustup target add for each target first
set -eu

targets="
x86_64-unknown-linux-gnu
aarch64-unknown-linux-gnu
x86_64-unknown-linux-musl
aarch64-unknown-linux-musl
i686-unknown-linux-gnu
armv7-unknown-linux-gnueabihf
riscv64gc-unknown-linux-gnu
powerpc64le-unknown-linux-gnu
s390x-unknown-linux-gnu
x86_64-apple-darwin
aarch64-apple-darwin
x86_64-pc-windows-msvc
i686-pc-windows-msvc
aarch64-pc-windows-msvc
x86_64-unknown-freebsd
"

for target in $targets; do
    echo "checking agent (no TLS) for $target"
    cargo check -p lanx-agent --no-default-features --target "$target"
done
echo "all targets passed cargo check"
