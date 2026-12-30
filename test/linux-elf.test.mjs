import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { copyFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { readZip, writeZip } from '../.agents/skills/rust-server-package/scripts/archive.mjs';

// 此夹具要求移除调试段与普通符号表，保留动态链接符号。
function checkSections(output) {
  assert.match(output, /\s\.dynsym\s/u);
  assert.doesNotMatch(output, /\s\.(?:symtab|z?debug_\w+)\s/u);
}

test('ELF 验收区分动态符号、普通符号和调试信息', () => {
  const dynamic = ' [ 6] .dynsym DYNSYM';
  checkSections(dynamic);
  assert.throws(() => checkSections(' [ 6] .dynstr STRTAB'), assert.AssertionError);
  for (const extra of ['.debug_info', '.zdebug_line', '.symtab']) {
    assert.throws(() => checkSections(dynamic + '\n [31] ' + extra + ' PROGBITS'), assert.AssertionError);
  }
});

test('Linux 只对副本去符号，复核原件并检查和运行 ZIP 内的 ELF', {
  skip: process.platform !== 'linux' && '需要 Linux 本机动态链接环境',
}, t => {
  for (const tool of ['cc', 'strip', 'readelf']) {
    if (spawnSync(tool, ['--version']).error?.code === 'ENOENT') return t.skip('缺少 ' + tool);
  }
  const dir = mkdtempSync(path.join(tmpdir(), 'elf-archive-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const run = (cmd, args, input) => execFileSync(cmd, args, {
    cwd: dir, env: { ...process.env, LC_ALL: 'C' }, timeout: 15000, encoding: 'utf8', input,
  });
  const inspect = file => run('readelf', ['-W', '-h', '-l', '-d', '-V', '-S', file]);
  const original = path.join(dir, 'original');
  const copy = path.join(dir, 'copy');
  const zip = path.join(dir, 'package.zip');
  const final = path.join(dir, 'probe');
  const originalHash = () => createHash('sha256').update(readFileSync(original)).digest('hex');
  run('cc', ['-g', '-x', 'c', '-', '-o', original], '#include <stdio.h>\nint main(void) { puts("ok"); }\n');
  const before = inspect(original);
  const sha = originalHash();
  assert.match(before, /\s\.debug_info\s/u);
  assert.throws(() => checkSections(before), assert.AssertionError);
  copyFileSync(original, copy);
  run('strip', ['--strip-unneeded', copy]);
  const entry = { name: 'probe', mode: 0o755, data: readFileSync(copy) };
  writeZip(zip, [entry]);
  const [unpacked] = readZip(zip, [entry]);
  writeFileSync(final, unpacked, { mode: entry.mode, flag: 'wx' });
  assert.equal(originalHash(), sha);
  const after = inspect(final);
  checkSections(after);
  for (const pattern of [/Machine:\s*[^\n]+/gu, /Requesting program interpreter:[^\]]+/gu,
    /\(NEEDED\)[^\n]+/gu, /Name: [^\s]+/gu]) {
    const expected = before.match(pattern);
    if (!pattern.source.startsWith('Name:')) assert.ok(expected, pattern.source);
    assert.deepEqual(after.match(pattern), expected);
  }
  assert.equal(run(final, []), 'ok\n');
});
