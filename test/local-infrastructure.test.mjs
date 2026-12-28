import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';

function fixture(t, service, project) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'local-' + service + '-'));
  t.after(() => {
    if (project) {
      const yaml = path.join(dir, project, 'compose.yaml');
      if (fs.existsSync(yaml)) {
        execFileSync('docker', ['compose', '-p', project, '-f', yaml, 'down', '--volumes', '--rmi', 'local'], { stdio: 'pipe' });
      }
    }
    fs.rmSync(dir, { recursive: true, force: true });
  });
  const skill = service === 'redis' ? 'rust-server-cache' : 'rust-server-object-storage';
  const script = 'setup-local-' + service + '.mjs';
  fs.copyFileSync(path.resolve(import.meta.dirname, '../.agents/skills', skill, 'scripts', script), path.join(dir, script));
  return { dir, script };
}

for (const service of ['redis', 'oss']) {
  test(service + ' validates inputs, refuses remote Docker and preserves existing files', t => {
    const { dir, script } = fixture(t, service);
    const reject = (args, message, host = 'tcp://example.invalid:2375') => {
      const result = spawnSync(process.execPath, [script, ...args], {
        cwd: dir, encoding: 'utf8', env: { ...process.env, DOCKER_CONTEXT: '', DOCKER_HOST: host },
      });
      assert.equal(result.status, 1);
      assert.match(result.stderr, message);
    };
    reject(['../unsafe', '18000'], /项目名|桶名/u);
    reject(['test', '65536'], /端口/u);
    if (service === 'redis') reject(['test', '16379', '64'], /库号/u);
    reject(['test', '18000'], /本机 Docker/u);
    for (const action of ['up', 'down', 'check']) reject(['test', action], /本机 Docker/u);
    assert.deepEqual(fs.readdirSync(dir), [script]);
    const existing = path.join(dir, 'local-' + service + '-test');
    fs.mkdirSync(existing);
    fs.writeFileSync(path.join(existing, 'compose.yaml'), 'untouched');
    reject(['test', '18000'], /已存在/u, 'unix:///unused');
    assert.equal(fs.readFileSync(path.join(existing, 'compose.yaml'), 'utf8'), 'untouched');
  });

  test(service + ' standalone local Docker lifecycle', { skip: process.env.BIFANG_TEST_LOCAL_DOCKER !== '1' }, async t => {
    const name = 'dev-' + randomUUID();
    const project = 'local-' + service + '-' + name;
    const { dir, script } = fixture(t, service, project);
    const options = { cwd: dir, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] };
    const run = (...args) => execFileSync(process.execPath, [script, name, ...args], options).trim();
    const listener = net.createServer();
    await new Promise((resolve, reject) => listener.once('error', reject).listen(0, '127.0.0.1', resolve));
    const port = String(listener.address().port);
    await new Promise(resolve => listener.close(resolve));
    run(port, ...(service === 'redis' ? ['54'] : []));
    assert.throws(() => run(port), /已存在/u);
    assert.match(run('check'), /检查通过/u);
    if (service === 'redis') {
      assert.equal(run('cli', 'SET', 'test:retain', 'ok', 'EX', '300'), 'OK');
      run('run', process.execPath, '-e', `
        const env = process.env;
        const url = new URL(env.BIFANG_REDIS_URL);
        if (url.protocol !== 'rediss:' || url.hostname !== '127.0.0.1' || url.port !== '${port}' ||
            url.pathname !== '/54' || !url.password || !require('fs').existsSync(env.BIFANG_REDIS_CA_FILE)) process.exit(1);
      `);
    } else {
      run('run', process.execPath, '-e', `
        const env = process.env;
        if (env.BIFANG_STORAGE_ENDPOINT !== 'https://oss.localhost:${port}' || env.BIFANG_STORAGE_BUCKET !== '${name}' ||
            env.BIFANG_STORAGE_SECURITY_TOKEN || !require('fs').existsSync(env.BIFANG_STORAGE_CA_FILE)) process.exit(1);
      `);
    }
    run('down');
    assert.match(run('up'), /检查通过/u);
    if (service === 'redis') assert.equal(run('cli', 'GET', 'test:retain'), 'ok');
  });
}
