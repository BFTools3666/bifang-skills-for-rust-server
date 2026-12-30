// 读缓存策略的离线反例。用内存数据库复现提交顺序，用手动时钟和字节缓冲控制边界。
// 这些用例不连接 Redis，也不代表对具体服务的容量或多实例一致性验证。
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { DatabaseSync } from 'node:sqlite';
import test from 'node:test';

test('旧读只回填取样版本，提交、回滚及重连均保留正确版本', async t => {
  const db = new DatabaseSync(':memory:');
  t.after(() => db.close());
  db.exec("CREATE TABLE sample (rev INTEGER, value TEXT); INSERT INTO sample VALUES (1, 'A')");
  const snapshot = () => db.prepare('SELECT rev, value FROM sample').get();
  const cache = new Map();
  const fill = row => cache.set(row.rev, row.value);
  const resume = Promise.withResolvers();
  const old = snapshot();
  const slow = resume.promise.then(() => fill(old));
  db.exec("BEGIN; UPDATE sample SET rev = 2, value = 'B'; COMMIT");
  const committed = snapshot();
  fill(committed);
  resume.resolve();
  await slow;
  assert.equal(cache.get(committed.rev), 'B');
  db.exec("BEGIN; UPDATE sample SET rev = 3, value = 'C'; ROLLBACK");
  assert.deepEqual({ ...snapshot() }, { rev: 2, value: 'B' });
  // 断联期间直接读取权威版本，恢复连接时缓存仅剩旧值。
  cache.delete(committed.rev);
  const offline = snapshot();
  assert.equal(cache.get(1), 'A');
  assert.equal(cache.get(offline.rev) ?? offline.value, 'B');
});

test('多层回填共享最早截止点，到期的快照不能写入或命中', () => {
  const writes = [];
  const read = now => writes.filter(entry => entry.at + entry.ttl > now);
  function fill(expires, now) {
    if (expires > now) writes.push({ at: now, ttl: expires - now });
  }
  const deadline = (sampled, ttl, dataEnd, windowEnd) => Math.min(sampled + ttl, dataEnd, windowEnd);
  const limit = deadline(0, 10, 8, 9);
  fill(limit, 6);
  const { at, ttl } = writes[0];
  fill(at + ttl, 7);
  fill(limit, 8);
  fill(limit, 9);
  assert.deepEqual(writes, [{ at: 6, ttl: 2 }, { at: 7, ttl: 1 }]);
  assert.equal(read(7).length, 2);
  assert.equal(read(8).length, 0);
  assert.equal(deadline(3, 2, 8, 9), 5);
  assert.equal(deadline(3, 9, 8, 7), 7);
});

test('同一请求的并行子任务共用截止点，本地预算耗尽时跳过命令', async () => {
  let now = 0, reconnects = 0;
  const calls = [];
  function request() {
    const deadline = now + 10;
    return (operation, send) => {
      const left = deadline - now;
      if (left <= 0) return 'budget_exhausted';
      calls.push([operation, left]);
      const result = send(left);
      if (result === 'disconnected') reconnects++;
      return result;
    };
  }
  const run = request();
  const pending = Promise.withResolvers();
  const first = run('prefetch', () => pending.promise);
  now = 7;
  assert.equal(run('read', left => left), 3);
  pending.resolve('complete');
  assert.equal(await first, 'complete');
  now = 10;
  assert.equal(run('fill', assert.fail), 'budget_exhausted');
  now = 12;
  assert.equal(run('read', assert.fail), 'budget_exhausted');
  assert.deepEqual(calls, [['prefetch', 10], ['read', 3]]);
  assert.equal(reconnects, 0);
  const next = request();
  assert.equal(next('read', left => left), 10);
  assert.equal(next('read', () => 'command_timeout'), 'command_timeout');
  assert.equal(reconnects, 0);
  next('read', () => 'disconnected');
  assert.equal(reconnects, 1);
});

