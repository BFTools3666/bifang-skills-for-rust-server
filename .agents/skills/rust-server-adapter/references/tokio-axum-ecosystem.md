# Rust Server 技术标准

这些选型用于新建 Rust Server 和新增对应能力，均取自使用量大、社区活跃的生态事实标准。维护既有服务时，沿用项目已确认的运行时、生成器、数据库和接口合同。依赖版本与通用 Rust 规则统一核对，依据实际 `Cargo.toml`、Cargo feature、工具链和部署约束判断能用的功能。 [Rust 通用技术标准](https://github.com/BFTools3666/bifang-skills-for-rust/blob/main/.agents/skills/bifang-rust-dependency-review/references/technology-standards.md)

| 层级 | Harness 的技术选型 |
| --- | --- |
| 异步运行与 HTTP | Tokio 负责调度和异步 I/O，Axum 负责路由、状态和提取器，Tower 与 `tower-http` 装配 HTTP 中间件。新服务模板已接入。 |
| REST 文档 | OpenAPI 3.1 由 `utoipa` 生成：处理函数标注 `#[utoipa::path]`，请求与响应类型派生 `ToSchema`，再用 `utoipa-axum` 的 `OpenApiRouter::routes(routes!(...))` 同时注册路由和合同，`/openapi.json` 输出合并后的文档。`/docs` 由 Scalar 官方的 `scalar_api_reference` 随服务提供页面和脚本。`utoipa-scalar` 从外部 CDN 加载前端，模板不使用。 [HTTP 协议与文档验收](http-protocols.md#scalar-和-openapi) · [utoipa-axum](https://docs.rs/utoipa-axum/latest/utoipa_axum/) |
| GraphQL | `async-graphql` 与 `async-graphql-axum` 接入 Axum。模板默认在 `POST /graphql` 启用查询，Subscription 按需开启。 [GraphQL 查询和订阅](../../rust-server-graphql/SKILL.md) |
| 关系型数据库 | 默认启用 SQLite。SQLite、PostgreSQL 与 MySQL 统一用 SeaORM Entity 模式和 `sea-orm-migration`。写入用 `ActiveModel` 或带条件的实体更新。所有查询用 SeaQuery，通过实体查询或 `sea_orm::sea_query` 构造。只有复杂查询难以表达或实测存在性能瓶颈时才考虑直接使用 SQLx，记录原因并保持参数绑定、事务和权限范围。 [关系型持久化](../../rust-server-persistence/SKILL.md) |
| TLS | 服务内的入站和出站 TLS 统一用 Rustls。PostgreSQL、MySQL 的 SeaORM 与迁移库启用 `runtime-tokio-rustls`，本地 SQLite 只需 `runtime-tokio`。按实际连接配置验证加密和对端身份。 |
| 配置 | 启动时用 `config` 一次性读取 `BIFANG_*` 环境变量，反序列化为 `settings::Settings`，再把它显式传给日志、HTTP 基线和各基础设施组件。组件只校验自己使用的字段。新增配置时在 `Settings` 加字段，同步 `server.env.example`。 [运行配置](runtime-configuration.md) |
| 错误处理 | 调用方需要按类型分支的组件错误用 `thiserror` 定义枚举，例如模板的 `CacheError`。`main`、启动装配和只需上报的错误用 `anyhow`。HTTP 边界为领域错误实现 `IntoResponse`，统一经 `rest::problem` 输出 RFC 9457 Problem Details 和稳定错误码。 [thiserror](https://docs.rs/thiserror/latest/thiserror/) · [anyhow](https://docs.rs/anyhow/latest/anyhow/) |
| 请求校验 | 请求体和查询参数类型派生 `validator::Validate`，在处理函数进入业务逻辑前调用 `validate()`，失败映射为 `422` Problem Details 并返回字段级错误码。跨字段和依赖数据库的规则放在领域层。 [validator](https://docs.rs/validator/latest/validator/) |
| 业务时间 | 需要时间戳、日历或时区计算时按需采用 Jiff，保留既有存储与序列化格式。耗时用单调时钟 `std::time::Instant`，异步超时用 `tokio::time`。 [Jiff](https://docs.rs/jiff/latest/jiff/) |
| 标识符 | 新表主键和需要按时间排序的 ID 用 `uuid` v7，请求 ID 等与时间无关的随机标识用 v4。 [uuid](https://docs.rs/uuid/latest/uuid/) |
| 认证令牌 | 有用户身份需求时沿用项目采用的身份提供方和令牌合同。自建 JWT 会话可参考采用 `jsonwebtoken` 的账户与团队实现，按业务配置访问令牌、刷新轮换和撤销。 [身份与资源授权](../../rust-server-http-middleware/references/authentication-and-authorization.md) · [账户参考实现](../../rust-server-http-middleware/references/account-and-team.md) |

## 常用生态组件

| 场景 | 优先使用 | 需要由应用确定的行为 |
| --- | --- | --- |
| HTTP 路由、状态与输入 | Axum `Router`、`State`、`Path`、`Query`、`Json`、`FromRequestParts`，按现有响应合同实现 `IntoResponse` | 用例、可信身份与资源授权，错误码和客户端兼容。只读请求头的提取器先运行，消费请求体的提取器放最后。 [Axum extractors](https://docs.rs/crate/axum/0.8.9/source/src/docs/extract.md) |
| HTTP 中间件 | `tower-http` 的 `CorsLayer`、请求 ID、`TraceLayer`、`CatchPanicLayer` 和选用的 body limit 或超时层 | 可信 `x-request-id` 边界、允许的 Origin、日志字段及错误合同。Axum `DefaultBodyLimit` 作用于启用该限制的提取器，流式请求要验证字节限制是否覆盖实际读入路径。 [Tower HTTP](https://docs.rs/tower-http/0.7.1/tower_http/) · [Axum body limit](https://docs.rs/axum/0.8.9/axum/extract/struct.DefaultBodyLimit.html) |
| 等待、容量与取消 | Tokio `time`、`Semaphore`、有界 `mpsc`、`JoinSet`。服务中间件按需采用 Tower 的并发上限、缓冲和过载拒绝 | 明确队列和许可的共享范围、关闭顺序、超时后的业务状态。阻塞工作使用有界 `spawn_blocking`，容量应覆盖真正执行到结束的工作。 [Tokio shutdown](https://tokio.rs/tokio/topics/shutdown) · [Tower ServiceBuilder](https://docs.rs/tower/0.5.3/tower/builder/struct.ServiceBuilder.html) |
| 可选协议 | Axum `WebSocketUpgrade` 和 `Sse`，gRPC 使用 Tonic | 授权、连接生命周期、消息合同、重连与持久重放。 [HTTP 协议](http-protocols.md) · [gRPC](../../rust-server-grpc/SKILL.md) |
| 其他基础设施 | Redis `ConnectionManager`、已选消息客户端和 OpenDAL。进程内缓存需要高并发、容量权重或同键加载合并时用 `moka` | 用实际存储约束保证业务一致性。由原生驱动处理传输、连接和 SDK 行为。 [基础设施](infrastructure.md) |
| 出站 HTTP | `reqwest` 异步客户端，关闭默认特性并启用 `rustls`。服务内复用同一个 `Client`，为每次请求设置超时 | 重试与幂等、上游错误到本服务错误码的映射、凭据来源。测试用 `wiremock` 模拟上游。 [reqwest](https://docs.rs/reqwest/latest/reqwest/) |
| 指标与链路 | 日志和跨度用 `tracing`。指标用 `metrics` 宏记录，经 `metrics-exporter-prometheus` 暴露。需要 OTLP 导出时成组使用 `opentelemetry`、`opentelemetry_sdk`、`opentelemetry-otlp` 和版本匹配的 `tracing-opentelemetry` | 指标名称与标签基数、采集端点的访问控制、导出失败时的丢弃预算。 [遥测导出](../../rust-server-logging/references/telemetry-export.md) |
| 测试 | 路由用 `tower::ServiceExt::oneshot` 调用装配后的 Router。结构化响应用 `insta` 快照，真实数据库或中间件用 `testcontainers` | 覆盖错误合同、权限与租户边界，以及外部依赖失败。 [Rust Server 测试](../../rust-server-test/SKILL.md) |
| 外部协议 | 已声明且经审查的密码哈希、SMTP 和 Webhook SDK | 保持凭据来源、签名验证和回调状态转换各自可验证。 [Webhook 接收](../../rust-server-http-middleware/references/webhook-ingress.md) |

## 接线验收

- 出站 HTTP 客户端按 [HEAD 与 GET 对照表](head-content-length.md)验证长度探测，覆盖已知、零和未知三种结果。
- 按生成项目的实际工作区核对直接依赖、默认 feature 和运行时。既有库可用时复用同一个驱动、连接池或客户端。需要跨框架调用时只在边界做数据和错误映射。
- 核对中间件执行顺序和状态共享范围。对接口用装配后的 Router 验证请求、错误和层行为，再通过真实监听覆盖流式响应、停机及实际外部依赖。
- 把库的保证与业务的保证写在各自边界。HTTP 超时只限制本地等待。消息客户端的重投机制、连接池和进程内队列均有自己的持续时间与恢复边界。资金、订单和权限以权威数据和实际业务验收为准。
