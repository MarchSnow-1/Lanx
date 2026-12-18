#!/usr/bin/env node
// Lanx 构建入口：先构建前端，再按目标矩阵构建 release 二进制，并复制到 dist/<target>/lanx-agent(.exe) 与 dist/<target>/lanx-server(.exe)
// 目标矩阵：Windows x86_64 在 Windows 宿主原生构建，Windows aarch64 在缺少 ARM64 链接器时跳过；Linux x86_64 与 aarch64 用 cargo-zigbuild 构建 glibc 2.17 版本，需要从 PATH 或 CARGO_ZIGBUILD、ZIG 环境变量找到 cargo-zigbuild 与 zig；macOS x86_64 与 aarch64 只在 macOS 宿主链接，其他宿主跳过并打印原因
// 发布资产命名：lanx-agent-<version>-<target>[.exe] 与 lanx-server-<version>-<target>[.exe]，与 scripts/install.sh、scripts/install.ps1 下载的文件名一致
//
// Lanx build entry point: build the frontend first, then build release binaries for the target matrix and copy them to dist/<target>/lanx-agent(.exe) and dist/<target>/lanx-server(.exe)
// Target matrix: Windows x86_64 builds natively on a Windows host and Windows aarch64 is skipped when the ARM64 linker is missing; Linux x86_64 and aarch64 build glibc 2.17 binaries with cargo-zigbuild and need cargo-zigbuild and zig found on PATH or through the CARGO_ZIGBUILD and ZIG environment variables; macOS x86_64 and aarch64 link only on macOS hosts, and other hosts skip them with a printed reason
// Release asset names: lanx-agent-<version>-<target>[.exe] and lanx-server-<version>-<target>[.exe], matching the files downloaded by scripts/install.sh and scripts/install.ps1

import { spawnSync } from 'node:child_process';
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  statSync,
} from 'node:fs';
import { delimiter, dirname, join, resolve } from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

const repoRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const isWindows = process.platform === 'win32';
const binaries = ['lanx-agent', 'lanx-server'];

// 目标矩阵与 dist 输出目录一一对应；glibc 字段只用于 Linux 的 cargo-zigbuild 目标后缀
//
// The target matrix maps one to one onto the dist output directories; the glibc field is only used for the cargo-zigbuild target suffix on Linux
const TARGET_MATRIX = [
  { target: 'x86_64-pc-windows-msvc', family: 'windows' },
  { target: 'aarch64-pc-windows-msvc', family: 'windows' },
  { target: 'x86_64-unknown-linux-gnu', family: 'linux', glibc: '2.17' },
  { target: 'aarch64-unknown-linux-gnu', family: 'linux', glibc: '2.17' },
  { target: 'x86_64-apple-darwin', family: 'macos' },
  { target: 'aarch64-apple-darwin', family: 'macos' },
];

const USAGE = `Usage: node scripts/build.mjs [--current | --all]

  --current  build the frontend and the release binaries for the host target only (default)
  --all      build every target the host can produce and report skipped or failed targets

Output: dist/<target>/lanx-agent(.exe) and dist/<target>/lanx-server(.exe)
Release assets: lanx-agent-<version>-<target>[.exe] and lanx-server-<version>-<target>[.exe]
Zig cross builds look for cargo-zigbuild and zig on PATH; set CARGO_ZIGBUILD and ZIG to an executable or its directory to add other locations
`;

function usageError(message) {
  console.error(`[build] ${message}`);
  console.error(USAGE);
  process.exit(2);
}

function parseMode(args) {
  let mode = 'current';
  let explicit = false;
  for (const arg of args) {
    if (arg === '--help' || arg === '-h') {
      console.log(USAGE);
      process.exit(0);
    }
    if (arg === '--current' || arg === '--all') {
      const next = arg === '--all' ? 'all' : 'current';
      if (explicit && next !== mode) {
        usageError('--current and --all cannot be combined');
      }
      mode = next;
      explicit = true;
      continue;
    }
    usageError(`unknown argument: ${arg}`);
  }
  return mode;
}

function detectHostTarget() {
  const table = {
    'win32:x64': 'x86_64-pc-windows-msvc',
    'win32:arm64': 'aarch64-pc-windows-msvc',
    'linux:x64': 'x86_64-unknown-linux-gnu',
    'linux:arm64': 'aarch64-unknown-linux-gnu',
    'darwin:x64': 'x86_64-apple-darwin',
    'darwin:arm64': 'aarch64-apple-darwin',
  };
  const target = table[`${process.platform}:${process.arch}`];
  if (!target) {
    console.error(
      `[build] unsupported host platform/architecture: ${process.platform}/${process.arch}`,
    );
    process.exit(1);
  }
  return target;
}

function run(command, args, { env = process.env } = {}) {
  const result = spawnSync(command, args, {
    cwd: repoRoot,
    env,
    stdio: 'inherit',
  });
  if (result.error) {
    console.error(`[build] failed to start ${command}: ${result.error.message}`);
    return false;
  }
  if (result.status !== 0) {
    const reason = result.signal
      ? `signal ${result.signal}`
      : `exit code ${result.status}`;
    console.error(`[build] ${command} ${args.join(' ')} failed with ${reason}`);
    return false;
  }
  return true;
}

