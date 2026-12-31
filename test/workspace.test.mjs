import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { initialize, validateOptions } from '../.agents/skills/rust-server-adapter/scripts/workspace.mjs';

const identity = { projectId: 'sqlite_demo', targetPlatforms: ['server'] };
const sqliteEntry = 'server/src/sqlite.rs';
const read = (root, file) => readFileSync(path.join(root, file), 'utf8');
const defaultFeatures = root => JSON.parse(/^default = (\[.*\])$/mu.exec(read(root, 'server/Cargo.toml'))[1]);
const checkFormat = root => execFileSync('cargo', ['fmt', '--all', '--check'], { cwd: root, timeout: 30_000 });

test('Rust Server 创建仅按所选基础设施写入对应依赖与脚手架，不污染未选依赖', t => {
  const parent = mkdtempSync(path.join(tmpdir(), 'rust-server-create-test-'));
  t.after(() => rmSync(parent, { recursive: true, force: true }));
  for (const [directory, database, options] of [
    ['default', 'sqlite', undefined],
    ['none', 'none', { serverDatabase: 'none' }],
  ]) {
    const root = path.join(parent, directory);
    const result = initialize({ root, identity, options });
    checkFormat(root);
    assert.equal(result.serverDatabase, database);
    assert.deepEqual(result.serverProtocols, []);
    assert.equal(result.serverAdvanced, false);
    assert.equal(result.serverGrpc, false);
    assert.equal(result.serverMq, 'none');
    assert.equal(result.serverCache, 'memory');
    assert.equal(result.serverStorage, 'local');
    assert.equal(result.serverLog, 'both');
    assert.equal(existsSync(path.join(root, sqliteEntry)), database === 'sqlite');
    assert.equal(existsSync(path.join(root, 'Cargo.lock')), false);
    assert.match(read(root, '.gitignore'), /^\/Cargo\.lock$/mu);
    assert.doesNotMatch(read(root, 'Cargo.toml'), /^(?:krafka|rdkafka|rocketmq-|mongodb|redis|lapin|async-nats|tonic)\b/mu);
    assert.deepEqual(defaultFeatures(root), ['graphql', 'cache-memory', 'storage-local', 'log-file']);
    assert.match(read(root, 'server/src/http_baseline.rs'), /const LOG_OUTPUT: &str = "both";/u);
    const example = read(root, 'server/server.env.example');
    assert.match(example, /^BIFANG_STORAGE_LOCAL_DIR=data\/storage$/mu);
    assert.match(example, /^BIFANG_LOG_DIR=logs$/mu);
    assert.doesNotMatch(example, /BIFANG_(?:REDIS_|GRPC_|MQ_|STORAGE_ENDPOINT|DATABASE_URL)/u);
  }
  const noDatabase = path.join(parent, 'none');
  assert.doesNotMatch(read(noDatabase, 'Cargo.toml'), /^sea-orm\b/mu);
  assert.doesNotMatch(read(noDatabase, 'server/Cargo.toml'), /^sea-orm\b/mu);
  assert.doesNotMatch(read(noDatabase, 'server/src/main.rs'), /mod sqlite;|sqlite::connect/u);

  const root = path.join(parent, 'sqlite');
  const result = initialize({
    root, identity, options: { serverDatabase: 'sqlite' },
    backendClients: [{ id: 'nsh.adapter', targetPlatforms: ['web'] }],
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
  assert.match(read(root, 'Cargo.toml'), /^opendal\s*=/mu);
  assert.doesNotMatch(read(root, 'Cargo.toml'), /^(?:krafka|rdkafka|rocketmq-|mongodb|redis)\b/mu);
  assert.match(read(root, 'server/src/main.rs'), /router\.layer\(axum::Extension\(sqlite::connect\(\)\.await\?\)\)/u);
  assert.match(read(root, 'server/src/http_baseline.rs'), /http:\/\/localhost:5173/u);
  assert.match(read(root, 'server/src/http_baseline.rs'), /http:\/\/127\.0\.0\.1:8790/u);
  assert.equal(existsSync(path.join(root, 'server/data')), false);
});

test('relational databases use SeaORM drivers and Kafka selects Rustls even with local SQLite', t => {
  const parent = mkdtempSync(path.join(tmpdir(), 'rust-server-database-tls-'));
  t.after(() => rmSync(parent, { recursive: true, force: true }));
  for (const database of ['sqlite', 'postgres', 'mysql']) {
    const root = path.join(parent, database);
    initialize({ root, identity, options: { serverDatabase: database, serverAdvanced: true, serverMq: 'kafka', mqTls: true } });
    const workspace = read(root, 'Cargo.toml');
    const member = read(root, 'server/Cargo.toml');
    assert.match(workspace, /^sea-orm = .*default-features = false.*"macros"/mu);
    assert.doesNotMatch(workspace + member, /^(?:sqlx|sea-query|rdkafka|openssl|native-tls)\s*=|ssl-vendored/mu);
    assert.match(workspace, /^krafka = .*default-features = false.*"aws-lc-rs", "native-tls-roots"/mu);
    assert.match(workspace, /^rustls = /mu);
    assert.match(member, /^mq-kafka = .*"dep:krafka".*"provider-tls"/mu);
    assert.match(member, /^provider-tls = \["dep:rustls"\]/mu);
    assert.match(read(root, 'server/INFRASTRUCTURE.md'), /SeaORM Entity.*SeaQuery.*SQLx/u);
    if (database === 'sqlite') {
      assert.match(member, /^sea-orm = .*"runtime-tokio", "sqlx-sqlite"/mu);
    } else {
      const features = member.split('\n').find(line => line.startsWith(database + ' = '));
      for (const dependency of ['sea-orm', 'sea-orm-migration']) {
        assert.ok(features.includes(dependency + '/sqlx-' + database));
        assert.ok(features.includes(dependency + '/runtime-tokio-rustls'));
      }
    }
  }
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
  const pushSources = { websocket: 'websocket.rs', sse: 'sse.rs', 'graphql-subscription': 'graphql.rs' };
  for (const [protocol, source] of Object.entries(pushSources)) {
    const root = path.join(parent, protocol);
    const options = { serverProtocols: [protocol] };
    assert.deepEqual(initialize({ root, identity, options }).serverProtocols, [protocol]);
    assert.deepEqual(defaultFeatures(root), ['graphql', protocol, 'cache-memory', 'storage-local', 'log-file']);
    assert.equal(existsSync(path.join(root, 'server/src', source)), true);
    assert.equal(existsSync(path.join(root, 'server/src/grpc.rs')), false);
  }
  const root = path.join(parent, 'combined');
  const options = {
    serverDatabase: 'sqlite', serverProtocols: ['sse', 'websocket', 'graphql-subscription'],
    serverAdvanced: true, serverGrpc: true, grpcListenAddr: '127.0.0.1:51051',
  };
  const result = initialize({ root, identity, options });
  checkFormat(root);
  assert.match(read(root, 'server/src/main.rs'), /^mod grpc;$/mu);
  assert.deepEqual(result.serverProtocols, ['websocket', 'sse', 'graphql-subscription']);
  assert.deepEqual(defaultFeatures(root), [
    'graphql', 'websocket', 'sse', 'graphql-subscription', 'grpc', 'cache-memory', 'storage-local', 'log-file',
  ]);
  assert.equal(existsSync(path.join(root, sqliteEntry)), true);
  assert.equal(existsSync(path.join(root, 'server/src/grpc.rs')), true);
  assert.match(read(root, 'server/server.env.example'), /^BIFANG_GRPC_LISTEN_ADDR=127\.0\.0\.1:51051$/mu);

  const minimal = path.join(parent, 'minimal');
  const minimalOptions = {
    serverProtocols: ['sse'], serverAdvanced: true, serverGrpc: true, serverCache: 'none', serverStorage: 'none', serverLog: 'console',
  };
  const minimalResult = initialize({ root: minimal, identity, options: minimalOptions });
  assert.deepEqual(minimalResult.serverProtocols, ['sse']);
  assert.equal(minimalResult.serverGrpc, true);
  assert.deepEqual(defaultFeatures(minimal), ['graphql', 'sse', 'grpc']);
  assert.match(read(minimal, 'server/server.env.example'), /^BIFANG_GRPC_LISTEN_ADDR=127\.0\.0\.1:50051$/mu);
});

test('Rust Server 在创建预览拒绝未知、重复或类型错误的协议', () => {
  for (const serverProtocols of [['quic'], ['grpc'], ['graphql'], ['sse', 'sse'], 'graphql', null]) {
    assert.throws(() => validateOptions({ identity, options: { serverProtocols } }), /serverProtocols/u);
  }
});

test('Rust Server 拒绝未启用能力的专属配置', () => {
  for (const [options, field] of [
    [{ serverAdvanced: false, serverGrpc: true }, 'serverGrpc'],
    [{ serverAdvanced: true, serverGrpc: false, grpcListenAddr: '127.0.0.1:50051' }, 'grpcListenAddr'],
    [{ serverAdvanced: true, serverGrpc: true, grpcListenAddr: '127.0.0.1:0' }, 'grpcListenAddr'],
    [{ serverCache: 'memory', redisUrl: 'redis://127.0.0.1:6379' }, 'redisUrl'],
    [{ serverAdvanced: false, serverMq: 'kafka' }, 'serverMq'],
    [{ serverMq: 'kafka' }, 'serverMq 仅在 serverAdvanced 为 true'],
    [{ serverAdvanced: true, serverMq: 'rabbitmq', mqGroup: 'worker' }, 'mqGroup'],
  ]) {
    assert.throws(() => validateOptions({ identity, options }), new RegExp(field, 'u'));
  }
});

test('Rust Server enables selected infrastructure providers and installs their runtime guide', t => {
  const parent = mkdtempSync(path.join(tmpdir(), 'rust-server-infrastructure-'));
  t.after(() => rmSync(parent, { recursive: true, force: true }));
  const matrix = [
    [{ serverDatabase: 'postgres', serverMq: 'rabbitmq', serverStorage: 's3', serverLog: 'file',
      mqAddress: 'amqps://rabbit.example:5671/ops', mqTopic: 'events' },
      ['graphql', 'postgres', 'cache-memory', 'mq-rabbitmq', 'storage-s3', 'log-file'],
      ['BIFANG_MQ_ADDRESS=amqps://rabbit.example:5671/ops', 'BIFANG_MQ_TOPIC=events']],
    [{ serverDatabase: 'mysql', serverCache: 'redis', serverMq: 'kafka', serverStorage: 'aliyun',
      redisUrl: 'rediss://redis.example:6380/2', redisKeyPrefix: 'web-cache', mqAddress: 'kafka.example:9093',
      mqGroup: 'web-worker', mqTls: true },
      ['graphql', 'mysql', 'cache-redis', 'mq-kafka', 'storage-aliyun', 'log-file'],
      ['BIFANG_REDIS_URL=rediss://redis.example:6380/2', 'BIFANG_REDIS_KEY_PREFIX=web-cache',
        'BIFANG_MQ_ADDRESS=kafka.example:9093', 'BIFANG_MQ_GROUP=web-worker', 'BIFANG_MQ_TLS=true']],
    [{ serverDatabase: 'mongo', serverMq: 'nats', serverStorage: 'cos', serverProtocols: ['sse'],
      mqAddress: 'nats://nats.example:4222', mqGroup: 'event-reader', mqStream: 'EVENTS' },
      ['graphql', 'sse', 'mongo', 'cache-memory', 'mq-nats', 'storage-cos', 'log-file'],
      ['BIFANG_MQ_ADDRESS=nats://nats.example:4222', 'BIFANG_MQ_GROUP=event-reader', 'BIFANG_MQ_STREAM=EVENTS']],
    [{ serverDatabase: 'sqlite', serverMq: 'rocketmq', mqProducerGroup: 'event-writer' },
      ['graphql', 'cache-memory', 'mq-rocketmq', 'storage-local', 'log-file'],
      ['BIFANG_MQ_PRODUCER_GROUP=event-writer']],
  ];
  for (const [options, features, environment] of matrix) {
    const root = path.join(parent, options.serverDatabase);
    const result = initialize({ root, identity, options: { serverAdvanced: true, ...options } });
    checkFormat(root);
    assert.match(read(root, 'server/src/lib.rs'), /^pub mod message_queue;$/mu);
    assert.ok(read(root, 'server/src/message_queue.rs').includes('mod ' + options.serverMq + ';'));
    assert.equal(result.serverMq, options.serverMq);
    assert.deepEqual(defaultFeatures(root), features);
    const manifest = read(root, 'server/Cargo.toml');
    assert.equal(manifest.includes('"test-util"'), features.includes('cache-memory'));
    if (features.includes('cache-memory')) {
      assert.match(manifest, /^cache-memory = .*"tokio\/time"/mu);
      assert.match(manifest, /^\[dev-dependencies\]\ntokio = .*"test-util"/mu);
    }
    assert.ok(read(root, 'server/src/http_baseline.rs').includes('const LOG_OUTPUT: &str = "' + (options.serverLog ?? 'both') + '";'));
    assert.match(read(root, 'server/INFRASTRUCTURE.md'), /BIFANG_MQ_ADDRESS/u);
    assert.deepEqual(readdirSync(path.join(root, 'server/src/message_queue')), [options.serverMq + '.rs']);
    const example = read(root, 'server/server.env.example').split('\n');
    for (const line of environment) assert.ok(example.includes(line), line);
    assert.equal(example.includes('# BIFANG_MQ_PASSWORD='), ['kafka', 'rocketmq'].includes(options.serverMq));
  }
  for (const field of ['serverMq', 'serverCache', 'serverStorage', 'serverLog']) {
    assert.throws(() => validateOptions({ identity, options: { [field]: 'unsupported' } }), new RegExp(field, 'u'));
  }
});
