---
name: rust-server-adapter
description: 在已有毕方 Rust Server 成员中启动或维护 Axum/Tokio 服务，核对 HTTP 合同、Cargo 成员、运行配置和验证入口。
---

# Rust Server 服务开发与接入

技术选型和接线验收从 [Rust Server 技术标准](tokio-axum-ecosystem.md) 开始，结合成员的实际依赖、已启用的 Cargo feature 和对外合同实施。

进入 `server/`，或进入项目已有二进制的 Cargo 成员。用 `cargo run` 启动，`cargo test` 验证服务。新项目默认在 `127.0.0.1:8080` 监听，可用 `BIFANG_LISTEN_ADDR` 指定 IP 和端口。设为 `127.0.0.1:0` 可监听空闲端口，实际地址写入标准错误的 `listening on` 启动日志。两个探针 `GET /healthz` 和 `GET /api/v1/system/health-check` 提供成功状态与 Cargo 包版本。

从成员内的 `server/INFRASTRUCTURE.md` 和 `server/server.env.example` 核对基础设施设置。创建时填写的非敏感配置保存在示例文件。启动或部署时给服务进程配置所需环境变量，凭据由部署系统注入。 [基础设施与配置](infrastructure.md)

配置来源、热更新和轮换按 [运行配置](runtime-configuration.md) 核对。需要批量查询或写入时，从 [批量 API](batch-api.md) 核对接口兼容、授权范围和失败合同。

维护业务功能时，在 Plan 中记录实际调用者、数据约束、部署单元和最高风险的失败结果。Agent 可从 Harness 检出目录运行 `node scripts/harness.mjs load --root <Workspace> --project <ID> --task '业务描述'`，或直接从 [业务场景与验收](business-scenarios.md) 选择适用规则。创建表单记录初始化所选的运行基础设施。调整模块或服务的数据归属时，读取 [单体与微服务边界](architecture-boundaries.md)。

按任务读取 [关系型数据库](../../rust-server-persistence/SKILL.md)、[MongoDB](../../rust-server-mongodb/SKILL.md)、[缓存](../../rust-server-cache/SKILL.md)、[消息队列](../../rust-server-message-queue/SKILL.md)、[对象存储](../../rust-server-object-storage/SKILL.md)、[gRPC](../../rust-server-grpc/SKILL.md)、[结构化日志](../../rust-server-logging/SKILL.md)、[HTTP 中间件](../../rust-server-http-middleware/SKILL.md) 对应的专项 Skill。

接入或维护整包上传与 OTA 服务时，使用 [Rust 应用更新服务](../../rust-server-app-update/SKILL.md) 核对现有路由、客户端合同和随包验证材料。

默认的 SQLite 服务连接运行目录的 `data/app.sqlite3`，在处理 HTTP 请求前应用 `src/sqlite/migration.rs` 中注册的迁移。项目按自身数据模型扩展迁移列表，处理函数通过 `axum::Extension<sea_orm::DatabaseConnection>` 取得数据库连接。默认的进程内缓存和本地对象存储随服务初始化，本地对象目录默认为 `data/storage`。控制台和按日轮转的文件日志默认同时启用。

Rust HTTP API 文档界面统一使用 Scalar。新项目可通过 `/docs` 查看和试用接口，通过 `/openapi.json` 获取合同。页面、脚本和合同由同一个服务提供。更新 REST 路由、请求或响应结构时同步 OpenAPI，并核对 Scalar 页面能读取合同。既有项目沿用现有的 OpenAPI 生成方式、合同入口与文档访问控制。 [Scalar 的 Axum 集成](https://scalar.com/products/api-references/integrations/rust/axum)

GraphQL 查询默认启用。创建时可选择 WebSocket、SSE 或 GraphQL Subscription，开启高级配置后可选择 gRPC 和消息队列。Cargo 成员的 `[features].default` 决定模板启用的协议入口。对已启用的入口按下列方式验证。

- GraphQL 的 `POST /graphql` 接收 JSON，例如 `{"query":"{ health { status version } }"}`。初始查询用于检查传输和 schema 接线。
- WebSocket 的 `/ws` 接收文本 `ping` 并回复 `pong`。按实际项目的消息合同扩展收发。
- SSE 的 `/sse` 立即发送一条 `health` 事件，之后每 5 秒发送一次。事件数据包含状态和版本。可用 `curl -N` 查看持续响应。
- GraphQL Subscription 在 `/graphql/ws` 使用 `graphql-transport-ws`，可用 `subscription { health { status version } }` 检查服务端事件。
- gRPC 在 `BIFANG_GRPC_LISTEN_ADDR`（默认 `127.0.0.1:50051`）提供标准 `grpc.health.v1.Health/Watch` 服务端流。

扩展协议或修改接口时，按 [HTTP 协议、API 文档与兼容](http-protocols.md) 核对身份、连接结束、代理传输及已有客户端。探测内容长度时见 [HEAD 响应与表示长度](head-content-length.md)。

为客户端接线时，使用当前阶段的 API 地址，明确反向代理、TLS 与浏览器跨域约定。启动失败应返回可定位的错误。对接实例编排、运行依赖、长连接或后台任务时，按 [健康探针与有界停机](service-lifecycle.md) 验证就绪与退出行为。

处理业务请求时，用 Axum extractor 解析并校验输入，把权限、事务与领域判断落实到应用用例。按公开接口合同返回错误和状态码，日志中去除凭据及敏感请求数据。验证实际路由、关键拒绝路径及调用方兼容性。

接入已有 Axum/Tokio 服务时，在项目根或 `server/` 的 Cargo 包清单显式写入以下标记，并确认该包只有一个默认可构建二进制和 `src/main.rs` 入口。用 Harness 的 `upgrade --adopt` 先预览范围。服务包的 `package.version` 用显式版本维护。

```toml
[package.metadata.bifang-harness]
adapter = "rust-server"
```
