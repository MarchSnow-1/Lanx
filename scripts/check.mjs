// 统一检查与测试运行器：依次执行 Rust、前端与冒烟检查，并在结尾打印通过情况、耗时与失败详情
// Unified check and test runner: runs Rust, web, and smoke checks in sequence and prints a summary with status, duration, and failure details

import { spawn } from 'node:child_process';

const STAGES = {
  rust: [
    { name: 'rust:fmt', command: 'cargo', args: ['fmt', '--all', '--', '--check'] },
    {
      name: 'rust:clippy',
      command: 'cargo',
      args: ['clippy', '--workspace', '--all-targets', '--', '-D', 'warnings'],
    },
    { name: 'rust:test', command: 'cargo', args: ['test', '--workspace', '--locked'] },
  ],
  web: [
    { name: 'web:lint', command: 'pnpm', args: ['--dir', 'web', 'run', 'check'] },
    { name: 'web:typecheck', command: 'pnpm', args: ['--dir', 'web', 'run', 'typecheck'] },
    { name: 'web:test', command: 'pnpm', args: ['--dir', 'web', 'run', 'test'] },
  ],
  smoke: [{ name: 'smoke', command: 'node', args: ['scripts/test.mjs'] }],
};

const MAX_TAIL_LINES = 35;

function runStage(stage) {
  return new Promise((resolve) => {
    const label = `${stage.command} ${stage.args.join(' ')}`;
    console.log(`\n==> [${stage.name}] ${label}`);
    const started = Date.now();
    let captured = '';

    const child = spawn(stage.command, stage.args, {
      stdio: ['inherit', 'pipe', 'pipe'],
      shell: process.platform === 'win32' && stage.command === 'pnpm',
    });

    const onChunk = (stream, chunk) => {
      stream.write(chunk);
      captured += chunk.toString('utf8');
      if (captured.length > 64 * 1024) {
        captured = captured.slice(-64 * 1024);
      }
    };

    child.stdout.on('data', (chunk) => onChunk(process.stdout, chunk));
    child.stderr.on('data', (chunk) => onChunk(process.stderr, chunk));

    child.on('error', (error) => {
      const durationMs = Date.now() - started;
      resolve({
        name: stage.name,
        command: label,
        ok: false,
        code: 1,
        durationMs,
        tail: error.message,
      });
    });

    child.on('close', (code) => {
      const durationMs = Date.now() - started;
      const lines = captured.trimEnd().split(/\r?\n/);
      const tail = lines.slice(-MAX_TAIL_LINES).join('\n');
      resolve({
        name: stage.name,
        command: label,
        ok: code === 0,
        code: code ?? 1,
        durationMs,
        tail,
      });
    });
  });
}

function formatDuration(ms) {
  return `${(ms / 1000).toFixed(2)}s`;
}

async function main() {
  const requested = process.argv.slice(2);
  const groups = requested.length > 0 ? requested : ['rust', 'web'];
  const stages = [];
  for (const group of groups) {
    if (!STAGES[group]) {
      console.error(`Unknown check group: ${group}. Expected one of: ${Object.keys(STAGES).join(', ')}`);
      process.exit(2);
    }
    stages.push(...STAGES[group]);
  }

  const results = [];
  const totalStart = Date.now();
  for (const stage of stages) {
    results.push(await runStage(stage));
  }
  const totalMs = Date.now() - totalStart;
  const passed = results.filter((item) => item.ok).length;
  const failed = results.filter((item) => !item.ok);

  console.log('\n==================== Check Summary ====================');
  for (const item of results) {
    const status = item.ok ? '[PASS]' : `[FAIL exit=${item.code}]`;
    console.log(`${status.padEnd(16)} ${item.name.padEnd(16)} ${formatDuration(item.durationMs)}`);
  }
  console.log('-------------------------------------------------------');
  console.log(
    `Total: ${results.length} | Passed: ${passed} | Failed: ${failed.length} | Duration: ${formatDuration(totalMs)}`,
  );

  if (failed.length > 0) {
    console.log('\n=================== Failure Details ===================');
    for (const item of failed) {
      console.log(`\n--- ${item.name} (${item.command}) ---`);
      console.log(item.tail || '(no output captured)');
    }
    process.exit(1);
  }
}

await main();
