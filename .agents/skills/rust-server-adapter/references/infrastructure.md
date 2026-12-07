# Rust Server 基础设施

创建时按成员选择。数据库、缓存、MQ 和对象存储默认关闭，协议可多选且默认关闭，日志默认输出控制台。选项写入 Cargo 的默认 features。服务正常启动时初始化已选客户端，把连接注入 Axum `Extension`。所选外部资源缺少必要配置时启动失败。配置由部署进程的环境变量提供，凭据留在部署系统。

| 表单字段 | 可用选项 | 运行配置 |
| --- | --- | --- |
| `serverDatabase` | `none`、`sqlite`、`postgres`、`mysql`、`mongo` | SQLite 写入当前运行目录 `data/app.sqlite3`。PostgreSQL、MySQL、MongoDB 使用 `BIFANG_DATABASE_URL`。MongoDB 额外使用 `BIFANG_MONGODB_DATABASE`。 |
| `serverCache` | `none`、`memory`、`redis` | 内存缓存有容量和 TTL 上限。Redis 使用 `BIFANG_REDIS_URL`，可设 `BIFANG_REDIS_KEY_PREFIX`。 |
| `serverMq` | `none`、`rabbitmq`、`kafka`、`nats`、`rocketmq` | 见下方 MQ 配置。 |
| `serverStorage` | `none`、`s3`、`aliyun`、`cos` | 使用 `BIFANG_STORAGE_ENDPOINT`、`BIFANG_STORAGE_BUCKET`、`BIFANG_STORAGE_ACCESS_KEY_ID`、`BIFANG_STORAGE_ACCESS_KEY_SECRET`。临时凭据加 `BIFANG_STORAGE_SECURITY_TOKEN`。S3 可设 `BIFANG_STORAGE_REGION`，默认 `us-east-1`。 |
| `serverProtocols` | `graphql`、`websocket`、`sse`、`grpc` | gRPC 使用独立监听地址 `BIFANG_GRPC_LISTEN_ADDR`，默认 `127.0.0.1:50051`，提供标准 `grpc.health.v1.Health/Watch` 服务端流。业务 gRPC 服务、鉴权及 TLS 按项目部署接入。 |
| `serverLog` | `console`、`file`、`both` | 文件按天轮转，目录由 `BIFANG_LOG_DIR` 指定，默认 `logs/`。服务监听地址始终写入标准错误，供启动工具读取。`BIFANG_LOG_FORMAT=text\|json`，`RUST_LOG` 控制级别。 |

## 数据库、缓存与对象存储

- 关系型数据库使用 SeaORM 和同版本迁移入口。SQLite 在 `src/sqlite/migration.rs` 登记迁移，PostgreSQL 和 MySQL 在 `src/sql_database.rs` 登记。已有数据库按实际迁移流程和目标方言验收。
- MongoDB 使用官方 Rust 驱动。通过 Axum `Extension<mongodb::Database>` 取得连接，并用 `ScopedDocuments` 将写入绑定到已验证租户。更新和删除核对文档版本。实际索引和事务部署按项目验证。
- 从 `Extension<Arc<cache::Cache>>` 取缓存。内存与 Redis 提供 `get/set/delete`，写入显式给定 TTL。Redis 为外部缓存，生产使用受保护的连接及独立键前缀。
- 从 `Extension<object_storage::ObjectStorage>` 取对象存储。OpenDAL 为 S3 兼容、阿里云 OSS 和腾讯云 COS 创建独立客户端，提供按授权域隔离的 `put/get/delete`。单对象读写上限为 16 MiB。S3 支持本机兼容服务，阿里云 OSS 和腾讯云 COS 要求 HTTPS。HTTP 上传、下载及权限检查由业务实现。

## 消息队列

从 `Extension<message_queue::MessageQueue>` 取客户端。四种驱动都要求 `BIFANG_MQ_ADDRESS` 和 `BIFANG_MQ_TOPIC`。RabbitMQ 的 topic 填已配置的队列名，地址使用 AMQP(S) URL。Kafka、NATS 和 RocketMQ 同时设置 `BIFANG_MQ_GROUP`。NATS JetStream 还需 `BIFANG_MQ_STREAM`，RocketMQ 4.x 还需 `BIFANG_MQ_PRODUCER_GROUP`，地址为 NameServer。Kafka 和 RocketMQ 可通过 `BIFANG_MQ_TLS=true` 启用 TLS，并按部署配置使用 `BIFANG_MQ_USERNAME`、`BIFANG_MQ_PASSWORD`。Kafka 客户端的本机构建需要 C/C++ 工具链、CMake 和 vendored OpenSSL 构建所需工具。RocketMQ 使用 Remoting 协议，兼容 4.x 路由响应。

业务负责启动和停止消费任务。消息按发布的 ID 去重，在业务事务成功后返回成功交给驱动确认。为真实队列或主题配置重试、死信和权限，并对发布、消费、失败重投及关闭链路做部署验收。通常应用只编译一种 MQ 或存储驱动。如果项目手动编译多种驱动，分别用 `BIFANG_MQ_PROVIDER`、`BIFANG_STORAGE_PROVIDER` 指定本次启动的提供者。

## HTTP 与发布验证

HTTP 模板默认监听 `BIFANG_LISTEN_ADDR`（默认 `127.0.0.1:8080`），返回服务生成的 `x-request-id`，记录路由模板、方法、状态与时长，提供统一 404、405 和 panic 响应。可通过 `BIFANG_CORS_ORIGINS` 配置逗号分隔的显式 Origin（支持 `http`/`https`/`chrome-extension`/`moz-extension`；开发态 debug 构建未显式配置时自动放行同批端侧开发地址），通过 `BIFANG_RATE_LIMIT_PER_SECOND` 配置单实例每秒请求上限。健康探针和 CORS 预检免计数。未配置时限流关闭。

发行 ZIP 验收在随机回环端口启动归档副本（依赖外部基础设施时通过 `BIFANG_PACKAGE_SMOKE=1` 仅挂载健康探针），检查两个探针和 Cargo 版本。外部数据库、MQ、云存储、gRPC 代理和生产凭据另在部署环境验证。
