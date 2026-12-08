import assert from 'node:assert/strict';
import { createHash, generateKeyPairSync } from 'node:crypto';
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { readZip, writeZip } from '../.agents/skills/rust-server-package/scripts/archive.mjs';
import { collectArtifacts, verifyArtifacts } from '../.agents/skills/rust-server-package/scripts/release.mjs';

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

test('Rust Server 发布入口将声明的公开文件和二进制交付为同一 ZIP，拒绝变动的字节', {
  skip: process.platform === 'win32' && 'fixture uses a POSIX executable',
}, async t => {
  const scratch = realpathSync(mkdtempSync(path.join(tmpdir(), 'rust-server-public-test-')));
  t.after(() => rmSync(scratch, { recursive: true, force: true }));
  const content = Buffer.from(generateKeyPairSync('ed25519').publicKey.export({ format: 'pem', type: 'spki' }));
  const manifestPath = path.join(scratch, 'Cargo.toml');
  writeFileSync(manifestPath, '');
  const hash = data => createHash('sha256').update(data).digest('hex');
  const publicFile = { path: 'update-verification/issuer.pem', size: content.length, sha256: hash(content) };
  const buildOutput = path.join(scratch, 'dist');
  const artifactRoot = path.join(scratch, 'fixture-compiler-output');
  const binary = path.join(artifactRoot, 'fixture-platform', 'release', 'server');
  const route = { manifestPath, cwd: scratch, artifactRoot, triple: 'fixture-platform', profile: 'release', binary: 'server', executable: 'server',
    archive: 'server-release.zip', publicVerification: [publicFile], version: '1.2.3' };
  mkdirSync(path.dirname(binary), { recursive: true });
  mkdirSync(path.join(scratch, 'update-verification'));
  mkdirSync(buildOutput);
  writeFileSync(path.join(scratch, publicFile.path), content);
  const script = `#!${process.execPath}
const assert = require('node:assert/strict');
const fs = require('node:fs');
const http = require('node:http');
const { createHash } = require('node:crypto');
assert.equal(createHash('sha256').update(fs.readFileSync('${publicFile.path}')).digest('hex'), '${publicFile.sha256}');
const server = http.createServer((_, response) => {
  response.setHeader('content-type', 'application/json');
  response.end(JSON.stringify({ status: 'ok', version: '${route.version}' }));
});
server.listen(0, '127.0.0.1', () => console.error('listening on 127.0.0.1:' + server.address().port));
`;
  writeFileSync(binary, script, { mode: 0o755 });
  const stdout = JSON.stringify({ reason: 'compiler-artifact', target: { name: 'server', kind: ['bin'] }, manifest_path: manifestPath, executable: binary });
  const artifacts = collectArtifacts({ route, stdout, buildOutput });
  const evidence = await verifyArtifacts({ route, artifacts });
  assert.deepEqual(evidence.entries, ['server', 'server.env.example', publicFile.path]);
  assert.deepEqual(evidence.publicVerification, [publicFile]);
  assert.equal(evidence.health.length, 2);
  const tampered = { ...route, publicVerification: [{ ...publicFile, sha256: 'incorrect' }] };
  assert.throws(() => collectArtifacts({ route: tampered, stdout, buildOutput }), /公开验证材料与构建预览不匹配/u);
  await assert.rejects(verifyArtifacts({ route: tampered, artifacts }), /公开验证材料与构建预览不匹配/u);
});
