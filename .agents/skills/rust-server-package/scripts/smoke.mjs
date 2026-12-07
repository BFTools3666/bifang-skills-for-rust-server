import { spawn } from 'node:child_process';

const healthPaths = ['/healthz', '/api/v1/system/health-check'];

async function healthy(base, endpoint, version, signal) {
  const response = await fetch(base + endpoint, { redirect: 'error', signal });
  if (response.status !== 200 || !/^application\/json(?:\s*;|$)/iu.test(response.headers.get('content-type') ?? '')) {
    await response.body?.cancel();
    throw new Error('Rust Server 探针未返回 HTTP 200 JSON：' + endpoint);
  }
  const reader = response.body.getReader();
  const chunks = [];
  let size = 0;
  try {
    while (true) {
      const { value, done } = await reader.read();
      if (done) break;
      size += value.length;
      if (size > 16 * 1024) throw new Error('Rust Server 探针响应超过 16 KiB：' + endpoint);
      chunks.push(value);
    }
  } finally {
    await reader.cancel();
  }
  const payload = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(Buffer.concat(chunks)));
  if (payload?.status !== 'ok' || payload.version !== version) {
    throw new Error('Rust Server 归档的健康状态或源码版本不匹配：' + endpoint);
  }
}

export async function smoke(executable, { cwd, version }) {
  const windowsRoot = Object.entries(process.env).find(([key]) => key.toUpperCase() === 'SYSTEMROOT');
  const env = { ...(windowsRoot ? Object.fromEntries([windowsRoot]) : {}), BIFANG_LISTEN_ADDR: '127.0.0.1:0', BIFANG_GRPC_LISTEN_ADDR: '127.0.0.1:0', BIFANG_PACKAGE_SMOKE: '1' };
  const child = spawn(executable, [], { cwd, env, stdio: ['ignore', 'ignore', 'pipe'], windowsHide: true });
  const closed = new Promise(resolve => child.once('close', resolve));
  const signal = AbortSignal.timeout(10_000);
  try {
    const port = await new Promise((resolve, reject) => {
      let output = '';
      const abort = () => reject(new Error('等待归档 Rust Server 监听本地端口超时'));
      signal.addEventListener('abort', abort, { once: true });
      child.once('error', reject);
      child.once('close', code => reject(new Error('Rust Server 在报告监听端口前退出：' + code)));
      child.stderr.setEncoding('utf8');
      child.stderr.on('data', chunk => {
        output += chunk;
        const lines = output.split('\n');
        output = lines.pop().slice(-4096);
        for (const line of lines) {
          const match = /^listening on 127\.0\.0\.1:([1-9]\d{0,4})\r?$/u.exec(line);
          if (match && Number(match[1]) <= 65535) resolve(match[1]);
        }
      });
    });
    const base = 'http://127.0.0.1:' + port;
    await Promise.all(healthPaths.map(endpoint => healthy(base, endpoint, version, signal)));
    return healthPaths.map(endpoint => ({ endpoint, status: 200 }));
  } finally {
    if (child.pid && child.exitCode === null && child.signalCode === null) child.kill('SIGKILL');
    child.stderr.destroy();
    await closed;
  }
}
