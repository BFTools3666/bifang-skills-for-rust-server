# Rust Server 技术标准

这些选型用于新建 Rust Server 和新增对应能力。维护既有服务时，沿用项目已确认的运行时、生成器、数据库和接口合同。依赖版本与通用 Rust 规则统一核对，依据实际 `Cargo.toml`、Cargo feature、工具链和部署约束判断能用的功能。 [Rust 通用技术标准](https://github.com/BFTools3666/bifang-skills-for-rust/blob/main/.agents/skills/bifang-rust-dependency-review/references/technology-standards.md)

| 层级 | Harness 的技术选型 |
| --- | --- |
| 异步运行与 HTTP | Tokio 负责调度和异步 I/O，Axum 负责路由、状态和提取器，Tower 与 `tower-http` 装配 HTTP 中间件。新服务模板已接入。 |
| REST 文档 | 新服务在 `/openapi.json` 提供 OpenAPI 3.1，在 `/docs` 用 Scalar 查看和试用。模板用 `scalar_api_reference` 随服务提供前端脚本。需要从类型和注解生成 OpenAPI 时，可按依赖规范评估 Utoipa，并让 Scalar 读取同一个合同入口。 [HTTP 协议与文档验收](http-protocols.md#scalar-和-openapi) |
| GraphQL | `async-graphql` 与 `async-graphql-axum` 接入 Axum。模板默认在 `POST /graphql` 启用查询，Subscription 按需开启。 [GraphQL 查询和订阅](../../rust-server-graphql/SKILL.md) |
| 关系型数据库 | 新服务默认启用 SQLite，SQLite、PostgreSQL 与 MySQL 均使用 SeaORM 及对应迁移入口。新增常规 CRUD 优先用 `Entity` 与 `ActiveModel`，复杂查询可用 SeaQuery 或参数化 SQL。沿用既有库的迁移台账、字段及事务语义。 [关系型持久化](../../rust-server-persistence/SKILL.md) |
| 业务时间 | 需要时间戳、日历或时区计算时按需采用 Jiff，保留既有存储与序列化格式。耗时用单调时钟 `std::time::Instant`，异步超时用 `tokio::time`。 [Jiff](https://docs.rs/jiff/latest/jiff/) |
| 认证令牌 | 有用户身份需求时沿用项目采用的身份提供方和令牌合同。自建 JWT 会话可参考采用 `jsonwebtoken` 的账户与团队实现，按业务配置访问令牌、刷新轮换和撤销。 [身份与资源授权](../../rust-server-http-middleware/references/authentication-and-authorization.md) · [账户参考实现](../../rust-server-http-middleware/references/account-and-team.md) |

## 常用生态组件

| 场景 | 优先使用 | 需要由应用确定的行为 |
| --- | --- | --- |
| HTTP 路由、状态与输入 | Axum `Router`、`State`、`Path`、`Query`、`Json`、`FromRequestParts`，按现有响应合同实现 `IntoResponse` | 用例、可信身份与资源授权，错误码和客户端兼容。只读请求头的提取器先运行，消费请求体的提取器放最后。 [Axum extractors](https://docs.rs/crate/axum/0.8.9/source/src/docs/extract.md) |
| HTTP 中间件 | `tower-http` 的 `CorsLayer`、请求 ID、`TraceLayer`、`CatchPanicLayer` 和选用的 body limit 或超时层 | 可信 `x-request-id` 边界、允许的 Origin、日志字段及错误合同。Axum `DefaultBodyLimit` 作用于启用该限制的提取器，流式请求要验证字节限制是否覆盖实际读入路径。 [Tower HTTP](https://docs.rs/tower-http/0.7.1/tower_http/) · [Axum body limit](https://docs.rs/axum/0.8.9/axum/extract/struct.DefaultBodyLimit.html) |
| 等待、容量与取消 | Tokio `time`、`Semaphore`、有界 `mpsc`、`JoinSet`。服务中间件按需采用 Tower 的并发上限、缓冲和过载拒绝 | 明确队列和许可的共享范围、关闭顺序、超时后的业务状态。阻塞工作使用有界 `spawn_blocking`，容量应覆盖真正执行到结束的工作。 [Tokio shutdown](https://tokio.rs/tokio/topics/shutdown) · [Tower ServiceBuilder](https://docs.rs/tower/0.5.3/tower/builder/struct.ServiceBuilder.html) |
| 可选协议 | Axum `WebSocketUpgrade` 和 `Sse`，gRPC 使用 Tonic | 授权、连接生命周期、消息合同、重连与持久重放。 [HTTP 协议](http-protocols.md) · [gRPC](../../rust-server-grpc/SKILL.md) |
| 其他基础设施 | Redis `ConnectionManager`、已选消息客户端和 OpenDAL | 用实际存储约束保证业务一致性。由原生驱动处理传输、连接和 SDK 行为。 [基础设施](infrastructure.md) |
| 外部协议 | 已声明且经审查的密码哈希、SMTP 和 Webhook SDK | 保持凭据来源、签名验证和回调状态转换各自可验证。 [Webhook 接收](../../rust-server-http-middleware/references/webhook-ingress.md) |

## 接线验收

- 按生成项目的实际工作区核对直接依赖、默认 feature 和运行时。既有库可用时复用同一个驱动、连接池或客户端。需要跨框架调用时只在边界做数据和错误映射。
- 核对中间件执行顺序和状态共享范围。对接口用装配后的 Router 验证请求、错误和层行为，再通过真实监听覆盖流式响应、停机及实际外部依赖。
- 把库的保证与业务的保证写在各自边界。HTTP 超时只限制本地等待。消息客户端的重投机制、连接池和进程内队列均有自己的持续时间与恢复边界。资金、订单和权限以权威数据和实际业务验收为准。
