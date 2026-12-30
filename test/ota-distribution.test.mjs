import assert from 'node:assert/strict';
import test from 'node:test';
import { includeDelta, publishPolicy, selectUpdate } from '../.agents/skills/rust-server-app-update/references/examples/ota-distribution.mjs';

const host = { build: 4, activeBuild: 6 };
const ota = { build: 7, minimumHostBuild: 4 };
const offer = { minimumHostBuild: 4, ota, installer: { build: 8 } };

test('同一 OTA 根据每台宿主判定，缺少能力报告时拒绝投放 OTA', () => {
  const check = (profile, candidate) => candidate === ota && profile.includes('feature');
  const requests = [['feature'], [], ['feature']];
  assert.deepEqual(requests.map(profile => selectUpdate({ ...host, profile }, offer, check)),
    ['ota', 'optionalInstaller', 'ota']);
  assert.equal(selectUpdate(host, offer, assert.fail), 'optionalInstaller');
});

test('允许缺少可选模块时仍拒绝已链接的不兼容版本', () => {
  const check = profile => !profile.has('optional') || profile.get('optional') === 'compatible';
  const empty = { ...host, profile: new Map() };
  const conflict = { ...host, profile: new Map([['optional', 'incompatible']]) };
  assert.equal(selectUpdate(host, offer, check), 'optionalInstaller');
  assert.equal(selectUpdate(empty, offer, check), 'ota');
  assert.equal(selectUpdate(conflict, offer, check), 'optionalInstaller');
});

test('最低宿主门槛和运行构建分别比较', () => {
  assert.equal(selectUpdate({ ...host, profile: ['feature'] }, { ...offer, ota: { ...ota, minimumHostBuild: 5 } }, () => true), 'optionalInstaller');
  assert.equal(selectUpdate({ ...host, activeBuild: 8, profile: ['feature'] }, offer, () => true), 'none');
});

test('原生强更优先，缺少满足门槛且可升级的整包时报告策略故障', () => {
  const forced = { ...offer, minimumHostBuild: 5 };
  const current = { ...host, profile: ['feature'] };
  assert.equal(selectUpdate(current, forced, assert.fail), 'requiredInstaller');
  for (const invalid of [{ installer: null }, { minimumHostBuild: 9 }, { installer: { build: 6 } }]) {
    assert.throws(() => selectUpdate(current, { ...forced, ...invalid }, assert.fail), /Missing mandatory installer/);
  }
});

test('仅纳入同一范围、可节省传输量且回放命中原始目标身份的增量', () => {
  const base = { scope: 'a', build: 2 };
  const target = { scope: 'a', build: 3, wireSize: 9, rawIdentity: 'restored' };
  const patch = { size: 5 };
  assert.equal(includeDelta(base, target, patch, () => 'restored'), true);
  for (const result of [null, 'wire', 'wrong']) assert.equal(includeDelta(base, target, patch, () => result), false);
  assert.equal(includeDelta(base, { ...target, rawIdentity: null }, patch, assert.fail), false);
  for (const invalid of [null, { ...base, scope: 'b' }, target]) {
    assert.equal(includeDelta(invalid, target, patch, assert.fail), false);
  }
  for (const size of [0, 9, 10]) assert.equal(includeDelta(base, target, { size }, assert.fail), false);
});

test('过期发布请求和撤回后复用已占用构建号均被拒绝', () => {
  const published = publishPolicy({ revision: 1, highestBuild: 3 }, 1, 4);
  assert.throws(() => publishPolicy(published, 1, 5), /Stale release/);
  const withdrawn = { ...published, revision: 3, activeBuild: null };
  for (const build of [3, 4, NaN]) assert.throws(() => publishPolicy(withdrawn, 3, build), /Stale release/);
  assert.equal(publishPolicy(withdrawn, 3, 5).highestBuild, 5);
});
