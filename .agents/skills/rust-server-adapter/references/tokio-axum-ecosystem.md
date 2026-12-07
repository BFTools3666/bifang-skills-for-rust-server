# Rust Server 的 Tokio、Axum 与 Tower 生态

从服务成员实际的 `Cargo.toml`、Cargo feature、工具链和部署约束出发。通用运行机制优先使用 Rust 标准库和项目已声明的生态组件。需求无法由现有组件满足时，先写明缺少的语义，再按项目依赖规则选型。业务用例负责权限、数据归属、状态流转、幂等及可见结果。

| 场景 | 优先使用 | 需要由应用确定的行为 |
| --- | --- | --- |
| HTTP 路由、状态与输入 | Axum `Router`、`State`、`Path`、`Query`、`Json`、`FromRequestParts`，按现有响应合同实现 `IntoResponse` | 用例、可信身份与资源授权，错误码和客户端兼容。只读请求头的提取器先运行，消费请求体的提取器放最后。 [Axum extractors](https://docs.rs/crate/axum/0.8.9/source/src/docs/extract.md) |
| HTTP 中间件 | `tower-http` 的 `CorsLayer`、请求 ID、`TraceLayer`、`CatchPanicLayer` 和选用的 body limit 或超时层 | 可信 `x-request-id` 边界、允许的 Origin、日志字段及错误合同。Axum `DefaultBodyLimit` 作用于启用该限制的提取器，流式请求要验证字节限制是否覆盖实际读入路径。 [Tower HTTP](https://docs.rs/tower-http/0.7.1/tower_http/) · [Axum body limit](https://docs.rs/axum/0.8.9/axum/extract/struct.DefaultBodyLimit.html) |
| 等待、容量与取消 | Tokio `time`、`Semaphore`、有界 `mpsc`、`JoinSet`。服务中间件按需采用 Tower 的并发上限、缓冲和过载拒绝 | 明确队列和许可的共享范围、关闭顺序、超时后的业务状态。阻塞工作使用有界 `spawn_blocking`，容量应覆盖真正执行到结束的工作。 [Tokio shutdown](https://tokio.rs/tokio/topics/shutdown) · [Tower ServiceBuilder](https://docs.rs/tower/0.5.3/tower/builder/struct.ServiceBuilder.html) |
| 协议 | Axum `WebSocketUpgrade` 和 `Sse`，GraphQL 使用 `async-graphql` 与 `async-graphql-axum`，gRPC 使用 Tonic | 授权、连接生命周期、消息合同、重连与持久重放。 [HTTP 协议](http-protocols.md) · [gRPC](../../rust-server-grpc/SKILL.md) |
| 数据和基础设施 | SeaORM、SQLx 或项目既有驱动的连接池与事务，Redis `ConnectionManager`、已选消息客户端和 OpenDAL | 用数据库或实际存储约束保证业务一致性。由原生驱动处理传输、连接和 SDK 行为。 [持久化](../../rust-server-persistence/SKILL.md) · [基础设施](infrastructure.md) |
| 认证与外部协议 | 使用项目已采用的身份提供方或经审查的认证、密码哈希、SMTP 和 Webhook SDK | 保持凭据来源、签名验证、会话撤销、资源授权和回调状态转换各自可验证。 [身份与资源授权](../../rust-server-http-middleware/references/authentication-and-authorization.md) · [Webhook 接收](../../rust-server-http-middleware/references/webhook-ingress.md) |

## 接线验收

- 按生成项目的实际工作区核对直接依赖、默认 feature 和运行时。既有库可用时复用同一个驱动、连接池或客户端。需要跨框架调用时只在边界做数据和错误映射。
- 核对中间件执行顺序和状态共享范围。对接口用装配后的 Router 验证请求、错误和层行为，再通过真实监听覆盖流式响应、停机及实际外部依赖。
- 把库的保证与业务的保证写在各自边界。HTTP 超时只限制本地等待。消息客户端的重投机制、连接池和进程内队列均有自己的持续时间与恢复边界。资金、订单和权限以权威数据和实际业务验收为准。
