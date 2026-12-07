import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { buildRoute, collectArtifacts as collectBinary, hostTarget } from './cargo-build.mjs';
import { readBounded, readZip, writeZip } from './archive.mjs';
import { smoke } from './smoke.mjs';

const config = { name: 'server.env.example', mode: 0o644, data: Buffer.from('BIFANG_LISTEN_ADDR=127.0.0.1:8080\n') };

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
  };
}

export function collectArtifacts({ route, stdout, buildOutput }) {
  if (!buildOutput) throw new Error('Rust Server 发布包需要本轮构建输出目录');
  const [executable] = collectBinary({ route, stdout });
  const archive = path.join(buildOutput, route.archive);
  writeZip(archive, [{ name: route.executable, mode: 0o755, data: readBounded(executable) }, config]);
  return [archive];
}

export async function verifyArtifacts({ route, artifacts }) {
  if (artifacts.length !== 1 || path.basename(artifacts[0]) !== route.archive) {
    throw new Error('Rust Server 归档应包含唯一发布 ZIP');
  }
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
      startup: { executable: route.executable, listenEnv: 'BIFANG_LISTEN_ADDR' }, health,
    };
  } finally {
    rmSync(scratch, { recursive: true, force: true, maxRetries: 3 });
  }
}
