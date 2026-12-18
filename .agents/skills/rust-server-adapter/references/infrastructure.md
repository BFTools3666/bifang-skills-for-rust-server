# Rust Server 基础设施

创建时默认使用 SQLite、GraphQL 查询、进程内缓存、本地对象存储，以及控制台和按日轮转的文件日志。推送协议可多选。打开高级配置后，可以分别启用 gRPC 和一种消息队列。服务启动时初始化已选客户端，并通过 Axum `Extension` 共享给处理函数。外部资源缺少必要配置时启动失败。

创建表单可补充 Redis、gRPC 和消息队列的非敏感参数。创建后查看 `server/server.env.example`，按样例为服务进程设置环境变量。Redis 和 MQ 地址只在不含凭据时填写，账号、令牌、密钥和含凭据的连接地址直接由部署系统注入。

| 表单字段 | 可用选项 | 运行配置 |
| --- | --- | --- |
| `serverDatabase` | SQLite（默认）、PostgreSQL、MySQL、MongoDB、暂不启用 | SQLite 写入运行目录的 `data/app.sqlite3`。外部数据库使用 `BIFANG_DATABASE_URL`，MongoDB 另需 `BIFANG_MONGODB_DATABASE`。 |
| `serverProtocols` | WebSocket、SSE、GraphQL Subscription（可多选） | GraphQL 查询使用 `POST /graphql`。三个推送入口分别是 `/ws`、`/sse` 和 `/graphql/ws`。 |
| `serverCache` | `memory`（默认）、`redis` | Redis 使用 `BIFANG_REDIS_URL`，可设置 `BIFANG_REDIS_KEY_PREFIX`。 |
| `serverStorage` | `local`（默认）、`s3`、`aliyun`、`cos` | 本地目录由 `BIFANG_STORAGE_LOCAL_DIR` 指定，默认 `data/storage`。云存储配置见下文。 |
| `serverAdvanced` | 关闭（默认）、开启 | 开启后询问 gRPC 和消息队列。 |
| `serverGrpc` | 关闭（默认）、开启 | 使用独立监听地址 `BIFANG_GRPC_LISTEN_ADDR`，默认 `127.0.0.1:50051`。提供标准 `grpc.health.v1.Health/Watch`，业务服务、鉴权和 TLS 按部署接入。 |
| `serverMq` | 关闭（默认）、RabbitMQ、Kafka、NATS JetStream、RocketMQ 4.x | 见下方消息队列配置。 |

日志默认写入控制台和按日轮转的文件。`BIFANG_LOG_DIR` 默认为 `logs/`，`BIFANG_LOG_FORMAT` 可设为 `text` 或 `json`，`RUST_LOG` 控制级别。服务监听地址写入标准错误。

服务内的 TLS 统一使用 Rustls，覆盖入站和出站连接。部署时核对每个远端的加密要求、信任根和主机名。TLS 握手或认证失败时停止连接。

## 数据库、缓存与对象存储

- 关系型数据库使用 SeaORM Entity 和同版本迁移入口，查询使用 SeaQuery（`sea_orm::sea_query`）。仅当复杂查询难以表达或实测有性能瓶颈时才考虑直接使用 SQLx，并记录理由。SQLite 在 `src/sqlite/migration.rs` 登记迁移，PostgreSQL 和 MySQL 在 `src/sql_database.rs` 登记。已有数据库按实际迁移流程和目标方言验收。
- MongoDB 使用官方 Rust 驱动。通过 Axum `Extension<mongodb::Database>` 取得连接，并用 `ScopedDocuments` 将写入绑定到已验证租户。更新和删除核对文档版本。实际索引和事务部署按项目验证。
- 从 `Extension<Arc<cache::Cache>>` 取缓存。内存与 Redis 提供 `get/set/delete`，写入显式给定 TTL。Redis 为外部缓存，生产使用受保护的连接及独立键前缀。
- 从 `Extension<object_storage::ObjectStorage>` 取对象存储。本地和云端都提供按授权域隔离的 `put/get/delete`，单对象读写上限为 16 MiB。服务自动建立本地存储目录，运行进程应有独占写入权限。HTTP 上传、下载及权限检查由业务实现。
- 云端由 OpenDAL 创建客户端。S3 兼容存储（含 MinIO）、阿里云 OSS 和腾讯云 COS 都需要 `BIFANG_STORAGE_ENDPOINT`、`BIFANG_STORAGE_BUCKET`、`BIFANG_STORAGE_ACCESS_KEY_ID` 和 `BIFANG_STORAGE_ACCESS_KEY_SECRET`。临时凭据还需 `BIFANG_STORAGE_SECURITY_TOKEN`。S3 可设置 `BIFANG_STORAGE_REGION`（默认 `us-east-1`），OSS 和 COS 使用 HTTPS 端点。

