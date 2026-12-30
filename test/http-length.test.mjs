import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { once } from 'node:events';
import { createServer } from 'node:http';
import { test } from 'node:test';

async function loopback(t, handler) {
  const server = createServer(handler);
  t.after(() => new Promise(resolve => {
    server.close(resolve);
    server.closeAllConnections();
  }));
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const base = 'http://127.0.0.1:' + server.address().port;
  return (path, method = 'GET') => fetch(base + path, { method, signal: AbortSignal.timeout(5000) });
}

test('HEAD 的正文始终为空，表示长度区分已知、零、未知和无效响应', async t => {
  const request = await loopback(t, (req, res) => {
    const lengths = { '/known': '3', '/empty': '0', '/invalid': 'invalid' };
    if (req.url in lengths) res.setHeader('Content-Length', lengths[req.url]);
    res.end(req.method === 'GET' && req.url !== '/empty' ? 'abc' : undefined);
  });
  for (const [path, expected] of [['/known', '3'], ['/empty', '0'], ['/unknown', null]]) {
    const response = await request(path, 'HEAD');
    assert.equal(response.status, 200);
    assert.equal(response.headers.get('content-length'), expected);
    assert.equal((await response.arrayBuffer()).byteLength, 0);
  }
  const get = await request('/known');
  assert.equal(get.headers.get('content-length'), '3');
  assert.equal(await get.text(), 'abc');
  await assert.rejects(request('/invalid', 'HEAD'), { name: 'TypeError' });
});

const digest = bytes => createHash('sha256').update(bytes).digest('hex');

test('同样收到 HTTP 200，截断会导致读取失败，等长损坏需要另验内容', async t => {
  let disconnect;
  const request = await loopback(t, (req, res) => {
    res.writeHead(200, { 'Content-Length': 6 });
    if (req.url === '/short') {
      disconnect = () => res.destroy();
      res.write('abc');
    } else {
      res.end('abcdeX');
    }
  });
  const short = await request('/short');
  assert.equal(short.status, 200);
  disconnect(); // 先让客户端收到响应头，再模拟连接中断。
  await assert.rejects(short.arrayBuffer(), { name: 'TypeError' });
  const changed = await request('/changed');
  assert.equal(changed.status, 200);
  const bytes = Buffer.from(await changed.arrayBuffer());
  assert.equal(bytes.length, 6);
  assert.notEqual(digest(bytes), digest('abcdef'));
});

// 仅用于允许提前发送前缀的中转流。此夹具把单块上限设为 2 字节。
function* verifiedChunks(chunks, remaining, expectedDigest) {
  const hash = createHash('sha256');
  let pending;
  for (const chunk of chunks) {
    const bytes = Buffer.from(chunk);
    if (!bytes.length) continue;
    if (bytes.length > 2) throw new Error('chunk limit');
    remaining -= bytes.length;
    if (remaining < 0) throw new Error('too long');
    hash.update(bytes);
    if (pending) yield pending;
    pending = bytes;
  }
  if (remaining !== 0 || hash.digest('hex') !== expectedDigest) throw new Error('mismatch');
  if (pending) yield pending;
}

test('按字节计数，EOF 校验通过后才能交付最后一个非空块', () => {
  const collect = (chunks, length = 6, expected = 'abcdef') =>
    Buffer.concat([...verifiedChunks(chunks, length, digest(expected))]).toString();
  assert.equal(collect(['ab', 'cd', 'ef', '']), 'abcdef');
  assert.equal(collect(['é'], 2, 'é'), 'é');
  assert.equal(collect([], 0, ''), '');
  assert.throws(() => collect([], 0, 'x'), /mismatch/u);
  assert.throws(() => collect([]), /mismatch/u);
  assert.throws(() => collect(['abc', 'def']), /chunk limit/u);
  for (const end of [['eX', ''], ['e'], ['ef', 'g']]) {
    const stream = verifiedChunks(['ab', 'cd', ...end], 6, digest('abcdef'));
    assert.equal(stream.next().value.toString(), 'ab');
    assert.equal(stream.next().value.toString(), 'cd');
    assert.throws(() => stream.next(), /mismatch|too long/u);
  }
});
