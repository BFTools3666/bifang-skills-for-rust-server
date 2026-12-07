import assert from 'node:assert/strict';
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { initialize, validateOptions } from '../.agents/skills/rust-server-adapter/scripts/workspace.mjs';

const identity = { projectId: 'sqlite_demo', targetPlatforms: ['server'] };
const sqliteEntry = 'server/src/sqlite.rs';
const read = (root, file) => readFileSync(path.join(root, file), 'utf8');

test('Rust Server 创建仅按所选基础设施写入对应依赖与脚手架，不污染未选依赖', t => {
  const parent = mkdtempSync(path.join(tmpdir(), 'rust-server-create-test-'));
  t.after(() => rmSync(parent, { recursive: true, force: true }));
  for (const [directory, options] of [['default', undefined], ['none', { serverDatabase: 'none' }]]) {
    const root = path.join(parent, directory);
    assert.equal(initialize({ root, identity, options }).serverDatabase, 'none');
    assert.equal(existsSync(path.join(root, sqliteEntry)), false);
    assert.equal(existsSync(path.join(root, 'Cargo.lock')), false);
    assert.match(read(root, '.gitignore'), /^\/Cargo\.lock$/mu);
    assert.doesNotMatch(read(root, 'Cargo.toml'), /^(?:sea-orm|rdkafka|rocketmq-|opendal|mongodb|redis)\b/mu);
    assert.doesNotMatch(read(root, 'server/Cargo.toml'), /^sea-orm\b/mu);
    assert.doesNotMatch(read(root, 'server/src/main.rs'), /mod sqlite;|sqlite::connect/u);
    assert.match(read(root, 'server/Cargo.toml'), /^default = \[\]$/mu);
  }

  const root = path.join(parent, 'sqlite');
  const result = initialize({
    root, identity, options: { serverDatabase: 'sqlite' },
    backendClients: [{ id: 'tauri.adapter', targetPlatforms: ['macos'] }, { id: 'nsh.adapter', targetPlatforms: ['web'] }],
  });
  assert.equal(result.serverDatabase, 'sqlite');
  assert.equal(result.packageName, 'sqlite_demo_server');
  assert.equal(existsSync(path.join(root, sqliteEntry)), true);
  assert.equal(existsSync(path.join(root, 'Cargo.lock')), false);
  assert.deepEqual(readdirSync(path.join(root, 'server/src/sqlite')), ['migration.rs']);
  assert.match(read(root, sqliteEntry), /Migrator::up\(&database, None\)/u);
  assert.match(read(root, 'server/src/sqlite/migration.rs'), /Vec::new\(\)/u);
  assert.match(read(root, '.gitignore'), /^\/server\/data\/$/mu);
  assert.match(read(root, '.gitignore'), /^\/Cargo\.lock$/mu);
  assert.match(read(root, 'server/Cargo.toml'), /^sea-orm-migration = .*"sqlx-sqlite"/mu);
  assert.doesNotMatch(read(root, 'Cargo.toml'), /^(?:rdkafka|rocketmq-|opendal|mongodb|redis)\b/mu);
  assert.match(read(root, 'server/src/main.rs'), /router\.layer\(axum::Extension\(sqlite::connect\(\)\.await\?\)\)/u);
  assert.match(read(root, 'server/src/http_baseline.rs'), /http:\/\/localhost:1420/u);
  assert.match(read(root, 'server/src/http_baseline.rs'), /http:\/\/127\.0\.0\.1:8790/u);
  assert.equal(existsSync(path.join(root, 'server/data')), false);
});

test('Rust Server 在创建预览拒绝无效数据库和未知字段', () => {
  for (const serverDatabase of ['oracle', null, false]) {
    assert.throws(() => validateOptions({ identity, options: { serverDatabase } }), /serverDatabase/u);
  }
  assert.throws(() => validateOptions({ identity, options: { driver: 'sqlite' } }), /driver/u);
});

test('Rust Server 独立启用所选协议，且可与 SQLite 一起使用', t => {
  const parent = mkdtempSync(path.join(tmpdir(), 'rust-server-protocols-test-'));
  t.after(() => rmSync(parent, { recursive: true, force: true }));
  for (const protocol of ['graphql', 'websocket', 'sse', 'grpc']) {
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
  for (const serverProtocols of [['quic'], ['sse', 'sse'], 'graphql', null]) {
    assert.throws(() => validateOptions({ identity, options: { serverProtocols } }), /serverProtocols/u);
  }
});


test('Rust Server enables selected infrastructure providers and installs their runtime guide', t => {
  const parent = mkdtempSync(path.join(tmpdir(), 'rust-server-infrastructure-'));
  t.after(() => rmSync(parent, { recursive: true, force: true }));
  const matrix = [
    [{ serverDatabase: 'postgres', serverCache: 'memory', serverMq: 'rabbitmq', serverStorage: 's3', serverLog: 'file' },
      '"postgres", "cache-memory", "mq-rabbitmq", "storage-s3", "log-file"'],
    [{ serverDatabase: 'mysql', serverCache: 'redis', serverMq: 'kafka', serverStorage: 'aliyun', serverLog: 'both' },
      '"mysql", "cache-redis", "mq-kafka", "storage-aliyun", "log-file"'],
    [{ serverDatabase: 'mongo', serverMq: 'nats', serverStorage: 'cos', serverProtocols: ['grpc', 'sse'] },
      '"sse", "grpc", "mongo", "mq-nats", "storage-cos"'],
    [{ serverDatabase: 'sqlite', serverMq: 'rocketmq' }, '"mq-rocketmq"'],
  ];
  for (const [options, features] of matrix) {
    const root = path.join(parent, options.serverDatabase);
    initialize({ root, identity, options });
    assert.ok(read(root, 'server/Cargo.toml').includes('default = [' + features + ']'));
    assert.ok(read(root, 'server/src/http_baseline.rs').includes('const LOG_OUTPUT: &str = "' + (options.serverLog ?? 'console') + '";'));
    assert.match(read(root, 'server/INFRASTRUCTURE.md'), /BIFANG_MQ_ADDRESS/u);
    assert.equal(existsSync(path.join(root, 'server/src/message_queue/rocketmq.rs')), options.serverMq === 'rocketmq');
    assert.equal(existsSync(path.join(root, 'server/src/message_queue/' + options.serverMq + '.rs')), true);
  }
  for (const field of ['serverMq', 'serverCache', 'serverStorage', 'serverLog']) {
    assert.throws(() => validateOptions({ identity, options: { [field]: 'unsupported' } }), new RegExp(field, 'u'));
  }
});
