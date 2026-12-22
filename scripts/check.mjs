// 统一检查与测试运行器：并行执行 web 与 rust 检查（先启动 web），最后按需执行冒烟测试并打印汇总、警告与失败详情
// Unified check and test runner: runs web and rust groups in parallel (starting web first), then runs smoke tests when requested and prints a summary with warnings and failure details

import { spawn } from 'node:child_process';

const STAGES = {
  locales: [
    { name: 'locales:sort', command: 'node', args: ['scripts/sort-locales.mjs', '--check'] },
  ],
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

function spawnCommand(command, args) {
  if (process.platform === 'win32' && command === 'pnpm') {
    return spawn('cmd.exe', ['/d', '/s', '/c', command, ...args], {
      stdio: ['inherit', 'pipe', 'pipe'],
      shell: false,
    });
  }
  return spawn(command, args, {
    stdio: ['inherit', 'pipe', 'pipe'],
    shell: false,
  });
}

function extractWarnings(output) {
  const warnings = [];
  const lines = output.split(/\r?\n/);
  for (const line of lines) {
    const trimmed = line.trim();
    if (/^Found \d+ warnings?\.$/.test(trimmed)) {
      continue;
    }
    if (
      /^warning(\[[^\]]+\])?:/.test(trimmed) ||
      /^\S+:\d+:\d+\s+lint\//.test(trimmed) ||
      /^\[DEP\d+\]/.test(trimmed)
    ) {
      warnings.push(trimmed);
    }
  }
  return warnings;
}

function runStage(stage, verbose) {
  return new Promise((resolve) => {
    const label = `${stage.command} ${stage.args.join(' ')}`;
    const started = Date.now();
    let captured = '';

    const child = spawnCommand(stage.command, stage.args);

    const onChunk = (stream, chunk) => {
      if (verbose) {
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
      console.log(`[FAIL] ${stage.name} (${formatDuration(durationMs)})`);
      console.error(error.message);
      resolve({
        name: stage.name,
        command: label,
        ok: false,
        code: 1,
        durationMs,
        warnings: [],
        tail: error.message,
      });
    });

    child.on('close', (code) => {
      const durationMs = Date.now() - started;
      const ok = code === 0;
      const lines = captured.trimEnd().split(/\r?\n/);
      const tail = lines.slice(-MAX_TAIL_LINES).join('\n');
      const warnings = extractWarnings(captured);
      if (!verbose) {
        const tag = ok
          ? warnings.length > 0
            ? `PASS ${warnings.length}w`
            : 'PASS'
          : `FAIL exit=${code ?? 1}`;
        console.log(`[${tag}] ${stage.name} (${formatDuration(durationMs)})`);
        if (!ok && captured) {
          process.stdout.write(captured.endsWith('\n') ? captured : `${captured}\n`);
        }
      }
      resolve({
        name: stage.name,
        command: label,
        ok,
        code: code ?? 1,
        durationMs,
        warnings,
        tail,
      });
    });
  });
}

async function runGroup(group, verbose) {
  const results = [];
  for (const stage of STAGES[group]) {
    results.push(await runStage(stage, verbose));
  }
  return results;
}

function formatDuration(ms) {
  return `${(ms / 1000).toFixed(2)}s`;
}

async function main() {
  const args = process.argv.slice(2);
  const verbose = args.includes('--verbose');
  const requested = args.filter((arg) => arg !== '--verbose');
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

  if (groups.includes('locales')) {
    results.push(...(await runGroup('locales', verbose)));
    if (!results[0]?.ok) {
      const totalMs = Date.now() - totalStart;
      console.log('\n==================== Check Summary ====================');
      console.log(`[FAIL exit=${results[0].code}]`.padEnd(16) + ` ${results[0].name.padEnd(16)} ${formatDuration(results[0].durationMs)}`);
      console.log('-------------------------------------------------------');
      console.log(`Total: 1 | Passed: 0 | Failed: 1 | Warnings: 0 | Duration: ${formatDuration(totalMs)}`);
      process.exit(1);
    }
  }

  if (hasWeb && hasRust) {
    console.log('[check] running web and rust checks in parallel (starting web first)...');
    const [webResults, rustResults] = await Promise.all([
      runGroup('web', false),
      runGroup('rust', false),
    ]);
    results.push(...webResults, ...rustResults);
  } else {
    for (const group of groups) {
      if (group === 'smoke' || group === 'locales') continue;
      results.push(...(await runGroup(group, verbose)));
    }
  }

  if (groups.includes('smoke')) {
    results.push(...(await runGroup('smoke', verbose)));
  }

  const totalMs = Date.now() - totalStart;
  const passed = results.filter((item) => item.ok).length;
  const failed = results.filter((item) => !item.ok);
  const warned = results.filter((item) => item.warnings.length > 0);
  const totalWarnings = warned.reduce((sum, item) => sum + item.warnings.length, 0);

  console.log('\n==================== Check Summary ====================');
  for (const item of results) {
    const status = item.ok
      ? item.warnings.length > 0
        ? `[PASS ${item.warnings.length}w]`
        : '[PASS]'
      : `[FAIL exit=${item.code}]`;
    console.log(`${status.padEnd(16)} ${item.name.padEnd(16)} ${formatDuration(item.durationMs)}`);
  }
  console.log('-------------------------------------------------------');
  console.log(
    `Total: ${results.length} | Passed: ${passed} | Failed: ${failed.length} | Warnings: ${totalWarnings} | Duration: ${formatDuration(totalMs)}`,
  );

  if (warned.length > 0) {
    console.log('\n=================== Warning Summary ===================');
    for (const item of warned) {
      for (const warning of item.warnings) {
        console.log(`- [${item.name}] ${warning}`);
      }
    }
  }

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
