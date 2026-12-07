---
name: rust-server-mongodb
description: 为 Rust HTTP 服务用官方 MongoDB 驱动接入文档存储，实施租户范围、版本并发、索引和真实数据库验收。
---

# 实施 Rust Server MongoDB 文档存储

1. 新建服务选择 `serverDatabase = "mongo"`，启用 Cargo 的 `mongo` feature。启动时用 `BIFANG_DATABASE_URL` 和 `BIFANG_MONGODB_DATABASE` 建立客户端并执行 ping。维护既有服务时读取它实际连接的数据库、集合和认证配置。 [运行配置](../rust-server-adapter/references/infrastructure.md)
2. 从 Axum 的 `Extension<mongodb::Database>` 取共享连接。用项目声明的集合名和经应用验证的租户标识创建 `mongo_database::ScopedDocuments`。`insert` 生成文档 ID 和初始版本 1，业务载荷放在 `data` 下。查询和写入都按租户及 ID 限定范围，并将 BSON 映射为项目的接口类型。
3. 用 `find` 读取文档和当前 `version`，将接口合同中的预期版本传给 `update` 或 `delete`。更新匹配后原子递增版本。不存在、租户不匹配和版本过期均返回 `false`。需要向同租户调用方提示版本冲突时，先在同一授权范围内核对当前版本。按真实查询建立索引，租户内唯一业务键用包含租户字段的复合唯一索引。
4. 在隔离 MongoDB 上验证正常启动、同租户读写、跨租户拒绝、旧版本更新和删除失败，以及两个同版本并发更新只有一次成功。涉及 HTTP 时同时验证实际路由的授权与错误映射。探针成功只证明连接可用。