// pnpm 在 Windows 上以 .cmd 形式提供，需要由 shell 解析；传入的整条命令只由本文件的常量拼接，不含外部输入
//
// pnpm ships as a .cmd shim on Windows and needs a shell to resolve; the command passed in is assembled only from constants in this file and contains no external input
function runShell(commandLine, { env = process.env } = {}) {
  const result = spawnSync(commandLine, {
    cwd: repoRoot,
    env,
    stdio: 'inherit',
    shell: true,
  });
  if (result.error) {
    console.error(`[build] failed to start ${commandLine}: ${result.error.message}`);
    return false;
  }
  if (result.status !== 0) {
    const reason = result.signal
      ? `signal ${result.signal}`
      : `exit code ${result.status}`;
    console.error(`[build] ${commandLine} failed with ${reason}`);
    return false;
  }
  return true;
}

// 可选环境变量 CARGO_ZIGBUILD 与 ZIG 可指向可执行文件或所在目录；目录只追加到子进程 PATH，避免改动当前进程
//
// The optional CARGO_ZIGBUILD and ZIG variables may point to an executable or its directory; the directory is appended only to the child process PATH so the current process stays untouched
function zigEnvironment() {
  const env = { ...process.env };
  const dirs = [];
  for (const name of ['CARGO_ZIGBUILD', 'ZIG']) {
    const value = process.env[name];
    if (!value) {
      continue;
    }
    let stats;
    try {
      stats = statSync(value);
    } catch {
      console.warn(`[build] ${name} points to a missing path: ${value}`);
      continue;
    }
    const dir = stats.isDirectory() ? value : dirname(value);
    if (!dirs.includes(dir)) {
      dirs.push(dir);
    }
  }
  if (dirs.length === 0) {
    return env;
  }
  const key =
    Object.keys(env).find((name) => name.toUpperCase() === 'PATH') ?? 'PATH';
  env[key] = [...dirs, env[key] ?? ''].join(delimiter);
  return env;
}

function pathOf(env) {
  const entry = Object.entries(env).find(
    ([name]) => name.toUpperCase() === 'PATH',
  );
  return entry ? entry[1] : '';
}

function findExecutable(name, env) {
  const extensions = isWindows
    ? (process.env.PATHEXT ?? '.COM;.EXE;.BAT;.CMD')
        .split(';')
        .filter(Boolean)
    : [''];
  for (const dir of pathOf(env).split(delimiter)) {
    if (!dir) {
      continue;
    }
    for (const extension of extensions) {
      const candidate = join(dir, name + extension);
      try {
        if (statSync(candidate).isFile()) {
          return candidate;
        }
      } catch {
        // 候选文件不存在，继续扫描余下的 PATH 条目
        // Candidate is absent; keep scanning the remaining PATH entries
      }
    }
  }
  return null;
}

function zigCapability() {
  const env = zigEnvironment();
  const missing = [];
  if (!findExecutable('cargo-zigbuild', env)) {
    missing.push('cargo-zigbuild');
  }
  if (!findExecutable('zig', env)) {
    missing.push('zig');
  }
  return { env, missing };
}

function hasWindowsExtension(target) {
  const entry = TARGET_MATRIX.find((item) => item.target === target);
  return entry ? entry.family === 'windows' : target.includes('windows');
}

function publish(target, sourceDir) {
  const outDir = join(repoRoot, 'dist', target);
  mkdirSync(outDir, { recursive: true });
  const extension = hasWindowsExtension(target) ? '.exe' : '';
  for (const name of binaries) {
    const fileName = `${name}${extension}`;
    const source = join(sourceDir, fileName);
    if (!existsSync(source)) {
      throw new Error(`missing build output: ${source}`);
    }
    const destination = join(outDir, fileName);
    copyFileSync(source, destination);
    if (!isWindows) {
      chmodSync(destination, 0o755);
    }
  }
}

function buildWeb() {
  console.log(
    '[build] frontend: pnpm --dir web install --frozen-lockfile && pnpm --dir web run build:ci',
  );
  if (!runShell('pnpm --dir web install --frozen-lockfile')) {
    return false;
  }
  return runShell('pnpm --dir web run build:ci');
}

function cargoArgs(extra) {
  return [
    'build',
    '--release',
    '--locked',
    '-p',
    'lanx-agent',
    '-p',
    'lanx-server',
    ...extra,
  ];
}

function buildNative(target) {
  if (!run('cargo', cargoArgs([]))) {
    return 'failed';
  }
  publish(target, join(repoRoot, 'target', 'release'));
  return 'ok';
}

function buildZig(entry, env) {
  const zigTarget = entry.glibc
    ? `${entry.target}.${entry.glibc}`
    : entry.target;
  if (
    !run(
      'cargo',
      ['zigbuild', ...cargoArgs(['--target', zigTarget]).slice(1)],
      { env },
    )
  ) {
    return 'failed';
  }
  publish(entry.target, join(repoRoot, 'target', entry.target, 'release'));
  return 'ok';
}

