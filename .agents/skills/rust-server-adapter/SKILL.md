---
name: rust-server-adapter
description: 创建、接入或维护毕方 Harness 的 Axum/Tokio HTTP 服务，核对 Cargo 成员、REST 路由、运行配置、健康探针和开发入口。
---

# Rust Server 开发入口

从项目的实际 `Cargo.toml` 和二进制入口确认 Axum Router、应用状态和外部依赖。新项目由 [创建表单](references/creation-form.json) 选择 `server`，从 [服务模板](assets/server/server/README.md) 生成 Cargo 工作区和服务包。作为 Harness Monorepo 成员创建时，依赖和成员并入 Workspace 根 Cargo 工作区。

创建时按 [基础设施与配置](references/infrastructure.md) 选择数据库、推送协议、缓存和对象存储。默认启用 SQLite、GraphQL 查询、进程内缓存、本地对象存储及控制台和轮转文件日志。WebSocket、SSE、GraphQL Subscription 可多选。开启高级配置后确认 gRPC 和消息队列。将确认的非敏感参数写入环境变量样例，凭据由部署进程注入。推送与 Scalar 的业务验收见 [HTTP 协议与 API 文档](references/http-protocols.md)。

探测内容长度时见 [HEAD 响应与表示长度](references/head-content-length.md)。

按任务读取 [关系型数据库](../rust-server-persistence/SKILL.md)、[MongoDB](../rust-server-mongodb/SKILL.md)、[缓存](../rust-server-cache/SKILL.md)、[消息队列](../rust-server-message-queue/SKILL.md)、[对象存储](../rust-server-object-storage/SKILL.md)、[gRPC](../rust-server-grpc/SKILL.md)、[结构化日志](../rust-server-logging/SKILL.md)、[HTTP 中间件](../rust-server-http-middleware/SKILL.md) 对应的专项 Skill。

先读 [服务开发与接入](references/downstream.md)，按实际需求从 [业务场景与验收](references/business-scenarios.md) 选择规则。Rust HTTP API 文档界面统一使用 Scalar，新项目默认提供 `/docs` 和 `/openapi.json`。既有项目接入 Scalar 时沿用已有的 OpenAPI 生成方式、合同入口与访问控制。修改接口或数据语义前，确认调用者、权限、请求与响应、错误和迁移影响，按 [API 契约与客户端兼容](references/http-protocols.md#api-契约与客户端兼容) 同步 OpenAPI 与适用的 GraphQL SDL。

创建表单用于确认成员启动所需的基础设施。维护业务时，Agent 从当前任务和成员事实选择适用的规则。可运行 `node scripts/harness.mjs load --root <Workspace> --project <ID> --task '业务描述'` 获取相关入口，或直接从场景表查找。涉及职责拆分、数据写入归属或不同部署单元时，读取 [单体与微服务边界](references/architecture-boundaries.md)。

配置来源、热更新和轮换按 [运行配置](references/runtime-configuration.md) 核对。合并多个资源查询或批量写入前明确请求限额、逐项授权和失败语义，按 [批量 API](references/batch-api.md) 验收。

选型时先读 [Rust Server 技术标准](references/tokio-axum-ecosystem.md)。使用实际依赖树和项目工具链判断可启用的框架功能。Axum handler 提取和校验请求、注入服务状态并映射响应，业务规则放在能脱离 HTTP 验证的用例中。

框架 API 参考 [Axum Router](https://docs.rs/axum/0.8.9/axum/struct.Router.html) 和 [Axum serve](https://docs.rs/axum/0.8.9/axum/serve/index.html)。
