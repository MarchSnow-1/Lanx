#!/usr/bin/env node
// 版本同步脚本：在根目录执行 npm version 时将 package.json 的版本号同步写入 web/package.json 并暂存
// Version sync script: mirrors the root package.json version into web/package.json and stages it during npm version

import { spawnSync } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const repoRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const rootPkgPath = join(repoRoot, 'package.json');
const webPkgPath = join(repoRoot, 'web', 'package.json');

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

const gitAdd = spawnSync('git', ['add', 'web/package.json'], {
  cwd: repoRoot,
  stdio: 'inherit',
});
if (gitAdd.status !== 0) {
  process.exit(gitAdd.status ?? 1);
}
console.log(`[sync-version] synced web/package.json to ${version}`);
