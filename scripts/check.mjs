// 统一检查与测试运行器：并行执行 web 与 rust 检查（先启动 web），最后按需执行冒烟测试并打印汇总与失败详情
// Unified check and test runner: runs web and rust groups in parallel (starting web first), then runs smoke tests when requested and prints a summary with failure details

import { spawn } from 'node:child_process';

const STAGES = {
  web: [
    { name: 'web:lint', command: 'pnpm', args: ['--dir', 'web', 'run', 'check'] },
    { name: 'web:typecheck', command: 'pnpm', args: ['--dir', 'web', 'run', 'typecheck'] },
    { name: 'web:test', command: 'pnpm', args: ['--dir', 'web', 'run', 'test'] },
  ],
  rust: [
    { name: 'rust:fmt', command: 'cargo', args: ['fmt', '--all', '--', '--check'] },
    {
      name: 'rust:clippy',
      command: 'cargo',
      args: ['clippy', '--workspace', '--all-targets', '--', '-D', 'warnings'],
    },
    { name: 'rust:test', command: 'cargo', args: ['test', '--workspace', '--locked'] },
  ],
  smoke: [{ name: 'smoke', command: 'node', args: ['scripts/test.mjs'] }],
};

const MAX_TAIL_LINES = 35;

function runStage(stage, buffered) {
  return new Promise((resolve) => {
    const label = `${stage.command} ${stage.args.join(' ')}`;
    if (!buffered) {
      console.log(`\n==> [${stage.name}] ${label}`);
    }
    const started = Date.now();
    let captured = '';

    const child = spawn(stage.command, stage.args, {
      stdio: ['inherit', 'pipe', 'pipe'],
      shell: process.platform === 'win32' && stage.command === 'pnpm',
    });

    const onChunk = (stream, chunk) => {
      if (!buffered) {
        stream.write(chunk);
      }
      captured += chunk.toString('utf8');
      if (captured.length > 64 * 1024) {
        captured = captured.slice(-64 * 1024);
      }
    };

    child.stdout.on('data', (chunk) => onChunk(process.stdout, chunk));
    child.stderr.on('data', (chunk) => onChunk(process.stderr, chunk));

    child.on('error', (error) => {
      const durationMs = Date.now() - started;
      if (buffered) {
        console.log(`\n==> [${stage.name}] ${label} [FAIL ${formatDuration(durationMs)}]`);
        console.error(error.message);
      }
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
      const ok = code === 0;
      const lines = captured.trimEnd().split(/\r?\n/);
      const tail = lines.slice(-MAX_TAIL_LINES).join('\n');
      if (buffered) {
        const tag = ok ? 'PASS' : `FAIL exit=${code ?? 1}`;
        console.log(`\n==> [${stage.name}] ${label} [${tag} ${formatDuration(durationMs)}]`);
        if (captured) {
          process.stdout.write(captured.endsWith('\n') ? captured : `${captured}\n`);
        }
      }
      resolve({
        name: stage.name,
        command: label,
        ok,
        code: code ?? 1,
        durationMs,
        tail,
      });
    });
  });
}

async function runGroup(group, buffered) {
  const results = [];
  for (const stage of STAGES[group]) {
    results.push(await runStage(stage, buffered));
  }
  return results;
}

function formatDuration(ms) {
  return `${(ms / 1000).toFixed(2)}s`;
}

async function main() {
  const requested = process.argv.slice(2);
  const groups = requested.length > 0 ? requested : ['web', 'rust'];
  for (const group of groups) {
    if (!STAGES[group]) {
      console.error(`Unknown check group: ${group}. Expected one of: ${Object.keys(STAGES).join(', ')}`);
      process.exit(2);
    }
  }

  const totalStart = Date.now();
  const hasWeb = groups.includes('web');
  const hasRust = groups.includes('rust');
  const results = [];

  if (hasWeb && hasRust) {
    console.log('[check] running web and rust checks in parallel (starting web first)...');
    const [webResults, rustResults] = await Promise.all([
      runGroup('web', true),
      runGroup('rust', true),
    ]);
    results.push(...webResults, ...rustResults);
  } else {
    for (const group of groups) {
      if (group === 'smoke') continue;
      results.push(...(await runGroup(group, false)));
    }
  }

  if (groups.includes('smoke')) {
    results.push(...(await runGroup('smoke', false)));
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
