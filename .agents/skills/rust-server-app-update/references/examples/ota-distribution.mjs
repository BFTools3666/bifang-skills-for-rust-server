// 离线决策示例。候选均已匹配目标、发布状态、运行时和安装能力，交付同一变更，构建号可直接比较。
// 仅按当前宿主标准筛选：profile 缺失拒绝投放 OTA，非法报告在解析时拒绝。checkProfile 使用实际协议的检查器。
export function selectUpdate(host, { minimumHostBuild, installer, ota }, checkProfile) {
  const current = Math.max(host.build, host.activeBuild);
  const canUpgrade = installer && installer.build > current;
  if (host.build < minimumHostBuild) {
    if (!canUpgrade || installer.build < minimumHostBuild) throw new Error('Missing mandatory installer');
    return 'requiredInstaller';
  }
  if (ota && ota.build > current && host.build >= ota.minimumHostBuild &&
      host.profile !== undefined && checkProfile(host.profile, ota) === true) {
    return 'ota';
  }
  return canUpgrade ? 'optionalInstaller' : 'none';
}

// 事务内已读到当前策略。同一回执的重试已单独处理，撤回保留 highestBuild。
export function publishPolicy(policy, revision, build) {
  if (policy.revision !== revision || !Number.isSafeInteger(build) || build <= policy.highestBuild) throw new Error('Stale release');
  return { revision: revision + 1, highestBuild: build, activeBuild: build };
}

// 基线与目标已独立验签，scope 是同一分发范围的标识。回调按协议回放补丁并返回还原包身份，回放失败返回 null。
export function includeDelta(base, target, patch, replay) {
  if (!base || !patch || !Number.isSafeInteger(patch.size) || patch.size <= 0 || patch.size >= target.wireSize) return false;
  if (!target.scope || base.scope !== target.scope || base.build >= target.build) return false;
  if (!target.rawIdentity || !Number.isSafeInteger(target.wireSize)) return false;
  return replay(base, patch) === target.rawIdentity;
}
