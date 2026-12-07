# Rust Server

在本目录用 `cargo run` 启动服务，默认监听 `127.0.0.1:8080`。设置 `BIFANG_LISTEN_ADDR` 可指定 IP 和端口。设为 `127.0.0.1:0` 时，从标准错误的启动日志读取系统分配的端口。两个初始探针 `GET /healthz` 和 `GET /api/v1/system/health-check` 返回状态和 Cargo 包版本。

访问 `/docs` 打开 Scalar API 文档，`/openapi.json` 提供 OpenAPI 合同。更新 REST 接口时同步合同。

创建时选择的协议由本成员 Cargo 的默认 features 启用。GraphQL 使用 `POST /graphql`，WebSocket 使用 `/ws`，SSE 使用 `/sse`。Scalar 只展示已启用的入口。

```sh
cargo test
cargo fmt --check
cargo clippy --all-targets -- -D warnings
```

单独创建时 Cargo 工作区和锁文件位于项目根。作为 Harness Monorepo 成员创建时，Cargo 依赖和构建从 Workspace 根统一管理。

已选数据库、缓存、MQ、对象存储、gRPC 和结构化日志的配置见生成项目内的 `INFRASTRUCTURE.md`。
