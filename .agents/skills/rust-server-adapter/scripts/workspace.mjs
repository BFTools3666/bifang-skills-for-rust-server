import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { resolveCreationOptions, serverEnvironmentExample } from './creation-options.mjs';

const manifestPaths = ['Cargo.toml', 'server/Cargo.toml'];
const providerFeatures = { serverCache: 'cache-', serverMq: 'mq-', serverStorage: 'storage-' };
const serverSource = new URL('../assets/server/server/src/', import.meta.url);
const serverFiles = ['.gitignore', 'Cargo.toml', 'server/Cargo.toml', 'server/README.md'];
const sqliteFiles = [
  'server/Cargo.toml', 'server/README.md',
  'server/src/sqlite.rs', 'server/src/sqlite/migration.rs',
];
const baseDependencies = new Set([
  'anyhow', 'axum', 'config', 'rust-embed', 'scalar_api_reference', 'serde', 'serde_json',
  'tokio', 'tower', 'tower-http', 'tracing', 'tracing-subscriber',
  'utoipa', 'utoipa-axum', 'uuid',
]);
const featureDependencies = {
  graphql: ['async-graphql', 'async-graphql-axum'],
  'graphql-subscription': ['tokio-stream'],
  websocket: [],
  sse: ['tokio-stream'],
  grpc: ['tonic', 'tonic-health', 'tokio-stream'],
  postgres: ['sea-orm', 'sea-orm-migration', 'rustls'],
  mysql: ['sea-orm', 'sea-orm-migration', 'rustls'],
  mongo: ['mongodb', 'rustls'],
  'cache-memory': ['thiserror'],
  'cache-redis': ['redis', 'thiserror', 'rustls'],
  'mq-rabbitmq': ['lapin', 'futures-util', 'rustls'],
  'mq-kafka': ['krafka', 'rustls'],
  'mq-nats': ['async-nats', 'futures-util', 'rustls'],
  'mq-rocketmq': [
    'rocketmq-client-rust', 'rocketmq-model', 'rocketmq-error', 'rocketmq-protocol',
    'rocketmq-transport', 'rocketmq-runtime', 'rocketmq-observability', 'rustls',
  ],
  'storage-local': ['opendal', 'futures-util'],
  'storage-s3': ['opendal', 'futures-util', 'rustls'],
  'storage-aliyun': ['opendal', 'futures-util', 'rustls'],
  'storage-cos': ['opendal', 'futures-util', 'rustls'],
  'log-file': ['tracing-appender'],
};
const baseSources = [
  'server/src/main.rs', 'server/src/lib.rs', 'server/src/http_baseline.rs', 'server/src/rest.rs',
  'server/src/settings.rs',
  'server/src/locales/zh-CN.json', 'server/src/locales/en-US.json',
];
const featureSources = {
  graphql: ['server/src/graphql.rs'],
  websocket: ['server/src/websocket.rs'],
  sse: ['server/src/sse.rs'],
  grpc: ['server/src/grpc.rs'],
  postgres: ['server/src/sql_database.rs'],
  mysql: ['server/src/sql_database.rs'],
  mongo: ['server/src/mongo_database.rs'],
  'cache-memory': ['server/src/cache.rs'],
  'cache-redis': ['server/src/cache.rs'],
  'mq-rabbitmq': ['server/src/message_queue.rs', 'server/src/message_queue/rabbitmq.rs'],
  'mq-kafka': ['server/src/message_queue.rs', 'server/src/message_queue/kafka.rs'],
  'mq-nats': ['server/src/message_queue.rs', 'server/src/message_queue/nats.rs'],
  'mq-rocketmq': ['server/src/message_queue.rs', 'server/src/message_queue/rocketmq.rs'],
  'storage-local': ['server/src/object_storage.rs'],
  'storage-s3': ['server/src/object_storage.rs'],
  'storage-aliyun': ['server/src/object_storage.rs'],
  'storage-cos': ['server/src/object_storage.rs'],
};

// rustfmt 也会解析未启用的 cfg 模块，声明和源码必须一起裁剪。
function pruneModules(source, file, files) {
  const { dir, name } = path.posix.parse(file);
  const base = name === 'main' || name === 'lib' ? dir : dir + '/' + name;
  return source.replace(/^#\[cfg\([^\]]*\)\]\r?\n(?:pub )?mod (\w+);\r?\n/gmu,
    (declaration, child) => files.has(base + '/' + child + '.rs') ? declaration : '');
}

function developmentCorsOrigins(backendClients = []) {
  const origins = ['http://localhost:5173', 'http://127.0.0.1:5173'];
  for (const client of backendClients) {
    if (client?.id === 'nsh.adapter' && Array.isArray(client.targetPlatforms) && client.targetPlatforms.includes('web')) {
      origins.push('http://127.0.0.1:8790', 'http://localhost:8790');
    }
  }
  return [...new Set(origins)].join(',');
}

