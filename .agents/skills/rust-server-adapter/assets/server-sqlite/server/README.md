# Rust Server · SQLite

在本目录运行 `cargo run`。服务连接 `data/app.sqlite3`，并在处理 HTTP 请求前应用已注册的 SeaORM 迁移。重启时沿用同一服务运行目录即可打开同一数据库。

默认监听 `127.0.0.1:8080`。用 `BIFANG_LISTEN_ADDR` 指定地址，设为 `127.0.0.1:0` 时从启动日志读取实际端口。`GET /healthz` 和 `GET /api/v1/system/health-check` 返回状态和 Cargo 包版本。

访问 `/docs` 打开 Scalar API 文档，`/openapi.json` 提供 OpenAPI 合同。更新 REST 接口时同步合同。

项目默认提供 REST 接口和 `POST /graphql` 查询。启用推送后可用 `/ws`（WebSocket）、`/sse`（SSE）或 `/graphql/ws`（GraphQL 订阅）。GraphQL 订阅使用 `graphql-transport-ws` 子协议，可用 `subscription { health { status version } }` 验证。Scalar 展示已启用的入口。

本地存储默认写入运行目录的 `data/storage`，可用 `BIFANG_STORAGE_LOCAL_DIR` 指定由服务进程独占写入的目录。

`src/sqlite/migration.rs` 的迁移列表初始为空。按项目的数据模型实现 SeaORM 迁移，再按执行顺序加入 `Migrator::migrations()`。需要访问数据库的处理函数可通过 `axum::Extension<sea_orm::DatabaseConnection>` 获取共享连接。

```sh
cargo test
cargo fmt --check
cargo clippy --all-targets -- -D warnings
```

单独创建时 Cargo 工作区和锁文件位于项目根。作为 Harness Monorepo 成员创建时，Cargo 依赖和构建从 Workspace 根统一管理。

已选数据库、缓存、MQ、对象存储、gRPC 和结构化日志的配置见生成项目内的 `INFRASTRUCTURE.md`。
