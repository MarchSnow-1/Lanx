// Lanx 开发启动纯函数测试：验证默认管理员用户名随机、server 与 agent TOML 结构、TOML 基础字符串转义以及导入不产生启动副作用
//
// Lanx dev launcher pure-function tests: verify random default admin usernames, server and agent TOML structure, TOML basic string escaping, and that importing has no startup side effects

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { dirname, resolve } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import {
  agentToml,
  passwordHash,
  randomAdminUsername,
  serverToml,
  tomlString,
} from './dev.mjs';

const repoRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const devModuleUrl = new URL('./dev.mjs', import.meta.url).href;

test('randomAdminUsername generates distinct admin-<8 hex> usernames', () => {
  const seen = new Set();
  for (let index = 0; index < 64; index += 1) {
    const username = randomAdminUsername();
    assert.match(username, /^admin-[0-9a-f]{8}$/u);
    seen.add(username);
  }
  assert.ok(seen.size > 1, 'admin usernames should be random');
});

test('serverToml embeds the generated admin username and argon2id hash without a plain password', () => {
  const password = 'example-password-value';
  const username = randomAdminUsername();
  const hash = passwordHash(password, randomBytes(16));
  assert.match(hash, /^\$argon2id\$v=19\$m=19456,t=2,p=1\$[A-Za-z0-9+/]+\$[A-Za-z0-9+/]+$/u);
  const toml = serverToml(9528, username, hash, 'example/lanx.db', 9529);
  assert.ok(toml.includes('[web]'));
  assert.ok(toml.includes('listen = "127.0.0.1:9528"'));
  assert.ok(toml.includes('[agent]'));
  assert.ok(toml.includes('listen = "127.0.0.1:9529"'));
  assert.ok(toml.includes('[storage]'));
  assert.ok(toml.includes('database = "sqlite://example/lanx.db"'));
  assert.ok(toml.includes('[admin]'));
  assert.ok(toml.includes(`username = "${username}"`));
  assert.ok(toml.includes(`password_hash = ${JSON.stringify(hash)}`));
  assert.ok(toml.includes('public_homepage = true'));
  assert.ok(!toml.includes(password));
});

test('serverToml normalizes a Windows-style database path to forward slashes', () => {
  const username = randomAdminUsername();
  const hash = passwordHash('example-password-value', randomBytes(16));
  const toml = serverToml(9527, username, hash, 'example\\data\\lanx.db');
  assert.ok(toml.includes('database = "sqlite://example/data/lanx.db"'));
});

test('tomlString escapes quotes, backslashes and control characters for TOML basic strings', () => {
  assert.equal(tomlString('a"b\\c\nd'), '"a\\"b\\\\c\\nd"');
});

test('agentToml carries the server URL, agent id and token', () => {
  const toml = agentToml('http://127.0.0.1:9528', 'agent-0123456789abcdef', 'example-token');
  assert.ok(toml.includes('server = "http://127.0.0.1:9528"'));
  assert.ok(toml.includes('agent_id = "agent-0123456789abcdef"'));
  assert.ok(toml.includes('token = "example-token"'));
  assert.ok(toml.includes('interval_seconds = 1'));
  assert.ok(toml.includes('timeout_seconds = 5'));
});

test('serverToml adds a web TLS section with normalized certificate paths', () => {
  const username = randomAdminUsername();
  const hash = passwordHash('example-password-value', randomBytes(16));
  const toml = serverToml(9443, username, hash, 'example/lanx.db', 9529, {
    cert: 'example\\tls\\cert.pem',
    key: 'example\\tls\\key.pem',
  });
  assert.ok(toml.includes('[web.tls]'));
  assert.ok(toml.includes('cert = "example/tls/cert.pem"'));
  assert.ok(toml.includes('key = "example/tls/key.pem"'));
  assert.ok(toml.indexOf('[web.tls]') < toml.indexOf('[agent]'));
});

test('importing dev.mjs does not start the development processes', () => {
  const loaded = spawnSync(
    process.execPath,
    ['--input-type=module', '-e', `await import(${JSON.stringify(devModuleUrl)});`],
    {
      cwd: repoRoot,
      encoding: 'utf8',
      timeout: 15000,
    },
  );
  assert.equal(loaded.error, undefined);
  assert.equal(loaded.status, 0, loaded.stderr);
  assert.equal(loaded.stdout, '');
  assert.equal(loaded.stderr, '');
});
