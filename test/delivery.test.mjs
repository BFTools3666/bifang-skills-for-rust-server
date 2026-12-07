import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { readZip, writeZip } from '../.agents/skills/rust-server-package/scripts/archive.mjs';

test('发布归档保留两项内容与模式，损坏的 ZIP 目录会阻断验收', t => {
  const directory = mkdtempSync(path.join(tmpdir(), 'rust-server-archive-test-'));
  t.after(() => rmSync(directory, { recursive: true, force: true }));
  const archive = path.join(directory, 'server.zip');
  const files = [
    { name: 'server', mode: 0o755, data: Buffer.from([0, 1, 2, 3]) },
    { name: 'server.env.example', mode: 0o644, data: Buffer.from('BIFANG_LISTEN_ADDR=127.0.0.1:8080\n') },
  ];
  writeZip(archive, files);
  assert.deepEqual(readZip(archive, files), files.map(({ data }) => data));
  assert.throws(() => readZip(archive, [{ ...files[0], mode: 0o644 }, files[1]]), /目录/u);
  const original = readFileSync(archive);
  original[original.length - 2] ^= 1;
  writeFileSync(archive, original);
  assert.throws(() => readZip(archive, files), /目录/u);
});
