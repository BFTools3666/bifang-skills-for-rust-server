---
name: rust-server-persistence
description: 为 Rust HTTP 服务用 SeaORM 接入 SQLite、PostgreSQL 或 MySQL，维护关系型仓储、事务和 schema 迁移。覆盖租户约束、幂等性、并发和恢复。
---

# 实施 Rust 关系型持久化

大数据量、批量查询和资源压力查[查询成本与一致性](references/query-efficiency.md)。

参数绑定、连接复用和数值边界按[语句类型一致性](references/bind-types.md)核查。

- 新建 Rust Server 可在创建表单选择 SQLite、PostgreSQL 或 MySQL。SQLite 使用运行目录下的 `data/app.sqlite3`，在 `src/sqlite/migration.rs` 登记迁移。PostgreSQL 和 MySQL 通过 `BIFANG_DATABASE_URL` 连接，在 `src/sql_database.rs` 登记迁移。三者在处理请求前应用迁移，处理函数通过 Axum 的 `Extension<sea_orm::DatabaseConnection>` 取得连接。MongoDB 文档存储使用专项 Skill。 [运行配置](../rust-server-adapter/references/infrastructure.md) · [MongoDB 文档存储](../rust-server-mongodb/SKILL.md)
- 新增关系型数据库能力并需要 ORM 时，默认使用 SeaORM。启用时核对共用 Rust 候选版本和项目工具链，仅选择目标数据库的驱动及所需 Tokio/TLS 特性。沿用既有服务的数据库、ORM 或原生驱动及迁移入口。针对实际目标方言和版本验证。 [共用 Rust 依赖候选](https://github.com/BFTools3666/bifang-skills-for-rust/blob/main/.agents/skills/bifang-rust-dependency-review/references/registry-candidates.json) · [SeaORM 驱动与运行时](https://www.sea-ql.org/SeaORM/docs/install-and-config/database-and-async-runtime/)
- 启动时用 SeaORM `ConnectOptions` 配置和复用连接池。常规 CRUD 用 `Entity` 与 `ActiveModel`，动态条件、聚合、子查询和批量 upsert 用 `sea_orm::sea_query` 构造。SeaORM 与 SeaQuery 无法表达，或实测证明其路径是性能瓶颈时，才使用 SQLx 参数化查询，并在模块注释写明原因和对应的测量。仓储保留租户范围和领域类型映射。跨仓储事务由应用层用 `TransactionTrait` 开启，查询和写入接收同一事务。既有 SQLx 模块沿用已配置的池、`Transaction` 和绑定参数。SQLite 写事务需要开始即取得写锁时，用 `begin_with_options` 指定 `SqliteTransactionMode::Immediate`。保留数据库约束和接口约定的标识、时间与金额表示。 [SeaORM ActiveModel](https://www.sea-ql.org/SeaORM/docs/basic-crud/active-model/) · [共用 Rust 兼容边界](https://github.com/BFTools3666/bifang-skills-for-rust/blob/main/.agents/skills/bifang-rust-dependency-review/references/compatibility-feedback.md#seaorm-2-的参数化语句与执行器) · [SeaORM 事务](https://www.sea-ql.org/SeaORM/docs/advanced-query/transaction/)
- 下单、扣库存、审批或回调可能重试或并发时，用数据库约束、条件更新或短事务保护业务不变量。需要重放时，明确幂等范围、请求冲突、结果保留和未知结果的恢复路径。外部副作用另约定去重、查询、对账或补偿。 [业务写入与幂等恢复](references/write-consistency.md)
- 可变列表明确稳定排序、过滤作用域、页长和可见性合同。已上线的数据库变更核对目标方言、锁等待、新旧版本兼容及回填恢复。 [可变列表与在线迁移](references/query-and-migration.md)
- SeaORM 模板使用与 ORM 版本兼容的 `sea-orm-migration` 和 `MigratorTrait`。生产迁移核对已部署入口和实际迁移模式，保留历史记录，并按已选方言演练切换与恢复。 [数据库迁移实现与验证](references/query-and-migration.md#已上线数据库变更) · [SeaORM 迁移](https://www.sea-ql.org/SeaORM/docs/migration/setting-up-migration/)
- 服务承诺在数据事故后可恢复时，约定 RPO、RTO、可用恢复点和恢复范围，在隔离环境核对数据库、对象版本与未完成的业务投递。 [数据事故恢复与时间点恢复](references/data-recovery.md)
- 金额、跨时区账期、历史成交或账户与租户退出涉及数据生命周期时，明确精度、历史口径、撤权、恢复冲突与留存策略。 [金额、账期与数据生命周期](references/business-data.md)
- 用数据库断言成功、重复键冲突、事务中途失败回滚、适用的并发写与跨租户访问，以及重启后的持久化。需验证重启时使用可重新打开的临时数据库。HTTP 真验同时确认稳定错误映射。
