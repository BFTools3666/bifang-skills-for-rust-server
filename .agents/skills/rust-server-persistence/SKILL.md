---
name: rust-server-persistence
description: 为 Rust HTTP 服务用 SeaORM 接入 SQLite、PostgreSQL 或 MySQL，维护关系型仓储、事务和 schema 迁移。覆盖租户约束、幂等性、并发和恢复。
---

# 实施 Rust 关系型持久化

- 新建 Rust Server 可在创建表单选择 SQLite、PostgreSQL 或 MySQL。SQLite 使用运行目录下的 `data/app.sqlite3`，在 `src/sqlite/migration.rs` 登记迁移。PostgreSQL 和 MySQL 通过 `BIFANG_DATABASE_URL` 连接，在 `src/sql_database.rs` 登记迁移。三者在处理请求前应用迁移，处理函数通过 Axum 的 `Extension<sea_orm::DatabaseConnection>` 取得连接。MongoDB 文档存储使用专项 Skill。 [运行配置](../rust-server-adapter/references/infrastructure.md) · [MongoDB 文档存储](../rust-server-mongodb/SKILL.md)
- 新增关系型数据库能力并需要 ORM 时，默认使用 SeaORM。启用时核对共用 Rust 候选版本和项目工具链，仅选择目标数据库的驱动及所需 Tokio/TLS 特性。沿用既有服务的数据库、ORM 或原生驱动及迁移入口。针对实际目标方言和版本验证。 [共用 Rust 依赖候选](https://github.com/BFTools3666/bifang-skills-for-rust/blob/main/.agents/skills/bifang-rust-dependency-review/references/registry-candidates.json) · [SeaORM 驱动与运行时](https://www.sea-ql.org/SeaORM/docs/install-and-config/database-and-async-runtime/)
- SeaORM 实体留在持久化层，由仓储向应用层映射领域类型。进程启动时按配置建立连接池。应用层拥有跨仓储事务，各仓储操作使用传入的同一事务。保留唯一性、外键和适用的幂等约束，查询、更新和聚合使用应用层确定的租户范围。响应沿用已约定的标识、时间单位和金额表示。手写 SQL 使用参数绑定，并核对连接与事务的执行入口。 [共用 Rust 兼容边界](https://github.com/BFTools3666/bifang-skills-for-rust/blob/main/.agents/skills/bifang-rust-dependency-review/references/compatibility-feedback.md#seaorm-2-的参数化语句与执行器) · [SeaORM 事务](https://www.sea-ql.org/SeaORM/docs/advanced-query/transaction/)
- 首次建立 SeaORM 迁移流程时使用与 ORM 版本兼容的 `sea-orm-migration`，目标数据库已有迁移时复用现有入口。发布前在授权的隔离环境用同一迁移产物验证历史状态、数据断言和回退或恢复路径。生产执行按目标项目的实际门禁和授权处理。 [SeaORM 迁移](https://www.sea-ql.org/SeaORM/docs/migration/setting-up-migration/) · [Harness 数据库迁移流程](https://github.com/BFTools3666/bifang-harness/blob/main/WORKFLOWS.md#数据库迁移)
- 用数据库断言成功、重复键冲突、事务中途失败回滚、适用的并发写与跨租户访问，以及重启后的持久化。需验证重启时使用可重新打开的临时数据库。HTTP 真验同时确认稳定错误映射。
