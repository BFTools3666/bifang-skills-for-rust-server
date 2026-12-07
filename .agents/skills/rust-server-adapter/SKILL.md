---
name: rust-server-adapter
description: 创建、接入或维护毕方 Harness 的 Axum/Tokio HTTP 服务，核对 Cargo 成员、REST 路由、运行配置、健康探针和开发入口。
---

# Rust Server 开发入口

从项目的实际 `Cargo.toml` 和二进制入口确认 Axum Router、应用状态和外部依赖。新项目由 [创建表单](references/creation-form.json) 选择 `server`，从 [服务模板](assets/server/server/README.md) 生成 Cargo 工作区和服务包。作为 Harness Monorepo 成员创建时，依赖和成员并入 Workspace 根 Cargo 工作区。

`serverDatabase` 默认为 `none`。选择 `sqlite` 会生成 SeaORM 依赖、SQLite 迁移和笔记新增、查询示例。开发入口启动时为 `server/data/notes.sqlite3` 应用迁移。 [SQLite 模板](assets/server-sqlite/server/README.md)

先读 [服务开发与接入](references/downstream.md)，按其中的运行合同工作。修改接口或数据语义前，依据项目流程确认调用者、权限、请求与响应、错误和迁移影响。保留现有 OpenAPI、GraphQL SDL 等合同入口。

使用实际依赖树和项目工具链判断可启用的框架功能。复用已有业务库。在 Axum handler 中提取和校验请求、注入服务状态并映射响应，把业务规则放在能脱离 HTTP 验证的用例中。选择数据库、认证、缓存、投递等能力后再加入所需依赖和配置。

框架 API 参考 [Axum Router](https://docs.rs/axum/0.8.9/axum/struct.Router.html) 和 [Axum serve](https://docs.rs/axum/0.8.9/axum/serve/index.html)。
