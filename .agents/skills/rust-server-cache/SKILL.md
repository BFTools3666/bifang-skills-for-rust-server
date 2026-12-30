---
name: rust-server-cache
description: 为 Rust HTTP 服务接入进程内缓存或 Redis，用 Docker 搭建本地 Redis，定义键空间、TTL、写后失效和缓存故障行为，并验证真实命中与过期。
---

# 实施 Rust Server 缓存

本地联调 Redis 时优先复用 [Docker 搭建与 Rustls 接线指南](references/local-redis.md) 和[独立启动脚本](scripts/setup-local-redis.mjs)。先检查项目已有实例，按需启动独立服务。

1. 只需单进程复用数据时可选 `serverCache = "memory"`。多个实例需要读取同一份缓存时可选 `redis`，由启动配置提供 Redis URL 和适用的键前缀。现有服务沿用已声明的缓存入口和错误语义。 [运行配置](../rust-server-adapter/references/infrastructure.md)
2. 从 Axum 的 `Extension<Arc<cache::Cache>>` 取共享缓存。使用 `get(key)`、`set(key, bytes, ttl)` 和 `delete(key)`。模板的缓存键长 1 至 128 个字符，允许 ASCII 字母、数字和 `-`、`_`、`.`。单值最多 64 KiB，写入 TTL 为 1 毫秒至 24 小时。内存缓存最多 1024 项，达到容量时淘汰最久未访问的项。Redis 默认按服务包名加前缀，共用 Redis 的不同部署应设独立前缀。
3. Redis 复用模板的 `redis::aio::ConnectionManager`。共享可克隆的多路复用连接，由驱动按配置重连。写值和 TTL 通过一条 `SET ... PX` 提交。调用方处理断线时返回的命令错误，并按实际写入语义决定是否重试。 [redis-rs ConnectionManager](https://docs.rs/redis/latest/redis/aio/struct.ConnectionManager.html) · [Redis SET](https://redis.io/docs/latest/commands/set/)
4. 用经验证的租户或权限范围与资源标识构造稳定键。读取时区分缓存未命中和缓存故障，并依照项目合同处理回源。权威写入成功后更新或删除受影响的键。有并发写入、权限撤销或跨实例访问时，为相应数据明确允许的陈旧窗口。
5. 验证写入命中、未命中、删除、TTL 到期、作用域隔离和写后失效。内存实现验证容量边界。Redis 实现用隔离实例核对实际键前缀、到期、断线及后续恢复。涉及业务路由时，还要验证缓存失效后读回权威数据。
6. 依据回源并发量、长尾延迟或 Redis 容量数据选择热点保护与跨实例一致性策略。明确最大陈旧窗口、回源和等待预算及故障时的可用响应。 [缓存回源、热点与多实例一致性](references/cache-resilience.md)

按要验证的行为选择读缓存指南。示例数字只用于复现边界。

- [统计读缓存设计](references/cache-design.md)　先判断缓存收益，再按授权范围、分页顺序和受影响的时间窗口设计键与失效。
- [缓存版本与剩余有效期](references/cache-freshness.md)　检查慢查询晚回填、重连后的旧值与多层缓存续期。
- [批量读取与指标](references/cache-batch-reads.md)　区分共享超时预算、部分命中和整批超时，核对命中率分母。
- [大值分片与清单](references/cache-chunks.md)　只在确需分片时检查发布顺序、尺寸限制和缺片处理。
