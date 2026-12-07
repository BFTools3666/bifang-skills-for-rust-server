import { execFileSync } from 'node:child_process';
import { lstatSync, realpathSync } from 'node:fs';
import path from 'node:path';
import { locateServer } from '../../rust-server-adapter/scripts/workspace.mjs';

const hostPlatform = { darwin: 'macos', linux: 'linux', win32: 'windows' }[process.platform];
const rustArchitecture = { arm64: 'aarch64', x64: 'x86_64' }[process.arch];
export const hostTarget = hostPlatform && rustArchitecture ? hostPlatform + '/' + process.arch : null;

export async function buildRoute({ root, skillResource }, profile) {
  if (!hostTarget) throw new Error('没有当前 Rust Server 宿主的构建入口');
  const server = locateServer(root);
  const { cwd, manifestPath, workspaceRoot, packageName, binary, version } = server;
  const rustc = execFileSync('rustc', ['-vV'], { cwd, encoding: 'utf8', timeout: 30_000, windowsHide: true });
  const triple = /^host: ([a-z0-9_-]+)\r?$/mu.exec(rustc)?.[1];
  const system = process.platform === 'win32' ? 'windows' : process.platform;
  if (!triple?.startsWith(rustArchitecture + '-') || !triple.split('-').includes(system)) {
    throw new Error('Rust Server 构建需要与宿主系统和架构一致的 Rust 工具链');
  }
  const { readDependencyLockPolicy } = await import(skillResource('rust.dependency-review',
    'scripts/project_lock_policy.mjs').href);
  const policy = readDependencyLockPolicy(workspaceRoot);
  const standaloneLock = !path.relative(realpathSync(root), workspaceRoot) &&
    lstatSync(path.join(workspaceRoot, 'Cargo.lock'), { throwIfNoEntry: false })?.isFile();
  const args = ['build', '--manifest-path', manifestPath, '-p', packageName, '--bin', binary,
    '--target', triple, '--message-format=json-render-diagnostics'];
  if (profile === 'release') args.push('--release');
  if (policy === 'tracked' || standaloneLock) args.push('--locked');

  const { resolveCargoDeviceTarget } = await import(skillResource('rust.core', 'scripts/cargo_device_config.mjs').href);
  const artifactRoot = resolveCargoDeviceTarget({ projectRoot: workspaceRoot, manifestPath, buildDirectory: cwd, args });
  const projectPath = file => path.relative(root, file).split(path.sep).join('/');
  return {
    cwd, command: 'cargo', args, target: hostTarget, artifactRoot, triple, profile, manifestPath, binary, version,
    executable: binary + (process.platform === 'win32' ? '.exe' : ''),
    cargo: { manifestPath: projectPath(manifestPath), buildDirectory: projectPath(cwd) || '.' },
  };
}

export function collectArtifacts({ route, stdout }) {
  const messages = stdout.split(/\r?\n/u).filter(line => line.startsWith('{')).map(line => JSON.parse(line));
  const manifest = realpathSync(route.manifestPath);
  const reported = messages.findLast(message => message.reason === 'compiler-artifact' &&
    message.target?.name === route.binary && message.target.kind.includes('bin') && message.executable &&
    typeof message.manifest_path === 'string' && !path.relative(manifest, message.manifest_path));
  const expected = path.join(realpathSync(route.artifactRoot), route.triple, route.profile, route.executable);
  const stat = lstatSync(expected, { throwIfNoEntry: false });
  if (!reported || !stat?.isFile() || !stat.size || path.relative(expected, realpathSync(reported.executable))) {
    throw new Error('Cargo 未报告本次 Rust Server 原生构建的可执行文件');
  }
  return [expected];
}
