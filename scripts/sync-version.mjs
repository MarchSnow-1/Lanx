#!/usr/bin/env node
// 版本同步脚本：在根目录执行 npm version 时将 package.json 的版本号同步写入 web/package.json 与 Cargo.toml，并刷新 Cargo.lock 后暂存
// Version sync script: mirrors the root package.json version into web/package.json and Cargo.toml, refreshes Cargo.lock, and stages them during npm version

import { spawnSync } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const repoRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const rootPkgPath = join(repoRoot, 'package.json');
const webPkgPath = join(repoRoot, 'web', 'package.json');
const cargoTomlPath = join(repoRoot, 'Cargo.toml');

const rootPkg = JSON.parse(readFileSync(rootPkgPath, 'utf8'));
const version = rootPkg.version;
if (typeof version !== 'string' || !version.trim()) {
  throw new Error('Root package.json is missing a valid version field');
}

const webRaw = readFileSync(webPkgPath, 'utf8');
const webPkg = JSON.parse(webRaw);
const indent = webRaw.includes('\t"name"') ? '\t' : 2;
webPkg.version = version;
writeFileSync(webPkgPath, `${JSON.stringify(webPkg, null, indent)}\n`, 'utf8');

// 仅替换 [workspace.package] 段内的 version 字段，避免误改依赖版本
// Replace only the version field inside [workspace.package] so dependency versions are untouched
const cargoRaw = readFileSync(cargoTomlPath, 'utf8');
const eol = cargoRaw.includes('\r\n') ? '\r\n' : '\n';
const cargoLines = cargoRaw.split(/\r?\n/);
let inWorkspacePackage = false;
let updatedCargo = false;
for (let i = 0; i < cargoLines.length; i += 1) {
  const line = cargoLines[i];
  if (/^\s*\[/.test(line)) {
    inWorkspacePackage = /^\s*\[workspace\.package\]\s*$/.test(line);
    continue;
  }
  if (inWorkspacePackage && /^\s*version\s*=\s*"[^"]*"\s*$/.test(line)) {
    cargoLines[i] = line.replace(/"[^"]*"/, `"${version}"`);
    updatedCargo = true;
    break;
  }
}
if (!updatedCargo) {
  throw new Error('Could not locate version field in [workspace.package] of Cargo.toml');
}
writeFileSync(cargoTomlPath, cargoLines.join(eol), 'utf8');

const lockUpdate = spawnSync('cargo', ['update', '--workspace', '--offline'], {
  cwd: repoRoot,
  stdio: 'inherit',
});
if (lockUpdate.status !== 0) {
  throw new Error(`cargo update --workspace --offline failed with status ${lockUpdate.status ?? 'unknown'}`);
}

const gitAdd = spawnSync('git', ['add', 'web/package.json', 'Cargo.toml', 'Cargo.lock'], {
  cwd: repoRoot,
  stdio: 'inherit',
});
if (gitAdd.status !== 0) {
  process.exit(gitAdd.status ?? 1);
}
console.log(`[sync-version] synced web/package.json, Cargo.toml, and Cargo.lock to ${version}`);
