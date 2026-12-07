---
name: rust-server-adapter
description: 创建、接入或维护毕方 Harness 的 Axum/Tokio HTTP 服务，核对 Cargo 成员、REST 路由、运行配置、健康探针和开发入口。
---

# Rust Server 开发入口

从项目的实际 `Cargo.toml` 和二进制入口确认 Axum Router、应用状态和外部依赖。新项目由 [创建表单](references/creation-form.json) 选择 `server`，从 [服务模板](assets/server/server/README.md) 生成 Cargo 工作区和服务包。作为 Harness Monorepo 成员创建时，依赖和成员并入 Workspace 根 Cargo 工作区。

创建时按 [基础设施与配置](references/infrastructure.md) 选择数据库、缓存、MQ、对象存储、日志及协议。默认只启用控制台日志。SQLite 提供中性迁移入口，其他数据库按配置初始化。GraphQL、WebSocket、SSE 和 gRPC 可独立多选，由 Cargo features 控制。WebSocket、SSE 与 Scalar 的业务验收见 [HTTP 协议与 API 文档](references/http-protocols.md)。

按任务读取 [关系型数据库](../rust-server-persistence/SKILL.md)、[MongoDB](../rust-server-mongodb/SKILL.md)、[缓存](../rust-server-cache/SKILL.md)、[消息队列](../rust-server-message-queue/SKILL.md)、[对象存储](../rust-server-object-storage/SKILL.md)、[gRPC](../rust-server-grpc/SKILL.md)、[结构化日志](../rust-server-logging/SKILL.md)、[HTTP 中间件](../rust-server-http-middleware/SKILL.md) 对应的专项 Skill。

先读 [服务开发与接入](references/downstream.md)，按其中的运行合同工作。Rust HTTP API 文档界面统一使用 Scalar，新项目默认提供 `/docs` 和 `/openapi.json`。既有项目接入 Scalar 时沿用已有的 OpenAPI 生成方式、合同入口与访问控制。修改接口或数据语义前，依据项目流程确认调用者、权限、请求与响应、错误和迁移影响，同步 OpenAPI 与适用的 GraphQL SDL。

使用实际依赖树和项目工具链判断可启用的框架功能。复用已有业务库。在 Axum handler 中提取和校验请求、注入服务状态并映射响应，把业务规则放在能脱离 HTTP 验证的用例中。选择数据库、认证、缓存、投递等能力后再加入所需依赖和配置。

框架 API 参考 [Axum Router](https://docs.rs/axum/0.8.9/axum/struct.Router.html) 和 [Axum serve](https://docs.rs/axum/0.8.9/axum/serve/index.html)。
