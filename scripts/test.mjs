#!/usr/bin/env node
// Lanx 自动冒烟测试：构建当前平台，在本地启动宿主服务端与两个子 lanx-agent，断言登录、公开与私有 API、指标、流量和管理接口后退出
// 该命令不调用 WSL；需要同时验证 WSL 内 Agent 时使用 npm run dev -- --wsl 启动开发环境人工查看
//
// Lanx automated smoke test: build the current platform, start the host server and two child lanx-agent processes, assert login, public and private APIs, metrics, traffic and admin endpoints, then exit
// This command does not invoke WSL; use npm run dev -- --wsl to run a development environment that includes an agent inside WSL

import { spawn, spawnSync } from 'node:child_process';
import { argon2Sync, randomBytes } from 'node:crypto';
import {
  chmodSync,
  closeSync,
  existsSync,
  mkdirSync,
  openSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { createServer } from 'node:net';
import { dirname, join, resolve } from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

const repoRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const isWindows = process.platform === 'win32';
const runRoot = join(repoRoot, '.dev', 'dev-run');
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
const serverPath = join(repoRoot, 'dist', hostTarget ?? '', `lanx-server${hostExe}`);
const agentPath = join(repoRoot, 'dist', hostTarget ?? '', `lanx-agent${hostExe}`);
const adminUsername = `admin-${randomBytes(4).toString('hex')}`;
const sleep = (ms) => new Promise((resolveSleep) => setTimeout(resolveSleep, ms));

function b64(buf) {
  return buf.toString('base64').replace(/=+$/u, '');
}

function passwordHash(password, salt) {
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

function tomlString(value) {
  return JSON.stringify(String(value));
}

function sqliteDsn(path) {
  return `sqlite://${path.replace(/\\/gu, '/')}`;
}

function serverToml(port, username, hash, dbPath) {
  return [
    `listen = ${tomlString(`127.0.0.1:${port}`)}`,
    `database = ${tomlString(sqliteDsn(dbPath))}`,
    `min_report_interval_ms = 0`,
    `offline_after_seconds = 30`,
    `public_homepage = true`,
    `admin_username = ${tomlString(username)}`,
    `admin_password_hash = ${tomlString(hash)}`,
    '',
  ].join('\n');
}

function agentToml(server, agentId, token) {
  return [
    `server = ${tomlString(server)}`,
    `agent_id = ${tomlString(agentId)}`,
    `token = ${tomlString(token)}`,
    `interval_seconds = 1`,
    `timeout_seconds = 5`,
    '',
  ].join('\n');
}

function launch(binary, env, logPath) {
  const logFd = openSync(logPath, 'a');
  const child = spawn(binary, [], {
    cwd: repoRoot,
    env,
    stdio: ['ignore', logFd, logFd],
    windowsHide: true,
  });
  closeSync(logFd);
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

function readLog(path) {
  try {
    return readFileSync(path, 'utf8');
  } catch {
    return '';
  }
}

async function main() {
  if (!hostTarget) {
    throw new Error(`unsupported host platform: ${process.platform}/${process.arch}`);
  }
  const forceBuild = process.argv.includes('--build');
  const skipBuild = process.argv.includes('--skip-build');
  const hasBinaries = existsSync(serverPath) && existsSync(agentPath);
  if (!forceBuild && hasBinaries) {
    console.log(`[test] skip build: reusing ${serverPath} and ${agentPath} (pass --build to rebuild)`);
  } else if (skipBuild && !hasBinaries) {
    throw new Error(`--skip-build passed but missing host binaries: ${serverPath}, ${agentPath}`);
  } else {
    console.log(`[test] build: node scripts/build.mjs --current`);
    const build = spawnSync(process.execPath, [join(repoRoot, 'scripts', 'build.mjs'), '--current'], {
      cwd: repoRoot,
      env: process.env,
      stdio: 'inherit',
    });
    if (build.error) {
      throw new Error(`build failed to start: ${build.error.message}`);
    }
    if (build.status !== 0) {
      throw new Error(`build failed with exit code ${build.status}`);
    }
  }
  if (!existsSync(serverPath) || !existsSync(agentPath)) {
    throw new Error(`missing host binaries: ${serverPath}, ${agentPath}`);
  }

  const port = await getFreePort();
  const password = randomBytes(18).toString('base64url');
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

  const children = [];
  let server = null;
  try {
    console.log(`[test] start host server ${base} (config ${serverConfig})`);
    server = launch(
      serverPath,
      { ...process.env, LANX_CONFIG: serverConfig },
      join(runRoot, 'server.log'),
    );
    children.push(server);
    await waitFor('server health', 20000, async () => {
      if (server.exitCode !== null) {
        throw new Error(`server exited (${server.exitCode})\n${readLog(join(runRoot, 'server.log'))}`);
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
    const anonymous = await httpJson(base, '/api/v1/agents');
    if (anonymous.status !== 401) {
      throw new Error(`unauthenticated agents API returned ${anonymous.status}`);
    }
    const wrongLogin = await httpJson(base, '/api/v1/auth/login', {
      method: 'POST',
      body: { username: adminUsername, password: 'example-wrong-password' },
    });
    if (wrongLogin.status !== 401) {
      throw new Error(`wrong login returned ${wrongLogin.status}`);
    }

    const created = [];
    for (let index = 0; index < 2; index += 1) {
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
      created.push({ agentId, token });
    }
    console.log(`[test] created ${created.length} agents via admin API`);

    for (const entry of created) {
      const agentDir = join(runRoot, 'agents', entry.agentId);
      mkdirSync(agentDir, { recursive: true });
      const agentConfig = join(agentDir, 'agent.toml');
      writeFileSync(agentConfig, agentToml(base, entry.agentId, entry.token));
      if (!isWindows) {
        chmodSync(agentConfig, 0o600);
      }
      const agent = launch(
        agentPath,
        { ...process.env, LANX_CONFIG: agentConfig },
        join(agentDir, 'agent.log'),
      );
      children.push(agent);
    }

    await waitFor('agents online', 30000, async () => {
      const response = await httpJson(base, '/api/v1/public/agents');
      const agents = response.json?.agents ?? [];
      return created.every((entry) =>
        agents.some((agent) => agent.agent_id === entry.agentId && agent.online === true),
      );
    });

    const publicAgents = await httpJson(base, '/api/v1/public/agents');
    if (publicAgents.status !== 200 || publicAgents.json?.ok !== true) {
      throw new Error('public agents API failed');
    }
    for (const agent of publicAgents.json.agents ?? []) {
      for (const forbidden of ['gpus', 'processes', 'connections', 'networks', 'disks']) {
        if (forbidden in agent) {
          throw new Error(`public agents API leaked field ${forbidden}`);
        }
      }
    }

    await waitFor('agent metrics', 30000, async () => {
      const response = await httpJson(base, '/api/v1/agents', { cookie });
      const agents = response.json?.agents ?? [];
      return created.every((entry) => {
        const agent = agents.find((item) => item.agent_id === entry.agentId);
        const metrics = agent?.latest?.metrics;
        if (!metrics) {
          return false;
        }
        if (!metrics.processes || typeof metrics.processes.total !== 'number') {
          return false;
        }
        if (process.platform === 'darwin') {
          return metrics.connections === null;
        }
        return (
          metrics.connections &&
          typeof metrics.connections.tcp === 'number' &&
          typeof metrics.connections.udp === 'number'
        );
      });
    });

    const adminAgents = await httpJson(base, '/api/v1/admin/agents', { cookie });
    if (adminAgents.status !== 200 || adminAgents.json?.ok !== true) {
      throw new Error('admin agents API failed');
    }
    const managed = adminAgents.json.agents ?? [];
    for (const entry of created) {
      const found = managed.find((agent) => agent.agent_id === entry.agentId);
      if (!found || found.source !== 'webui' || found.online !== true) {
        throw new Error(`admin agents API did not report ${entry.agentId} as an online webui agent`);
      }
    }

    const traffic = await httpJson(base, `/api/v1/agents/${created[0].agentId}/traffic`, { cookie });
    if (
      traffic.status !== 200 ||
      traffic.json?.ok !== true ||
      traffic.json?.timezone !== 'UTC' ||
      !Array.isArray(traffic.json?.days)
    ) {
      throw new Error(`traffic API failed: status ${traffic.status}`);
    }

    const detailAgents = (await httpJson(base, '/api/v1/agents', { cookie })).json?.agents ?? [];
    for (const entry of created) {
      const metrics = detailAgents.find((agent) => agent.agent_id === entry.agentId)?.latest?.metrics;
      console.log(
        `[ok] agent ${entry.agentId}: online, processes=${metrics?.processes?.total ?? 'n/a'}, tcp=${metrics?.connections?.tcp ?? 'n/a'}, udp=${metrics?.connections?.udp ?? 'n/a'}`,
      );
    }
    console.log(`[test] PASS host server + ${created.length} child agents + APIs`);
    console.log(`[test] logs: ${runRoot}`);
  } finally {
    for (const child of children) {
      stopChild(child);
    }
    await sleep(400);
    for (const child of children) {
      if (child.exitCode === null) {
        stopChild(child);
      }
    }
  }
}

main().catch((error) => {
  console.error(`[test] FAIL ${error instanceof Error ? error.message : String(error)}`);
  process.exitCode = 1;
});
