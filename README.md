# bifang-skills-for-rust-server

毕方 Harness 的 Rust HTTP 服务能力包。服务模板使用 [Axum](https://docs.rs/axum/latest/axum/) 和 [Tokio](https://tokio.rs/)，默认监听 `127.0.0.1:8080`，提供 `/healthz` 和 `/api/v1/system/health-check`。API 文档界面使用 Scalar，打开 `/docs` 可查看和试用接口，`/openapi.json` 提供 OpenAPI 合同。Scalar 的前端脚本随服务二进制提供。

| 能力 | 用途 |
| --- | --- |
| [`rust-server.adapter`](.agents/skills/rust-server-adapter/SKILL.md) | 创建 Cargo 服务、识别已有适配项目、接线开发与版本入口 |
| [`rust-server.test`](.agents/skills/rust-server-test/SKILL.md) | 验证 API、业务契约及前后端联调 |
| [`rust-server.graphql`](.agents/skills/rust-server-graphql/SKILL.md) | 按需接入 GraphQL 查询，并维护与 REST 的边界 |
| [`rust-server.persistence`](.agents/skills/rust-server-persistence/SKILL.md) | 按需接入数据库，新接入 ORM 默认选用 SeaORM，覆盖仓储、事务和迁移 |
| [`rust-server.file-operations`](.agents/skills/rust-server-file-operations/SKILL.md) | 处理上传、导入和导出 |
| [`rust-server.external-command`](.agents/skills/rust-server-external-command/SKILL.md) | 管理服务端子进程、取消及回收 |
| [`rust-server.email-verification`](.agents/skills/rust-server-email-verification/SKILL.md) | 接线邮箱验证码与投递验证 |
| [`rust-server.local-build`](.agents/skills/rust-server-build-local/SKILL.md) | 从当前工作树构建本机开发制品 |
| [`rust-server.package`](.agents/skills/rust-server-package/SKILL.md) | 从选定源码构建并验收本机发布包 |

## 在 Harness 中使用

将本仓库、[Rust 通用能力包](https://github.com/BFTools3666/bifang-skills-for-rust) 和其他 Harness 能力包放在 [bifang-harness](https://github.com/BFTools3666/bifang-harness) 的同级目录。从 Harness 检出目录执行以下命令即可发现能力和查看创建表单。

```sh
node scripts/harness.mjs discover --packs-dir .. --pack rust-server
node scripts/harness.mjs load --packs-dir .. --select rust-server.adapter
node scripts/harness.mjs form create --packs-dir .. --workspace-members --phase details --select rust-server.adapter
```

创建 Workspace 成员时，服务 crate 位于 `<项目 ID>_server/server/`。按表单确认项目后，使用 Workspace 的开发入口，或在服务 crate 目录执行 `cargo run`。同一目录下可用 `cargo test` 运行服务测试。独立模板随附锁文件，可使用 `--locked`。

数据库默认不启用。在详细表单中选择「SQLite（SeaORM）」可生成依赖、连接和迁移入口。自动化创建可在 `adapterOptions["rust-server"]` 中设置 `serverDatabase` 为 `sqlite`。服务启动时连接运行目录的 `data/app.sqlite3`，应用项目注册的迁移。 [SQLite 接入说明](.agents/skills/rust-server-adapter/assets/server-sqlite/server/README.md)

GraphQL、WebSocket 和 SSE 可在创建表单中独立多选，默认全部关闭，可与 SQLite 一起使用。自动化创建在 `adapterOptions["rust-server"].serverProtocols` 传入 `graphql`、`websocket`、`sse` 中所需的值，例如 `["graphql", "sse"]`。所选项写入成员 Cargo 的默认 features，`/docs` 和 `/openapi.json` 会列出已启用的入口。

| 选项 | 默认入口 | 可验证的行为 |
| --- | --- | --- |
| GraphQL | `POST /graphql` | 发送 JSON 查询 `{ health { status version } }`，返回服务状态和版本 |
| WebSocket | `GET /ws` | 升级连接后发送文本 `ping`，收到文本 `pong` |
| SSE | `GET /sse` | 连接时发送一条 `health` 事件，之后每 5 秒发送一次 |

```sh
curl -fsS http://127.0.0.1:8080/healthz
curl -fsS http://127.0.0.1:8080/api/v1/system/health-check
```

要构建当前工作树的本机二进制，选择 `rust-server.local-build`，再通过 Harness `build --local rust-server.local-build --packs-dir ..` 预览并按摘要执行。正式制品使用 `rust-server.package` 和打包表单，从确认的发布标签或提交构建。

## 来源

能力划分与 Harness 接线参考 [Go Server Skills](https://github.com/BFTools3666/bifang-skills-for-go-server/tree/330e5f11c4f796241a8a629bf24147925bfe602a)。[pack.json](pack.json) 登记本包的能力、依赖和 hook。
