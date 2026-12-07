---
name: rust-server-cache
description: 为 Rust HTTP 服务接入进程内缓存或 Redis，定义键空间、TTL、写后失效和缓存故障行为，并验证真实命中与过期。
---

# 实施 Rust Server 缓存

1. 只需单进程复用数据时可选 `serverCache = "memory"`。多个实例需要读取同一份缓存时可选 `redis`，由启动配置提供 Redis URL 和适用的键前缀。现有服务沿用已声明的缓存入口和错误语义。 [运行配置](../rust-server-adapter/references/infrastructure.md)
2. 从 Axum 的 `Extension<Arc<cache::Cache>>` 取共享缓存。使用 `get(key)`、`set(key, bytes, ttl)` 和 `delete(key)`。模板的缓存键长 1 至 128 个字符，允许 ASCII 字母、数字和 `-`、`_`、`.`。单值最多 64 KiB，写入 TTL 为 1 毫秒至 24 小时。内存缓存最多 1024 项，达到容量时淘汰最久未访问的项。Redis 默认按服务包名加前缀，共用 Redis 的不同部署应设独立前缀。
3. 用经验证的租户或权限范围与资源标识构造稳定键。读取时区分缓存未命中和缓存故障，并依照项目合同处理回源。权威写入成功后更新或删除受影响的键。有并发写入、权限撤销或跨实例访问时，为相应数据明确允许的陈旧窗口。
4. 验证写入命中、未命中、删除、TTL 到期、作用域隔离和写后失效。内存实现验证容量边界。Redis 实现用隔离实例核对实际键前缀、到期和连接失败。涉及业务路由时，还要验证缓存失效后读回权威数据。
