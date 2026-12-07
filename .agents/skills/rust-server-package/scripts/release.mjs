import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { buildRoute, collectArtifacts as collectBinary, hostTarget } from './cargo-build.mjs';
import { readBounded, readZip, writeZip } from './archive.mjs';
import { smoke } from './smoke.mjs';

function envExampleFor(manifestPath) {
  const lines = ['BIFANG_LISTEN_ADDR=127.0.0.1:8080'];
  const text = readFileSync(manifestPath, 'utf8');
  const match = /^default[ \t]*=[ \t]*\[([^\]]*)\]/mu.exec(text);
  const enabled = new Set(match ? [...match[1].matchAll(/"([^"]+)"/gu)].map(([, name]) => name) : []);
  if (['postgres', 'mysql', 'mongo'].some(feature => enabled.has(feature))) lines.push('BIFANG_DATABASE_URL=');
  if (enabled.has('mongo')) lines.push('BIFANG_MONGODB_DATABASE=');
  if (enabled.has('cache-redis')) lines.push('BIFANG_REDIS_URL=', '# BIFANG_REDIS_KEY_PREFIX=');
  const group = ['mq-kafka', 'mq-nats', 'mq-rocketmq'].some(feature => enabled.has(feature));
  if (group || enabled.has('mq-rabbitmq')) lines.push('BIFANG_MQ_ADDRESS=', 'BIFANG_MQ_TOPIC=');
  if (group) lines.push('BIFANG_MQ_GROUP=');
  if (enabled.has('mq-nats')) lines.push('BIFANG_MQ_STREAM=');
  if (enabled.has('mq-rocketmq')) lines.push('BIFANG_MQ_PRODUCER_GROUP=');
  if (enabled.has('mq-kafka') || enabled.has('mq-rocketmq')) {
    lines.push('# BIFANG_MQ_TLS=true', '# BIFANG_MQ_USERNAME=', '# BIFANG_MQ_PASSWORD=');
  }
  if (enabled.has('storage-local')) lines.push('BIFANG_STORAGE_LOCAL_DIR=data/storage');
  if (enabled.has('storage-s3') || enabled.has('storage-aliyun') || enabled.has('storage-cos')) {
    lines.push(
      'BIFANG_STORAGE_ENDPOINT=', 'BIFANG_STORAGE_BUCKET=',
      'BIFANG_STORAGE_ACCESS_KEY_ID=', 'BIFANG_STORAGE_ACCESS_KEY_SECRET=',
      '# BIFANG_STORAGE_SECURITY_TOKEN=',
    );
    if (enabled.has('storage-s3')) lines.push('BIFANG_STORAGE_REGION=us-east-1');
  }
  if (enabled.has('grpc')) lines.push('BIFANG_GRPC_LISTEN_ADDR=127.0.0.1:50051');
  if (enabled.has('log-file')) lines.push('BIFANG_LOG_DIR=logs');
  return lines.join('\n') + '\n';
}

function configEntry(route) {
  const body = typeof route?.envExample === 'string' ? route.envExample : 'BIFANG_LISTEN_ADDR=127.0.0.1:8080\n';
  return { name: 'server.env.example', mode: 0o644, data: Buffer.from(body) };
}

export function packageTargets() {
  return hostTarget ? [hostTarget] : [];
}

export async function ship(context) {
  const { target, stage, version } = context;
  if (!hostTarget || target !== hostTarget) throw new Error('Rust Server 发布包需要当前原生宿主目标：' + target);
  if (!['test', 'beta', 'release'].includes(stage)) throw new Error('Rust Server 发布包需要 test、beta 或 release 阶段');
  const route = await buildRoute(context, 'release');
  if (version?.replace(/^v/u, '') !== route.version) throw new Error('Rust Server 的 Cargo 版本与所选源码版本不一致');
  if (!/^[a-zA-Z0-9_-]+(?:\.exe)?$/u.test(route.executable)) throw new Error('Rust Server 二进制文件名不受支持');
  return {
    ...route,
    archive: route.binary + '-' + stage + '-' + target.replace('/', '-') + '.zip',
    buildOutputEnv: 'BIFANG_BUILD_OUTPUT',
    envExample: envExampleFor(route.manifestPath),
  };
}

export function collectArtifacts({ route, stdout, buildOutput }) {
  if (!buildOutput) throw new Error('Rust Server 发布包需要本轮构建输出目录');
  const [executable] = collectBinary({ route, stdout });
  const archive = path.join(buildOutput, route.archive);
  writeZip(archive, [{ name: route.executable, mode: 0o755, data: readBounded(executable) }, configEntry(route)]);
  return [archive];
}

export async function verifyArtifacts({ route, artifacts }) {
  if (artifacts.length !== 1 || path.basename(artifacts[0]) !== route.archive) {
    throw new Error('Rust Server 归档应包含唯一发布 ZIP');
  }
  const config = configEntry(route);
  const expected = [{ name: route.executable, mode: 0o755 }, config];
  const [executable, example] = readZip(artifacts[0], expected);
  if (!example.equals(config.data)) throw new Error('Rust Server 归档启动配置示例不匹配');
  const scratch = mkdtempSync(path.join(tmpdir(), 'bifang-rust-server-smoke-'));
  try {
    const file = path.join(scratch, route.executable);
    writeFileSync(file, executable, { flag: 'wx', mode: 0o700 });
    const health = await smoke(file, { cwd: scratch, version: route.version });
    return {
      triple: route.triple, version: route.version, entries: expected.map(entry => entry.name),
      startup: { executable: route.executable, listenEnv: 'BIFANG_LISTEN_ADDR', scope: 'loopback-health' }, health,
    };
  } finally {
    rmSync(scratch, { recursive: true, force: true, maxRetries: 3 });
  }
}