test('批量回复按位置还原，仅同范围同版本的空槽合并，整批失败不回填', () => {
  const cache = new Map([['a', 'A'], ['c', 'C']]);
  function batch(keys, reply) {
    const fromSource = new Map();
    const writes = [];
    const values = keys.map((key, i) => {
      if (typeof reply?.[i] === 'string') return reply[i];
      if (!fromSource.has(key)) fromSource.set(key, key.toUpperCase());
      return fromSource.get(key);
    });
    if (reply) {
      for (const [key, value] of fromSource) {
        cache.set(key, value);
        writes.push(key);
      }
    }
    return [values, [...fromSource.keys()], writes];
  }
  const keys = ['a', 'b', 'b', 'c'];
  const expected = ['A', 'B', 'B', 'C'];
  const mget = () => keys.map(key => cache.get(key) ?? null);
  assert.deepEqual(batch(keys, mget()), [expected, ['b'], ['b']]);
  assert.deepEqual(batch(keys, mget()), [expected, [], []]);
  assert.deepEqual(batch(keys, null), [expected, ['a', 'b', 'c'], []]);
  const scoped = ['s:1:b', 's:2:b', 't:1:b'];
  assert.deepEqual(batch(scoped, [null, null, 42]), [['S:1:B', 'S:2:B', 'T:1:B'], scoped, scoped]);
});

test('分片全部写成后才替换清单，缺片、损坏、错键和越界均未命中', () => {
  const manifests = new Map();
  const chunks = new Map();
  const digest = (key, bytes) => createHash('sha256').update(JSON.stringify(key)).update(bytes).digest('hex');
  function publish(key, value, stopAfter = Infinity) {
    const bytes = Buffer.from(value);
    if (bytes.length > 8) return;
    const id = digest(key, bytes);
    const parts = Math.ceil(bytes.length / 2);
    for (let i = 0; i < parts; i++) {
      if (i === stopAfter) return;
      chunks.set(id + '.' + i, bytes.subarray(i * 2, i * 2 + 2));
    }
    manifests.set(key, { id, parts, size: bytes.length });
  }
  function get(key, read = id => chunks.get(id)) {
    const manifest = manifests.get(key);
    if (!manifest) return null;
    const { id, parts, size } = manifest;
    if (!Number.isSafeInteger(size) || size <= 0 || size > 8 || parts !== Math.ceil(size / 2) ||
        !/^[a-f0-9]{64}$/u.test(id)) return null;
    const buffers = [];
    for (let i = 0; i < parts; i++) {
      const chunk = read(id + '.' + i);
      if (chunk?.length !== Math.min(2, size - 2 * i)) return null;
      buffers.push(chunk);
    }
    const bytes = Buffer.concat(buffers);
    return digest(key, bytes) === id ? bytes.toString() : null;
  }
  publish('utf8', '字节');
  assert.equal(get('utf8'), '字节');
  publish('k', 'abc');
  publish('k', 'xyz', 1);
  assert.equal(get('k'), 'abc');
  publish('k', 'xyz');
  assert.equal(get('k'), 'xyz');
  const manifest = manifests.get('k');
  manifests.set('other', manifest);
  assert.equal(get('other'), null);
  const last = manifest.id + '.1';
  chunks.set(last, Buffer.from('c'));
  assert.equal(get('k'), null);
  chunks.delete(last);
  assert.equal(get('k'), null);
  for (const bounds of [{ size: 10, parts: 5 }, { parts: 999 }]) {
    manifests.set('k', { ...manifest, ...bounds });
    assert.equal(get('k', assert.fail), null);
  }
});

test('直接命中、等待并发结果和回源各计一次，写失败独立计数', async t => {
  const source = Promise.withResolvers();
  const load = t.mock.fn(() => source.promise);
  const put = t.mock.fn(async () => { throw new Error('write failed'); });
  const outcomes = [];
  let pending, failures = 0;
  async function lookup(cached) {
    if (cached != null) {
      outcomes.push('direct');
      return cached;
    }
    if (pending) {
      outcomes.push('shared');
      return pending;
    }
    outcomes.push('origin');
    pending = load();
    const value = await pending;
    pending = undefined;
    try { await put(value); } catch { failures++; }
    return value;
  }
  const all = Promise.all([lookup('A'), lookup(null), lookup(null)]);
  source.resolve('B');
  assert.deepEqual(await all, ['A', 'B', 'B']);
  assert.deepEqual(outcomes, ['direct', 'origin', 'shared']);
  assert.equal(outcomes.filter(result => result === 'direct').length / outcomes.length, 1 / 3);
  assert.equal(load.mock.callCount(), 1);
  assert.equal(put.mock.callCount(), 1);
  assert.equal(failures, 1);
});
