# Rust Server · SQLite

在本目录运行 `cargo run`。服务连接 `data/app.sqlite3`，并在处理 HTTP 请求前应用已注册的 SeaORM 迁移。重启时沿用同一服务运行目录即可打开同一数据库。

默认监听 `127.0.0.1:8080`。用 `BIFANG_LISTEN_ADDR` 指定地址，设为 `127.0.0.1:0` 时从启动日志读取实际端口。`GET /healthz` 和 `GET /api/v1/system/health-check` 返回状态和 Cargo 包版本。

访问 `/docs` 打开 Scalar API 文档，`/openapi.json` 提供由 `utoipa` 生成的 OpenAPI 合同。新增 REST 接口时用 `#[utoipa::path]` 标注处理函数，请求和响应类型派生 `ToSchema`，再通过 `OpenApiRouter::routes(routes!(...))` 注册，路由和合同同步更新。

启动时 `Settings::from_env()` 用 `config` 一次性读取全部 `BIFANG_*` 环境变量，再显式传给各组件。

请求语言先读 `X-Lang`（`zh`、`en` 或 `zh-CN` 等写法），再按权重读 `Accept-Language`，都不支持时用 `zh-CN`。响应带 `Content-Language` 和 `Vary`，handler 可用 `Extension<http_baseline::Locale>` 取得本次语言。服务为每个请求生成 `X-Request-Id`，所有响应带 `X-Content-Type-Options: nosniff`。响应遵循 HTTP 语义，由 `src/rest.rs` 统一构造：成功直接返回资源（`ok`），创建返回 `201` 与可选 `Location`（`created`），无内容返回 `204`（`no_content`）。列表二选一：页码分页 `?page=1&pageSize=20` 返回 `{items,page,pageSize,totalSize,totalPages}`，游标分页 `?pageSize=20&pageToken=…` 返回 `{items,pageSize,nextPageToken?}`，两者都带 RFC 8288 `Link` 头；`pageSize` 缺省 20、上限 100，排序用 AIP-132 `orderBy` 并只接受白名单列，游标用 `encode_page_token`/`decode_page_token` 生成不透明令牌。错误统一为 RFC 9457 `application/problem+json`：`{type,title,status,detail,instance,code,requestId}`，`code` 用 `.` 分隔层级，段内多词用 camelCase（如 `auth.token.expired`、`route.notFound`）；`detail` 缺省或等于 `code` 时按 `src/locales/` 的词条翻译，新增错误码时在两个语言文件里同时补上。用旧合同生成的服务按 [接口合同迁移记录](https://github.com/BFTools3666/bifang-skills-for-react/blob/main/.agents/skills/web-review-api-contract/references/contract-migrations.md) 迁移。`401` 自动带 `WWW-Authenticate: Bearer`，限流 `429` 带 `Retry-After`。受保护接口使用 `Authorization: Bearer <accessToken>`。启用 GraphQL 时错误项的 `extensions` 携带 `requestId`；列表用 `rest::OffsetPageInfo` 组成 `XxxPage { items, pageInfo }`，游标列表用 async-graphql 的 Relay `connection`。

项目默认提供 REST 接口和 `POST /graphql` 查询。启用推送后可用 `/ws`（WebSocket）、`/sse`（SSE）或 `/graphql/ws`（GraphQL 订阅）。GraphQL 订阅使用 `graphql-transport-ws` 子协议，可用 `subscription { health { status version } }` 验证。Scalar 展示已启用的入口。

本地存储默认写入运行目录的 `data/storage`，可用 `BIFANG_STORAGE_LOCAL_DIR` 指定由服务进程独占写入的目录。

`src/sqlite/migration.rs` 的迁移列表初始为空。按项目的数据模型定义 SeaORM Entity，用 SeaQuery 构造查询。实现 SeaORM 迁移后，再按执行顺序加入 `Migrator::migrations()`。需要访问数据库的处理函数可通过 `axum::Extension<sea_orm::DatabaseConnection>` 获取共享连接。

```sh
cargo test
cargo fmt --check
cargo clippy --all-targets -- -D warnings
```

单独创建时 Cargo 工作区和锁文件位于项目根。作为 Harness Monorepo 成员创建时，Cargo 依赖和构建从 Workspace 根统一管理。

已选数据库、缓存、MQ、对象存储、gRPC 和结构化日志的配置见生成项目内的 `INFRASTRUCTURE.md`。
