#!/usr/bin/env node
// Lanx 开发启动入口：自动构建当前平台，启动宿主服务端与一个宿主子 lanx-agent，保持运行并在控制台显示登录地址、随机管理员用户名与密码、Agent 信息
// 传入 --wsl 时在同一宿主服务端上额外启动一个 WSL 内的 Linux lanx-agent；所有 Agent 都连接宿主服务端，按 Ctrl+C 统一停止并清理
//
// Lanx development launcher: build the current platform, start the host server and one child lanx-agent, stay running, and print the Web URL, random admin username and password, and agent details
// With --wsl, start one additional Linux lanx-agent inside WSL against the same host server; every agent connects to the host server and Ctrl+C stops and cleans up everything

import { spawn, spawnSync } from 'node:child_process';
import { argon2Sync, randomBytes } from 'node:crypto';
import { chmodSync, existsSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:net';
import { dirname, join, resolve } from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

const repoRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const isWindows = process.platform === 'win32';
const runRoot = join(repoRoot, '.dev', 'dev-run');
const wantWsl = process.argv.includes('--wsl');
const hostTargets = {
  'win32:x64': 'x86_64-pc-windows-msvc',
  'win32:arm64': 'aarch64-pc-windows-msvc',
  'linux:x64': 'x86_64-unknown-linux-gnu',
  'linux:arm64': 'aarch64-unknown-linux-gnu',
  'darwin:x64': 'x86_64-apple-darwin',
  'darwin:arm64': 'aarch64-apple-darwin',
};
const hostTarget = hostTargets[`${process.platform}:${process.arch}`];
const hostExe = isWindows ? '.exe' : '';
const releaseServerPath = join(repoRoot, 'dist', hostTarget ?? '', `lanx-server${hostExe}`);
const releaseAgentPath = join(repoRoot, 'dist', hostTarget ?? '', `lanx-agent${hostExe}`);
const debugServerPath = join(repoRoot, 'target', 'debug', `lanx-server${hostExe}`);
const debugAgentPath = join(repoRoot, 'target', 'debug', `lanx-agent${hostExe}`);
const sleep = (ms) => new Promise((resolveSleep) => setTimeout(resolveSleep, ms));
const children = [];
let wslAgent = null;
let wslDistro = null;
let shuttingDown = false;
let keepAlive = null;

function b64(buf) {
  return buf.toString('base64').replace(/=+$/u, '');
}

export function passwordHash(password, salt) {
  const tag = argon2Sync('argon2id', {
    message: Buffer.from(password),
    nonce: salt,
    parallelism: 1,
    tagLength: 32,
    memory: 19456,
    passes: 2,
  });
  return `$argon2id$v=19$m=19456,t=2,p=1$${b64(salt)}$${b64(tag)}`;
}

function randomPassword() {
  return randomBytes(18).toString('base64url');
}

export function randomAdminUsername() {
  return `admin-${randomBytes(4).toString('hex')}`;
}

function getFreePort() {
  return new Promise((resolvePort, reject) => {
    const probe = createServer();
    probe.unref();
    probe.once('error', reject);
    probe.listen(0, '127.0.0.1', () => {
      const address = probe.address();
      const port = typeof address === 'object' && address ? address.port : 0;
      probe.close(() => resolvePort(port));
    });
  });
}

export function tomlString(value) {
  return JSON.stringify(String(value));
}

function sqliteDsn(path) {
  return `sqlite://${path.replace(/\\/gu, '/')}`;
}

export function serverToml(port, username, hash, dbPath, agentPort = port) {
  return [
    '[web]',
    `listen = ${tomlString(`127.0.0.1:${port}`)}`,
    'public_homepage = true',
    '',
    '[agent]',
    `listen = ${tomlString(`127.0.0.1:${agentPort}`)}`,
    'offline_after_seconds = 30',
    '',
    '[storage]',
    `database = ${tomlString(sqliteDsn(dbPath))}`,
    '',
    '[admin]',
    `username = ${tomlString(username)}`,
    `password_hash = ${tomlString(hash)}`,
    '',
    '[limits]',
    'min_report_interval_ms = 0',
    '',
  ].join('\n');
}

export function agentToml(server, agentId, token) {
  return [
    `server = ${tomlString(server)}`,
    `agent_id = ${tomlString(agentId)}`,
    `token = ${tomlString(token)}`,
    `interval_seconds = 1`,
    `timeout_seconds = 5`,
    '',
  ].join('\n');
}

function streamPrefixed(child, prefix) {
  let buffer = '';
  const handle = (chunk) => {
    buffer += String(chunk);
    let newline = buffer.indexOf('\n');
    while (newline !== -1) {
      const line = buffer.slice(0, newline).replace(/\r$/u, '');
      buffer = buffer.slice(newline + 1);
      if (line) {
        console.log(`${prefix} ${line}`);
      }
      newline = buffer.indexOf('\n');
    }
  };
  child.stdout.on('data', handle);
  child.stderr.on('data', handle);
}

function launch(binary, env, prefix) {
  const child = spawn(binary, [], {
    cwd: repoRoot,
    env,
    stdio: ['ignore', 'pipe', 'pipe'],
    windowsHide: true,
  });
  streamPrefixed(child, prefix);
  return child;
}

function stopChild(child) {
  if (!child || child.exitCode !== null) {
    return;
  }
  if (isWindows) {
    spawnSync('taskkill', ['/PID', String(child.pid), '/T', '/F'], {
      stdio: 'ignore',
      windowsHide: true,
    });
    return;
  }
  try {
    child.kill('SIGTERM');
  } catch {
    // 进程可能在检查与发送信号之间已经退出
    // The process may already have exited between the check and the signal
  }
}

function shellSingleQuote(value) {
  return `'${String(value).replace(/'/gu, `'\\''`)}'`;
}

function cleanupWslAgent(distro, workDir) {
  if (!distro || !workDir) {
    return;
  }
  const pidFile = shellSingleQuote(`${workDir}/agent.pid`);
  const binPattern = shellSingleQuote(`${workDir}/lanx-agent`);
  const dirArg = shellSingleQuote(workDir);
  const command = `if [ -f ${pidFile} ]; then kill -9 "$(cat ${pidFile})" 2>/dev/null || true; fi; pkill -9 -f ${binPattern} 2>/dev/null || true; rm -rf ${dirArg}`;
  spawnSync('wsl.exe', ['-d', distro, '--', 'bash', '-c', command], {
    encoding: 'utf8',
    timeout: 15000,
    windowsHide: true,
  });
}

async function shutdown(code) {
  if (shuttingDown) {
    return;
  }
  shuttingDown = true;
  if (keepAlive) {
    clearInterval(keepAlive);
  }
  if (wslAgent) {
    cleanupWslAgent(wslDistro, wslAgent.workDir);
    stopChild(wslAgent.child);
  }
  for (const child of children) {
    stopChild(child);
  }
  await sleep(150);
  for (const child of children) {
    if (child.exitCode === null) {
      stopChild(child);
    }
  }
  if (wslAgent && wslAgent.child.exitCode === null) {
    stopChild(wslAgent.child);
  }
  process.exit(code);
}

async function waitFor(description, timeoutMs, probe) {
  const deadline = Date.now() + timeoutMs;
  let lastError = '';
  while (Date.now() < deadline) {
    try {
      if (await probe()) {
        return;
      }
    } catch (error) {
      lastError = error instanceof Error ? error.message : String(error);
    }
    await sleep(200);
  }
  throw new Error(`${description} timed out${lastError ? `: ${lastError}` : ''}`);
}

async function httpJson(base, path, { method = 'GET', cookie, body } = {}) {
  const headers = {};
  if (cookie) {
    headers.Cookie = cookie;
  }
  if (body !== undefined) {
    headers['Content-Type'] = 'application/json';
  }
  const response = await fetch(`${base}${path}`, {
    method,
    headers,
    body: body === undefined ? undefined : JSON.stringify(body),
    signal: AbortSignal.timeout(5000),
  });
  const text = await response.text();
  let json = null;
  try {
    json = JSON.parse(text);
  } catch {
    json = null;
  }
  return { status: response.status, json, headers: response.headers };
}

function wslPath(distro, winPath) {
  const result = spawnSync(
    'wsl.exe',
    ['-d', distro, '--', 'wslpath', '-a', '-u', winPath.replace(/\\/gu, '/')],
    {
    encoding: 'utf8',
    timeout: 15000,
    windowsHide: true,
    },
  );
  if (result.error || result.status !== 0) {
    throw new Error(`wslpath failed: ${result.stderr || result.error?.message || ''}`);
  }
  return String(result.stdout).trim();
}

function startWslAgent(distro, port, agentId, token, linuxAgent) {
  if (!existsSync(linuxAgent)) {
    throw new Error(`missing Linux agent binary: ${linuxAgent}`);
  }
  const agentInWsl = wslPath(distro, linuxAgent);
  const workDir = `/tmp/lanx-dev-${randomBytes(6).toString('hex')}`;
  const scriptLines = [
    'set -euo pipefail',
    `work=${shellSingleQuote(workDir)}`,
    `trap 'rm -rf "$work"' EXIT`,
    `rm -rf "$work"`,
    `mkdir -p "$work"`,
    `cp ${shellSingleQuote(agentInWsl)} "$work/lanx-agent"`,
    `chmod 700 "$work/lanx-agent"`,
    `if ! (exec 3<>/dev/tcp/127.0.0.1/${port}) 2>/dev/null; then echo "[wsl] cannot reach host server at 127.0.0.1:${port}" >&2; exit 1; fi`,
    `cat > "$work/agent.toml" <<'LANX_AGENT'`,
    `server = "http://127.0.0.1:${port}"`,
    `agent_id = "${agentId}"`,
    `token = "${token}"`,
    `interval_seconds = 1`,
    `timeout_seconds = 5`,
    `LANX_AGENT`,
    `chmod 600 "$work/agent.toml"`,
    `echo "[wsl] agent ${agentId} connecting to http://127.0.0.1:${port}"`,
    `echo $$ > "$work/agent.pid"`,
    `export LANX_CONFIG="$work/agent.toml"`,
    `exec "$work/lanx-agent"`,
  ];
  const child = spawn('wsl.exe', ['-d', distro, '--', 'bash', '-s'], {
    cwd: repoRoot,
    env: process.env,
    stdio: ['pipe', 'pipe', 'pipe'],
    windowsHide: true,
  });
  streamPrefixed(child, '[wsl-agent]');
  child.stdin.end(`${scriptLines.join('\n')}\n`);
  return { child, workDir };
}

function detectWslDistro() {
  if (!isWindows) {
    return null;
  }
  const listed = spawnSync('wsl.exe', ['-l', '-q'], {
    encoding: 'buffer',
    timeout: 15000,
    windowsHide: true,
  });
  if (listed.error || listed.status !== 0 || !listed.stdout) {
    return null;
  }
  const raw = listed.stdout;
  const text = raw.includes(0) ? raw.toString('utf16le') : raw.toString('utf8');
  const names = text
    .replace(/\u0000/gu, '')
    .split(/\r?\n/u)
    .map((name) => name.trim())
    .filter(Boolean);
  return (
    names.find((name) => /^ubuntu/iu.test(name)) ??
    names.find((name) => !/^docker-desktop/iu.test(name)) ??
    null
  );
}

async function main() {
  if (!hostTarget) {
    throw new Error(`unsupported host platform: ${process.platform}/${process.arch}`);
  }
  wslDistro = wantWsl ? detectWslDistro() : null;
  if (wantWsl) {
    console.log(
      wslDistro
        ? `[dev] WSL detected: ${wslDistro}; one WSL agent will connect to the host server`
        : '[dev] no WSL distribution detected; starting host server and host agent only',
    );
  }
  const serverPath = debugServerPath;
  const agentPath = debugAgentPath;
  const linuxDebugAgentPath = join(repoRoot, 'target', 'x86_64-unknown-linux-gnu', 'debug', 'lanx-agent');

  // 开发模式统一使用 vite 快速打包与 cargo debug 增量构建，跳过全量单测与 LTO
  // Development mode uses fast vite build and incremental cargo debug build, skipping full tests and LTO
  const pnpmCmd = isWindows ? 'pnpm.cmd' : 'pnpm';
  console.log('[dev] build web: pnpm --dir web run build');
  const webBuild = spawnSync(pnpmCmd, ['--dir', 'web', 'run', 'build'], {
    cwd: repoRoot,
    env: process.env,
    stdio: 'inherit',
    shell: isWindows,
  });
  if (webBuild.error) {
    throw new Error(`web build failed to start: ${webBuild.error.message}`);
  }
  if (webBuild.status !== 0) {
    throw new Error(`web build failed with exit code ${webBuild.status}`);
  }
  console.log('[dev] build rust (debug + dev-quick-login): cargo build -p lanx-server --features dev-quick-login && cargo build -p lanx-agent');
  const rustBuild = spawnSync('cargo', ['build', '-p', 'lanx-server', '--features', 'dev-quick-login'], {
    cwd: repoRoot,
    env: process.env,
    stdio: 'inherit',
  });
  if (rustBuild.error) {
    throw new Error(`rust build failed to start: ${rustBuild.error.message}`);
  }
  if (rustBuild.status !== 0) {
    throw new Error(`rust build failed with exit code ${rustBuild.status}`);
  }
  const agentBuild = spawnSync('cargo', ['build', '-p', 'lanx-agent'], {
    cwd: repoRoot,
    env: process.env,
    stdio: 'inherit',
  });
  if (agentBuild.error) {
    throw new Error(`agent build failed to start: ${agentBuild.error.message}`);
  }
  if (agentBuild.status !== 0) {
    throw new Error(`agent build failed with exit code ${agentBuild.status}`);
  }
  if (wslDistro) {
    console.log('[dev] build WSL agent (debug): cargo zigbuild -p lanx-agent --target x86_64-unknown-linux-gnu.2.17');
    const wslBuild = spawnSync(
      'cargo',
      ['zigbuild', '-p', 'lanx-agent', '--target', 'x86_64-unknown-linux-gnu.2.17'],
      {
        cwd: repoRoot,
        env: process.env,
        stdio: 'inherit',
      },
    );
    if (wslBuild.error || wslBuild.status !== 0 || !existsSync(linuxDebugAgentPath)) {
      throw new Error(
        'Linux x86_64 debug agent build failed; install cargo-zigbuild and zig on PATH or set CARGO_ZIGBUILD and ZIG, then rerun npm run dev1',
      );
    }
  }
  if (!existsSync(serverPath) || !existsSync(agentPath)) {
    throw new Error(`missing host binaries: ${serverPath}, ${agentPath}`);
  }

  const port = await getFreePort();
  const adminUsername = randomAdminUsername();
  const password = randomPassword();
  const hash = passwordHash(password, randomBytes(16));
  const base = `http://127.0.0.1:${port}`;
  const serverConfig = join(runRoot, 'server.toml');
  const dbPath = join(runRoot, 'lanx.db');
  rmSync(runRoot, { recursive: true, force: true });
  mkdirSync(runRoot, { recursive: true });
  writeFileSync(serverConfig, serverToml(port, adminUsername, hash, dbPath));
  if (!isWindows) {
    chmodSync(serverConfig, 0o600);
  }

  process.on('SIGINT', () => {
    console.log('\n[dev] stopping...');
    void shutdown(0);
  });
  process.on('SIGTERM', () => {
    void shutdown(0);
  });

  try {
    const server = launch(
      serverPath,
      { ...process.env, LANX_CONFIG: serverConfig },
      '[server]',
    );
    children.push(server);
    server.on('exit', (code, signal) => {
      if (!shuttingDown) {
        console.error(`[dev] server exited (${code ?? signal})`);
        void shutdown(1);
      }
    });
    await waitFor('server health', 20000, async () => {
      if (server.exitCode !== null) {
        throw new Error(`server exited (${server.exitCode})`);
      }
      const response = await httpJson(base, '/api/v1/health');
      return response.status === 200;
    });

    const login = await httpJson(base, '/api/v1/auth/login', {
      method: 'POST',
      body: { username: adminUsername, password },
    });
    if (login.status !== 200 || login.json?.ok !== true) {
      throw new Error(`login failed: status ${login.status} body ${JSON.stringify(login.json)}`);
    }
    const setCookie = login.headers.getSetCookie?.() ?? [];
    const cookie = setCookie[0]?.split(';')[0] ?? '';
    if (!cookie) {
      throw new Error('login did not return a session cookie');
    }

    const createAgent = async () => {
      const response = await httpJson(base, '/api/v1/admin/agents', {
        method: 'POST',
        cookie,
        body: {},
      });
      const token = response.json?.token;
      const agentId = response.json?.agent_id;
      if (
        response.status !== 200 ||
        response.json?.ok !== true ||
        !agentId ||
        !/^[0-9a-f]{64}$/u.test(token ?? '')
      ) {
        throw new Error(`create agent failed: status ${response.status} body ${JSON.stringify(response.json)}`);
      }
      return { agentId, token };
    };

    const hostAgentInfo = await createAgent();
    const hostAgentDir = join(runRoot, 'agents', hostAgentInfo.agentId);
    mkdirSync(hostAgentDir, { recursive: true });
    const hostAgentConfig = join(hostAgentDir, 'agent.toml');
    writeFileSync(hostAgentConfig, agentToml(base, hostAgentInfo.agentId, hostAgentInfo.token));
    if (!isWindows) {
      chmodSync(hostAgentConfig, 0o600);
    }
    const hostAgent = launch(
      agentPath,
      { ...process.env, LANX_CONFIG: hostAgentConfig },
      '[host-agent]',
    );
    children.push(hostAgent);
    hostAgent.on('exit', (code, signal) => {
      if (!shuttingDown) {
        console.warn(`[dev] host agent exited (${code ?? signal})`);
      }
    });

    console.log('');
    console.log(`[dev] Web UI:         ${base}/`);
    console.log(`[dev] Admin console:  ${base}/admin`);
    console.log(`[dev] Admin login:    username=${adminUsername} password=${password}`);
    const quickLoginUrl = `${base}/api/v1/dev/quick-login?u=${encodeURIComponent(adminUsername)}&p=${encodeURIComponent(password)}&next=/admin`;
    console.log(`[dev] Quick login:    ${quickLoginUrl}`);
    console.log(`[dev] Host agent:     ${hostAgentInfo.agentId}`);
    if (wslDistro) {
      const wslAgentInfo = await createAgent();
      wslAgent = startWslAgent(
        wslDistro,
        port,
        wslAgentInfo.agentId,
        wslAgentInfo.token,
        linuxDebugAgentPath,
      );
      wslAgent.child.on('exit', (code, signal) => {
        if (!shuttingDown) {
          console.warn(`[dev] WSL agent exited (${code ?? signal})`);
        }
      });
      console.log(`[dev] WSL agent:      ${wslAgentInfo.agentId} (distro ${wslDistro})`);
    }
    console.log('[dev] Press Ctrl+C to stop the server and agents');
    console.log('');

    const expected = wslAgent ? 2 : 1;
    await waitFor('agents online', 30000, async () => {
      const response = await httpJson(base, '/api/v1/public/agents');
      const agents = response.json?.agents ?? [];
      return agents.filter((agent) => agent.online === true).length >= expected;
    });
    const agents = await httpJson(base, '/api/v1/public/agents');
    for (const agent of agents.json?.agents ?? []) {
      if (agent.online === true) {
        console.log(`[dev] online: ${agent.agent_id} (${agent.hostname || 'pending hostname'})`);
      }
    }
    keepAlive = setInterval(() => {}, 60000);
    await new Promise(() => {});
  } catch (error) {
    console.error(`[dev] FAIL ${error instanceof Error ? error.message : String(error)}`);
    await shutdown(1);
  }
}

const entryPath = process.argv[1] ? resolve(process.argv[1]) : '';
const modulePath = fileURLToPath(import.meta.url);
const invokedDirectly =
  entryPath !== '' &&
  (process.platform === 'win32'
    ? entryPath.toLowerCase() === modulePath.toLowerCase()
    : entryPath === modulePath);
if (invokedDirectly) {
  main().catch((error) => {
    console.error(`[dev] FAIL ${error instanceof Error ? error.message : String(error)}`);
    process.exitCode = 1;
  });
}