使用 POSIX Shell 本机开发时，在服务包的 `server/` 目录准备配置副本。

```sh
cp -n server.env.example .env.local
```

检查 `.env.local`，补齐所选服务需要的变量，再启动进程。部署系统可直接设置同名环境变量。

```sh
(
  set -a
  . ./.env.local
  exec cargo run
)
```

## 消息队列

从 `Extension<message_queue::MessageQueue>` 取客户端。四种驱动都要求 `BIFANG_MQ_ADDRESS` 和 `BIFANG_MQ_TOPIC`。

| 服务 | 地址和投递目标 | 其他配置 |
| --- | --- | --- |
| RabbitMQ | AMQP(S) URL、已有队列名 | 认证按部署系统注入连接地址。 |
| Kafka | Broker 地址、Topic | 设置 `BIFANG_MQ_GROUP`。使用账号认证时同时设置 `BIFANG_MQ_TLS=true`、`BIFANG_MQ_USERNAME` 和 `BIFANG_MQ_PASSWORD`。`krafka` 使用 Rustls 和系统信任根。旧服务切换前核对幂等生产权限、按键分区和消费位点。私有 CA 可通过进程的 `SSL_CERT_FILE` 指定 PEM 信任包，该设置会影响进程内其他读取此变量的客户端。 |
| NATS JetStream | NATS 地址、Subject | `BIFANG_MQ_STREAM` 对应已有 Stream，`BIFANG_MQ_GROUP` 对应使用显式确认、按该 Subject 过滤的 durable pull consumer。 |
| RocketMQ 4.x | NameServer 地址、Topic | 设置 `BIFANG_MQ_GROUP` 和 `BIFANG_MQ_PRODUCER_GROUP`。可设置 `BIFANG_MQ_TLS=true`，使用 ACL 时由部署系统同时注入 `BIFANG_MQ_USERNAME` 和 `BIFANG_MQ_PASSWORD`。使用 Remoting 协议。 |

业务负责启动和停止消费任务。消息按发布的 ID 去重，在业务事务成功后返回成功交给驱动确认。为真实队列或主题配置重试、死信和权限，并对发布、消费、失败重投及关闭链路做部署验收。通常应用只编译一种 MQ 或存储驱动。如果项目手动编译多种驱动，分别用 `BIFANG_MQ_PROVIDER`、`BIFANG_STORAGE_PROVIDER` 指定本次启动的提供者。

## HTTP 与发布验证

HTTP 模板默认监听 `BIFANG_LISTEN_ADDR`（默认 `127.0.0.1:8080`），返回服务生成的 `x-request-id`，记录路由模板、方法、状态与时长，提供统一 404、405 和 panic 响应。可通过 `BIFANG_CORS_ORIGINS` 配置逗号分隔的显式 Origin（支持 `http`/`https`/`chrome-extension`/`moz-extension`；开发态 debug 构建未显式配置时自动放行同批端侧开发地址），通过 `BIFANG_RATE_LIMIT_PER_SECOND` 配置单实例每秒请求上限。健康探针和 CORS 预检免计数。未配置时限流关闭。

发行 ZIP 验收在随机回环端口启动归档副本（依赖外部基础设施时通过 `BIFANG_PACKAGE_SMOKE=1` 仅挂载健康探针），检查两个探针和 Cargo 版本。外部数据库、MQ、云存储、gRPC 代理和生产凭据另在部署环境验证。
