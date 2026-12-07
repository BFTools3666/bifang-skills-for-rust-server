import { lstatSync, realpathSync } from 'node:fs';
import path from 'node:path';
import { locateServer } from '../../rust-server-adapter/scripts/workspace.mjs';

const hostPlatform = { darwin: 'macos', linux: 'linux', win32: 'windows' }[process.platform];
export const hostTarget = hostPlatform && ['arm64', 'x64'].includes(process.arch) ? hostPlatform + '/' + process.arch : null;

export async function buildRoute({ root, skillResource }, profile) {
  if (!hostTarget) throw new Error('没有当前 Rust Server 宿主的构建入口');
  const server = locateServer(root);
  const { cwd, manifestPath, workspaceRoot, packageName, binary, version } = server;
  const { resolveCargoDeviceTarget, rustHostTriple } = await import(skillResource('rust.core', 'scripts/cargo_device_config.mjs').href);
  const triple = rustHostTriple(cwd);
  const { readDependencyLockPolicy } = await import(skillResource('rust.dependency-review',
    'scripts/project_lock_policy.mjs').href);
  const policy = readDependencyLockPolicy(workspaceRoot);
  const args = ['build', '--manifest-path', manifestPath, '-p', packageName, '--bin', binary,
    '--target', triple, '--message-format=json-render-diagnostics'];
  if (profile === 'release') args.push('--release');
  if (policy === 'tracked') args.push('--locked');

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
