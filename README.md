# bifang-skills-for-rust-server

毕方 Harness 的 Rust HTTP 服务能力包。服务模板使用 [Axum](https://docs.rs/axum/latest/axum/) 和 [Tokio](https://tokio.rs/)，默认监听 `127.0.0.1:8080`，提供 `/healthz` 和 `/api/v1/system/health-check`。API 文档界面使用 Scalar，打开 `/docs` 可查看和试用接口，`/openapi.json` 提供 OpenAPI 合同。Scalar 的前端脚本随服务二进制提供。

创建服务时需要 Cargo 和支持 Rust 2024 的 `rustfmt`。生成器按所选功能裁剪模块后会格式化源码，生成后可在工作区根运行 `cargo fmt --all --check` 复核。

实现优先复用已声明的 Tokio、Axum、Tower 和原生驱动，业务层定义授权、事务和恢复语义。 [生态组件与接线验收](.agents/skills/rust-server-adapter/references/tokio-axum-ecosystem.md)

| 能力 | 用途 |
| --- | --- |
| [`rust-server.adapter`](.agents/skills/rust-server-adapter/SKILL.md) | 创建 Cargo 服务、识别已有适配项目、接线开发与版本入口 |
| [`rust-server.test`](.agents/skills/rust-server-test/SKILL.md) | 验证 API、业务契约及前后端联调 |
| [`rust-server.graphql`](.agents/skills/rust-server-graphql/SKILL.md) | 扩展 GraphQL 查询和可选订阅，维护与 REST 的边界 |
| [`rust-server.persistence`](.agents/skills/rust-server-persistence/SKILL.md) | 用 SeaORM Entity 接入 SQLite、PostgreSQL 和 MySQL，使用 SeaQuery 构造查询，维护事务和迁移 |
| [`rust-server.mongodb`](.agents/skills/rust-server-mongodb/SKILL.md) | 配置原生驱动、租户范围和版本化文档操作 |
| [`rust-server.cache`](.agents/skills/rust-server-cache/SKILL.md) | 接线内存或 Redis 缓存，定义键空间、TTL 和失效策略 |
| [`rust-server.message-queue`](.agents/skills/rust-server-message-queue/SKILL.md) | 接入四种 Broker，实施发布、消费、业务确认和停机 |
| [`rust-server.object-storage`](.agents/skills/rust-server-object-storage/SKILL.md) | 接入本地或云端对象存储，实施按范围读写删除 |
| [`rust-server.grpc`](.agents/skills/rust-server-grpc/SKILL.md) | 接线 Tonic 健康流和实际业务 gRPC 服务 |
| [`rust-server.logging`](.agents/skills/rust-server-logging/SKILL.md) | 接线控制台与轮转文件输出，校验结构化日志与敏感字段 |
| [`rust-server.http-middleware`](.agents/skills/rust-server-http-middleware/SKILL.md) | 维护请求 ID、CORS、限流及统一 HTTP 错误响应 |
| [`rust-server.file-operations`](.agents/skills/rust-server-file-operations/SKILL.md) | 处理上传、导入和导出 |
| [`rust-server.external-command`](.agents/skills/rust-server-external-command/SKILL.md) | 管理服务端子进程、取消及回收 |
| [`rust-server.email-verification`](.agents/skills/rust-server-email-verification/SKILL.md) | 接线邮箱验证码与投递验证 |
| [`rust-server.local-build`](.agents/skills/rust-server-build-local/SKILL.md) | 从当前工作树构建本机开发制品 |
| [`rust-server.package`](.agents/skills/rust-server-package/SKILL.md) | 从选定源码构建并验收本机发布包 |

维护业务接口时，从 [业务场景与验收](.agents/skills/rust-server-adapter/references/business-scenarios.md) 查找单体和微服务规则。场景覆盖接口兼容、幂等写入、授权、可靠投递、数据恢复、第三方回调和文件工作流。适配器安装场景入口和已启用 Skill 的参考，任务加载还可读取同一能力包里按需使用的知识。

自建账户时，按下游合同装配 [Axum + SQLite 账户与团队参考实现](.agents/skills/rust-server-http-middleware/references/account-and-team.md)。实现覆盖邮箱验证码、JWT 会话和团队 RBAC，由中性服务生成后的业务实施选用。

规划、开发和验证时，Agent 按当前业务调用 Harness 的 `load --task`，例如「单体服务生成日报」或「微服务独立部署，库存预留需要补偿」。新增场景时在所属 Skill 的 `references/task-guides.json` 登记 `file` 和用户会使用的 `triggers`，再验证业务描述命中及下游链接。任务加载读取知识，部署和运行能力按项目的实际方案启用。

## 在 Harness 中使用

将本仓库、[Rust 通用能力包](https://github.com/BFTools3666/bifang-skills-for-rust) 和其他 Harness 能力包放在 [bifang-harness](https://github.com/BFTools3666/bifang-harness) 的同级目录。从 Harness 检出目录执行以下命令即可发现能力和查看创建表单。

```sh
node scripts/harness.mjs discover --packs-dir .. --pack rust-server
node scripts/harness.mjs load --packs-dir .. --select rust-server.adapter
node scripts/harness.mjs discover --packs-dir .. --pack rust-server --query RocketMQ
node scripts/harness.mjs form create --packs-dir .. --workspace-members --phase details --select rust-server.adapter
```

Rust Server 适配器会将关系型持久化和七项基础设施 Skill 纳入项目能力地图。各运行功能仍由创建表单启用。

创建 Workspace 成员时，服务 crate 位于 `<项目 ID>_server/server/`。按表单确认项目后，使用 Workspace 的开发入口，或在服务 crate 目录执行 `cargo run`。同一目录下可用 `cargo test` 运行服务测试。锁文件遵循共用 `rust.dependency-review` 策略（默认忽略 `Cargo.lock`，仅在显式跟踪锁文件时使用 `--locked`）。

### 创建服务

创建时依次选择数据库、推送协议、缓存、对象存储和是否开启高级配置，每轮确认一项。数据库可选 SQLite、PostgreSQL、MySQL、MongoDB 或关闭，对象存储可选本地目录、S3 兼容存储、阿里云 OSS 或腾讯云 COS。选择 Redis 后确认无凭据的连接地址和键前缀。默认启用 SQLite、GraphQL 查询、进程内缓存、本地对象存储和控制台加轮转文件日志。WebSocket、SSE 和 GraphQL Subscription 可多选。启用高级配置后可以选择 gRPC 和消息队列。消息队列支持 RabbitMQ、Kafka、NATS JetStream 和 RocketMQ 4.x，按所选驱动确认连接地址、主题及适用的消费组、流、生产者组或 TLS 设置。所选项通过 `adapterOptions["rust-server"]` 传递，非敏感配置写入 `server/server.env.example`，凭据由运行环境提供。React Web 接入同一 Workspace 时使用通用 HTTP 客户端及 Vite 开发代理。

完成 Logo 选择和汇总后，在创建请求中填写 `"adapterPlatforms": {"rust-server": ["server"]}`。以下命令预览实际路径，确认后沿用参数并加 `--apply`。追加到已有 Workspace 时使用 `form add` 和 `add --workspace-members`。

```sh
node scripts/harness.mjs create --workspace-members --root /path/to/billing-api \
  --request /path/to/billing_api.json --select rust-server.adapter --packs-dir ..
```

请求的 `projectId` 为 `billing_api` 时，从 Workspace 根运行 `pnpm run dev billing_api_server server` 启动，用 `pnpm run test billing_api_server` 执行测试。服务需要 Rust 1.100.0 或更新版本，可用 `BIFANG_LISTEN_ADDR` 覆盖监听地址。

[基础设施与配置](.agents/skills/rust-server-adapter/references/infrastructure.md)

| 选项 | 默认入口 | 可验证的行为 |
| --- | --- | --- |
| GraphQL 查询 | `POST /graphql` | 发送 JSON 查询 `{ health { status version } }`，返回服务状态和版本 |
| WebSocket | `GET /ws` | 升级连接后发送文本 `ping`，收到文本 `pong` |
| SSE | `GET /sse` | 连接时发送一条 `health` 事件，之后每 5 秒发送一次 |
| GraphQL Subscription | `GET /graphql/ws` | 用 `graphql-transport-ws` 订阅 `subscription { health { status version } }` |
| gRPC | `127.0.0.1:50051` | 通过 `BIFANG_GRPC_LISTEN_ADDR` 配置监听，提供 `grpc.health.v1.Health/Watch` 健康流 |

```sh
curl -fsS http://127.0.0.1:8080/healthz
curl -fsS http://127.0.0.1:8080/api/v1/system/health-check
```

要构建当前工作树的本机二进制，选择 `rust-server.local-build`，再通过 Harness `build --local rust-server.local-build --packs-dir ..` 预览并按摘要执行。正式制品使用 `rust-server.package` 和打包表单，从确认的发布标签或提交构建。

## 本地 Docker 联调

两份独立脚本随 Rust Server 的缓存和对象存储 Skill 安装。可各自复制到开发目录，只依赖 Node.js 和本机 Docker Compose。创建项目时不会启动容器，首次构建需要联网。已有项目用 Harness 升级受管层后可获得新脚本。

| 使用场景 | 复制脚本后在开发目录执行 |
| --- | --- |
| [本地 Redis、TLS 和库号](.agents/skills/rust-server-cache/references/local-redis.md) | `node setup-local-redis.mjs myapp-dev 16379 0` |
| [本地阿里云 OSS 模拟器](.agents/skills/rust-server-object-storage/references/local-oss.md) | `node setup-local-oss.mjs myapp-dev 19444` |

能力包维护者可以运行 `node --test test/local-infrastructure.test.mjs` 检查参数和本机边界。设置 `BIFANG_TEST_LOCAL_DOCKER=1` 后同一命令还会用随机名称和空闲端口创建、重启并清理两个测试实例。

## 来源

能力划分与 Harness 接线参考 [Go Server Skills](https://github.com/BFTools3666/bifang-skills-for-go-server/tree/330e5f11c4f796241a8a629bf24147925bfe602a)。[pack.json](pack.json) 登记本包的能力、依赖和 hook。