function buildMac(entry) {
  if (!run('cargo', cargoArgs(['--target', entry.target]))) {
    return 'failed';
  }
  publish(entry.target, join(repoRoot, 'target', entry.target, 'release'));
  return 'ok';
}

function decideAction(entry, hostTarget, zig) {
  if (entry.family === 'linux') {
    if (zig.missing.length === 0) {
      return { action: 'zig' };
    }
    if (entry.target === hostTarget) {
      return {
        action: 'native',
        note: `cargo-zigbuild or zig not found on PATH or via CARGO_ZIGBUILD and ZIG (missing: ${zig.missing.join(', ')}); building the host target without them`,
      };
    }
    return {
      action: 'skip',
      reason: `requires cargo-zigbuild and zig on PATH or via CARGO_ZIGBUILD and ZIG (missing: ${zig.missing.join(', ')})`,
    };
  }
  if (entry.family === 'macos') {
    if (process.platform !== 'darwin') {
      return {
        action: 'skip',
        reason: 'macOS binaries must be linked on a macOS host',
      };
    }
    return { action: 'mac' };
  }
  if (entry.target === hostTarget) {
    return { action: 'native' };
  }
  if (entry.target === 'aarch64-pc-windows-msvc') {
    return {
      action: 'skip',
      reason:
        'requires an ARM64 MSVC linker and SDK; only a Windows ARM64 host builds this target natively',
    };
  }
  return {
    action: 'skip',
    reason: 'Windows x86_64 builds natively only on a Windows x86_64 host',
  };
}

function main() {
  const mode = parseMode(process.argv.slice(2));
  const hostTarget = detectHostTarget();
  console.log(`[build] mode: ${mode}; host target: ${hostTarget}`);

  if (!buildWeb()) {
    console.error('[build] frontend build failed; release binaries were not built');
    process.exit(1);
  }

  const entries =
    mode === 'all'
      ? TARGET_MATRIX
      : TARGET_MATRIX.filter((entry) => entry.target === hostTarget);
  const zig = mode === 'all' ? zigCapability() : null;
  if (zig && zig.missing.length > 0) {
    console.log(
      '[note] cargo-zigbuild and zig were not found; install them on PATH or set CARGO_ZIGBUILD and ZIG to the executable or its directory',
    );
  }
  const results = [];

  for (const entry of entries) {
    let status = 'failed';
    let detail = '';
    try {
      if (mode === 'current') {
        console.log(`[build] ${entry.target} natively with cargo`);
        status = buildNative(entry.target);
      } else {
        const decision = decideAction(entry, hostTarget, zig);
        if (decision.action === 'skip') {
          console.log(`[skip] ${entry.target}: ${decision.reason}`);
          results.push({ target: entry.target, status: 'skipped', detail: decision.reason });
          continue;
        }
        if (decision.note) {
          console.log(`[note] ${entry.target}: ${decision.note}`);
        }
        if (decision.action === 'zig') {
          console.log(
            `[build] ${entry.target} with cargo-zigbuild${entry.glibc ? ` (glibc ${entry.glibc})` : ''}`,
          );
          status = buildZig(entry, zig.env);
        } else if (decision.action === 'mac') {
          console.log(`[build] ${entry.target} with cargo on the macOS host`);
          status = buildMac(entry);
        } else {
          console.log(`[build] ${entry.target} natively with cargo`);
          status = buildNative(entry.target);
        }
      }
    } catch (error) {
      detail = error instanceof Error ? error.message : String(error);
      console.error(`[build] ${entry.target} failed: ${detail}`);
      status = 'failed';
    }
    if (status === 'ok') {
      const extension = hasWindowsExtension(entry.target) ? '.exe' : '';
      console.log(
        `[ok] ${entry.target}: dist/${entry.target}/lanx-agent${extension}, dist/${entry.target}/lanx-server${extension}`,
      );
    }
    results.push({ target: entry.target, status, detail });
  }

  const ok = results.filter((item) => item.status === 'ok');
  const skipped = results.filter((item) => item.status === 'skipped');
  const failed = results.filter((item) => item.status === 'failed');
  console.log('');
  console.log(
    `[summary] ok: ${ok.length}; skipped: ${skipped.length}; failed: ${failed.length}`,
  );
  for (const item of skipped) {
    console.log(`  [skip] ${item.target}: ${item.detail}`);
  }
  for (const item of failed) {
    console.log(`  [fail] ${item.target}`);
  }
  for (const item of ok) {
    const extension = hasWindowsExtension(item.target) ? '.exe' : '';
    console.log(
      `  release asset names: lanx-agent-<version>-${item.target}${extension}, lanx-server-<version>-${item.target}${extension}`,
    );
  }
  if (failed.length > 0 || ok.length === 0) {
    process.exitCode = 1;
  }
}

main();