function pruneWorkspaceCargo(source, activeDeps) {
  let inDeps = false;
  return source.split('\n').filter(line => {
    const trimmed = line.trim();
    if (/^\[.+\]$/u.test(trimmed)) {
      inDeps = trimmed === '[workspace.dependencies]';
      return true;
    }
    if (!inDeps || !trimmed || trimmed.startsWith('#')) return true;
    const match = /^([A-Za-z0-9_-]+)[ \t]*=/u.exec(trimmed);
    return !match || activeDeps.has(match[1]);
  }).join('\n');
}

function pruneServerCargo(source, enabledSet, activeDeps) {
  let section = '';
  const hasTls = activeDeps.has('rustls');
  return source.split('\n').map(line => {
    const trimmed = line.trim();
    if (/^\[.+\]$/u.test(trimmed)) {
      section = trimmed;
      return line;
    }
    if (section === '[features]') {
      const match = /^([A-Za-z0-9_-]+)[ \t]*=/u.exec(trimmed);
      if (!match || match[1] === 'default') return line;
      if (match[1] === 'provider-tls') return hasTls ? line : 'provider-tls = []';
      return enabledSet.has(match[1]) ? line : match[1] + ' = []';
    }
    if (section === '[dependencies]') {
      const match = /^([A-Za-z0-9_-]+)(?:\.workspace)?[ \t]*=/u.exec(trimmed);
      if (match && !activeDeps.has(match[1])) return null;
    }
    if (section === '[dev-dependencies]' && trimmed.startsWith('tokio =') && !enabledSet.has('cache-memory')) return null;
    return line;
  }).filter(line => line !== null).join('\n');
}
const markerTable = /^[ \t]*\[package\.metadata\.bifang-harness\][ \t]*(?:#[^\r\n]*)?\r?\n([\s\S]*?)(?=^[ \t]*\[|$(?![\s\S]))/mu;
const marker = /^[ \t]*adapter[ \t]*=[ \t]*(["'])rust-server\1[ \t]*(?:#[^\r\n]*)?\r?$/mu;
const hasMarker = source => typeof source === 'string' && marker.test(markerTable.exec(source)?.[1] ?? '');

function ordinaryFile(root, file) {
  const relative = path.relative(root, file);
  if (!relative || path.isAbsolute(relative) || relative === '..' || relative.startsWith('..' + path.sep)) return false;
  const entry = fs.lstatSync(file, { throwIfNoEntry: false });
  return entry?.isFile() && path.relative(file, fs.realpathSync(file)) === '';
}

function registeredWorkspace(workspaceRoot, root) {
  if (workspaceRoot !== path.dirname(root)) return false;
  const inventory = path.join(workspaceRoot, 'workspace.json');
  if (!ordinaryFile(workspaceRoot, inventory)) return false;
  const manifest = JSON.parse(fs.readFileSync(inventory, 'utf8'));
  return manifest?.schemaVersion === 1 && manifest.repository === 'monorepo' && Array.isArray(manifest.projects)
    && manifest.projects.some(project => project?.directory === path.basename(root));
}

export function validateOptions({ identity, options = {} }) {
  const { projectId, targetPlatforms } = identity;
  if (!/^[a-z][a-z0-9]*(?:_[a-z0-9]+)*$/u.test(projectId ?? '') || projectId.length > 48) {
    throw new Error('Rust Server 需要有效的项目 ID');
  }
  if (!Array.isArray(targetPlatforms) || targetPlatforms.length !== 1 || targetPlatforms[0] !== 'server') {
    throw new Error('Rust Server 的目标平台应为 server');
  }
  return resolveCreationOptions(options);
}

export function initialize({ root, identity, options, backendClients = [] }) {
  const selected = validateOptions({ identity, options });
  const { serverDatabase, serverProtocols, serverGrpc, serverLog } = selected;
  const packageName = identity.projectId + '_server';
  const enabled = ['graphql', ...serverProtocols];
  if (serverGrpc) enabled.push('grpc');
  if (serverDatabase !== 'none' && serverDatabase !== 'sqlite') enabled.push(serverDatabase);
  for (const [key, prefix] of Object.entries(providerFeatures)) {
    if (selected[key] !== 'none') enabled.push(prefix + selected[key]);
  }
  if (serverLog !== 'console') enabled.push('log-file');

  const enabledSet = new Set(enabled);
  const activeDeps = new Set(baseDependencies);
  if (serverDatabase === 'sqlite') {
    activeDeps.add('sea-orm');
    activeDeps.add('sea-orm-migration');
  }
  for (const feature of enabled) {
    for (const dep of featureDependencies[feature] ?? []) activeDeps.add(dep);
  }
  const files = new Map(serverFiles.map(file => [file, 'server']));
  for (const file of baseSources) files.set(file, 'server');
  for (const feature of enabled) {
    for (const file of featureSources[feature] ?? []) files.set(file, 'server');
  }
  if (serverDatabase === 'sqlite') {
    for (const file of sqliteFiles) files.set(file, 'server-sqlite');
  }
  const devCors = developmentCorsOrigins(backendClients);
  for (const [file, template] of files) {
    let source = fs.readFileSync(new URL('../assets/' + template + '/' + file, import.meta.url), 'utf8');
    if (file === 'Cargo.toml') {
      source = pruneWorkspaceCargo(source, activeDeps);
    }
    if (file === 'server/Cargo.toml') {
      if (enabled.length) {
        const defaults = /^default = \[\]$/mu;
        if (!defaults.test(source)) throw new Error('Rust Server 模板缺少默认 feature 配置');
        source = source.replace(defaults, 'default = [' + enabled.map(feature => JSON.stringify(feature)).join(', ') + ']');
      }
      source = pruneServerCargo(source, enabledSet, activeDeps);
    }
    if (file === 'server/src/http_baseline.rs') {
      const logOutput = 'const LOG_OUTPUT: &str = "console";';
      if (!source.includes(logOutput)) throw new Error('Rust Server 模板缺少日志输出配置');
      source = source.replace(logOutput, 'const LOG_OUTPUT: &str = ' + JSON.stringify(serverLog) + ';');
      const corsDefault = 'const DEFAULT_DEV_CORS_ORIGINS: &str = "";';
      if (!source.includes(corsDefault)) throw new Error('Rust Server 模板缺少开发态 CORS 配置');
      source = source.replace(corsDefault, 'const DEFAULT_DEV_CORS_ORIGINS: &str = ' + JSON.stringify(devCors) + ';');
    }
    if (serverDatabase === 'sqlite' && file === 'server/src/main.rs') {
      const startup = 'async fn configure_infrastructure(router: Router, settings: &Settings) -> anyhow::Result<Router> {';
      if (!source.includes(startup)) throw new Error('Rust Server 模板缺少数据库启动入口');
      const modules = 'mod http_baseline;';
      if (!source.includes(modules)) throw new Error('Rust Server 模板缺少模块入口');
      source = source.replace(modules, modules + '\nmod sqlite;').replace(startup, startup +
        '\n    let router = router.layer(axum::Extension(sqlite::connect().await?));');
    }
    if (file.endsWith('.rs')) source = pruneModules(source, file, files);
    const destination = path.join(root, file);
    fs.mkdirSync(path.dirname(destination), { recursive: true });
    fs.writeFileSync(destination, source.replaceAll('bifang_example_server', packageName), { flag: 'wx' });
  }
  const formatted = spawnSync('rustfmt', ['--edition', '2024', 'server/src/lib.rs', 'server/src/main.rs'], {
    cwd: root, encoding: 'utf8', timeout: 30_000,
  });
  if (formatted.status !== 0) throw new Error('Rust Server 模板格式化失败：' + (formatted.error?.message ?? formatted.stderr));
  fs.copyFileSync(
    new URL('../references/infrastructure.md', import.meta.url),
    path.join(root, 'server/INFRASTRUCTURE.md'),
    fs.constants.COPYFILE_EXCL,
  );
  fs.writeFileSync(path.join(root, 'server/server.env.example'), serverEnvironmentExample(selected), { flag: 'wx' });
  return { member: '.', packageName, ...selected };
}

export function detect({ directory, technologies, files }) {
  if (!technologies.has('Rust') || !['.', 'server'].includes(directory)) return null;
  const relative = name => path.posix.join(directory, name);
  if (!hasMarker(files.readText(relative('Cargo.toml'))) || !files.mark(relative('src/main.rs'))) return null;
  return { selection: ['rust-server.adapter'], targets: ['server'] };
}

export function locateServer(root) {
  root = fs.realpathSync(root);
  const matches = manifestPaths.map(relative => path.join(root, relative))
    .filter(file => ordinaryFile(root, file) && hasMarker(fs.readFileSync(file, 'utf8')));
  if (matches.length !== 1) throw new Error('项目需要一个显式声明 rust-server 适配器的 Cargo 成员');
  const [manifestPath] = matches;
  const result = spawnSync('cargo', ['metadata', '--offline', '--no-deps', '--format-version', '1',
    '--manifest-path', manifestPath], {
    cwd: root,
    env: { ...process.env, RUSTUP_AUTO_INSTALL: '0' },
    encoding: 'utf8',
    timeout: 30_000,
    maxBuffer: 16 * 1024 * 1024,
  });
  if (result.error || result.status !== 0) {
    throw new Error('无法读取 Rust Server Cargo 元数据：' + (result.error?.message ?? result.stderr.trim()));
  }
  const data = JSON.parse(result.stdout);
  const workspaceRoot = fs.realpathSync(data.workspace_root);
  if (workspaceRoot !== root && !registeredWorkspace(workspaceRoot, root)) {
    throw new Error('Rust Server 的 Cargo 工作区应为项目根或已登记的 Monorepo 根');
  }
  const member = data.packages.find(pkg => path.relative(pkg.manifest_path, manifestPath) === ''
    && data.workspace_members.includes(pkg.id) && pkg.metadata?.['bifang-harness']?.adapter === 'rust-server');
  const binaries = member?.targets.filter(target => target.kind.includes('bin')) ?? [];
  const [binary] = binaries;
  const dependencies = new Set(member?.dependencies.filter(dependency => dependency.kind === null).map(dependency => dependency.name));
  if (binaries.length !== 1 || binary['required-features']?.length || !ordinaryFile(root, binary.src_path)
    || !dependencies.has('axum') || !dependencies.has('tokio')) {
    throw new Error('Rust Server 成员应声明 Axum、Tokio 及一个可直接构建的项目内二进制');
  }
  return {
    cwd: path.dirname(manifestPath),
    manifestPath,
    workspaceRoot,
    targetDirectory: data.target_directory,
    packageName: member.name,
    binary: binary.name,
    version: member.version,
  };
}

export function check({ root }) {
  const { cwd, binary, packageName } = locateServer(root);
  const member = path.relative(fs.realpathSync(root), cwd).split(path.sep).join('/') || '.';
  return {
    status: 'structure-verified',
    member,
    host: 'rust',
    binary,
    platforms: ['server'],
    workspace: { technologies: ['Rust', 'Axum'], development: [
      { id: 'server', cwd: member, command: 'cargo', args: ['run', '--package', packageName, '--bin', binary] },
    ] },
    unit: { cwd: member, command: 'cargo', args: ['test', '--package', packageName], reporter: 'cargo' },
  };
}

export function version({ root }) {
  return locateServer(root).version;
}

const packageTable = /^[ \t]*\[package\][ \t]*(?:#[^\r\n]*)?\r?\n[\s\S]*?(?=^[ \t]*\[|$(?![\s\S]))/mu;
const versionField = /^([ \t]*version[ \t]*=[ \t]*)(["'])([^"'\r\n]+)\2(?=[ \t]*(?:#[^\r\n]*)?\r?$)/mu;

function replaceVersion(source, previous, next) {
  if (versionField.exec(source)?.[3] !== previous) {
    throw new Error('Rust Server 版本源缺少预期的显式版本 ' + previous);
  }
  return source.replace(versionField, (_, prefix, quote) => prefix + quote + next + quote);
}

function updateLock(source, name, previous, next) {
  let found = false;
  const updated = source.split(/(?=^\[\[package\]\])/mu).map(block => {
    if (/^name = "([^"]+)"\r?$/mu.exec(block)?.[1] === name && !/^source = /mu.test(block)) {
      if (found) throw new Error('Cargo.lock 有重复的 Rust Server 本地包：' + name);
      found = true;
      block = replaceVersion(block, previous, next);
    }
    return block.replace(/^([ \t]+)"([^"\s]+) ([^"\s]+)"(,?[ \t]*\r?)$/gmu,
      (line, prefix, dependency, version, suffix) => dependency === name && version === previous
        ? prefix + '"' + name + ' ' + next + '"' + suffix : line);
  }).join('');
  if (!found) throw new Error('Cargo.lock 缺少 Rust Server 本地包：' + name);
  return updated;
}

export function renderVersion({ root, currentVersion, expectedVersion, editText, editWorkspaceCargoLock }) {
  root = fs.realpathSync(root);
  const { manifestPath, workspaceRoot, packageName } = locateServer(root);
  editText(path.relative(root, manifestPath), source => {
    const table = packageTable.exec(source)?.[0];
    if (!table) throw new Error('Rust Server 需要显式的 package.version');
    return source.replace(packageTable, () => replaceVersion(table, currentVersion, expectedVersion));
  });
  const editLock = source => updateLock(source, packageName, currentVersion, expectedVersion);
  if (workspaceRoot === root) {
    if (fs.lstatSync(path.join(root, 'Cargo.lock'), { throwIfNoEntry: false })) editText('Cargo.lock', editLock);
    return;
  }
  const tracked = spawnSync('git', ['ls-files', '--', 'Cargo.lock'], { cwd: workspaceRoot, encoding: 'utf8', timeout: 10_000 });
  if (tracked.error || tracked.status !== 0) {
    throw new Error('无法核对 Workspace Cargo.lock：' + (tracked.error?.message ?? tracked.stderr.trim()));
  }
  if (tracked.stdout.trim()) editWorkspaceCargoLock(editLock);
}
