# Rust Server · SQLite

在本目录运行 `cargo run`。服务启动时应用 SeaORM 迁移，并将笔记保存在 `data/notes.sqlite3`。沿用本目录启动，重启后可查询原有记录。

默认监听 `127.0.0.1:8080`。用 `BIFANG_LISTEN_ADDR` 指定地址，设为 `127.0.0.1:0` 时从启动日志读取实际端口。`GET /healthz` 和 `GET /api/v1/system/health-check` 返回状态和 Cargo 包版本。

提交笔记并从 `201` 响应中取得 `id`。以下查询使用空数据库新增第一条记录时返回的 `id`。

```sh
curl --fail-with-body http://127.0.0.1:8080/api/v1/notes \
  -H 'Content-Type: application/json' -d '{"content":"第一条笔记"}'
curl --fail-with-body http://127.0.0.1:8080/api/v1/notes/1
```

```sh
cargo test
cargo fmt --check
cargo clippy --all-targets -- -D warnings
```

单独创建时 Cargo 工作区和锁文件位于项目根。作为 Harness Monorepo 成员创建时，Cargo 依赖和构建从 Workspace 根统一管理。
