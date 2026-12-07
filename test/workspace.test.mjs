import assert from 'node:assert/strict';
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { initialize, validateOptions } from '../.agents/skills/rust-server-adapter/scripts/workspace.mjs';

const identity = { projectId: 'sqlite_demo', targetPlatforms: ['server'] };
const sqliteEntry = 'server/src/sqlite.rs';
const read = (root, file) => readFileSync(path.join(root, file), 'utf8');

test('Rust Server 创建仅在选择 SQLite 时写入 SeaORM 脚手架', t => {
  const parent = mkdtempSync(path.join(tmpdir(), 'rust-server-create-test-'));
  t.after(() => rmSync(parent, { recursive: true, force: true }));
  for (const [directory, options] of [['default', undefined], ['none', { serverDatabase: 'none' }]]) {
    const root = path.join(parent, directory);
    assert.equal(initialize({ root, identity, options }).serverDatabase, 'none');
    assert.equal(existsSync(path.join(root, sqliteEntry)), false);
    assert.doesNotMatch(read(root, 'Cargo.toml'), /sea-orm/u);
    assert.doesNotMatch(read(root, 'server/src/main.rs'), /sqlite/u);
    assert.match(read(root, 'server/Cargo.toml'), /^default = \[\]$/mu);
  }

  const root = path.join(parent, 'sqlite');
  const result = initialize({ root, identity, options: { serverDatabase: 'sqlite' } });
  assert.equal(result.serverDatabase, 'sqlite');
  assert.equal(result.packageName, 'sqlite_demo_server');
  assert.equal(existsSync(path.join(root, sqliteEntry)), true);
  assert.deepEqual(readdirSync(path.join(root, 'server/src/sqlite')), ['migration.rs']);
  assert.match(read(root, sqliteEntry), /Migrator::up\(&database, None\)/u);
  assert.match(read(root, 'server/src/sqlite/migration.rs'), /Vec::new\(\)/u);
  assert.match(read(root, '.gitignore'), /^\/server\/data\/$/mu);
  assert.match(read(root, 'Cargo.toml'), /^sea-orm-migration = .*"sqlx-sqlite"/mu);
  assert.match(read(root, 'Cargo.lock'), /^name = "sqlite_demo_server"$/mu);
  assert.match(read(root, 'server/src/main.rs'), /app\(\)\.layer\(axum::Extension\(sqlite::connect\(\)\.await\?\)\)/u);
  assert.equal(existsSync(path.join(root, 'server/data')), false);
});

test('Rust Server 在创建预览拒绝无效数据库和未知字段', () => {
  for (const serverDatabase of ['mysql', null, false]) {
    assert.throws(() => validateOptions({ identity, options: { serverDatabase } }), /serverDatabase/u);
  }
  assert.throws(() => validateOptions({ identity, options: { driver: 'sqlite' } }), /driver/u);
});

test('Rust Server 独立启用所选协议，且可与 SQLite 一起使用', t => {
  const parent = mkdtempSync(path.join(tmpdir(), 'rust-server-protocols-test-'));
  t.after(() => rmSync(parent, { recursive: true, force: true }));
  for (const protocol of ['graphql', 'websocket', 'sse']) {
    const root = path.join(parent, protocol);
    const options = { serverProtocols: [protocol] };
    assert.deepEqual(initialize({ root, identity, options }).serverProtocols, [protocol]);
    assert.ok(read(root, 'server/Cargo.toml').includes('default = ["' + protocol + '"]'));
    assert.equal(existsSync(path.join(root, 'server/src', protocol + '.rs')), true);
  }
  const root = path.join(parent, 'combined');
  const options = { serverDatabase: 'sqlite', serverProtocols: ['sse', 'websocket', 'graphql'] };
  initialize({ root, identity, options });
  assert.match(read(root, 'server/Cargo.toml'), /^default = \["graphql", "websocket", "sse"\]$/mu);
  assert.equal(existsSync(path.join(root, sqliteEntry)), true);
});

test('Rust Server 在创建预览拒绝未知、重复或类型错误的协议', () => {
  for (const serverProtocols of [['grpc'], ['sse', 'sse'], 'graphql', null]) {
    assert.throws(() => validateOptions({ identity, options: { serverProtocols } }), /serverProtocols/u);
  }
});
