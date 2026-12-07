# bifang-skills-for-rust-server

毕方 Harness 的 Rust HTTP 服务能力包。服务模板使用 [Axum](https://docs.rs/axum/latest/axum/) 和 [Tokio](https://tokio.rs/)，默认监听 `127.0.0.1:8080`，提供 `/healthz` 和 `/api/v1/system/health-check`。服务配置按部署环境注入。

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

数据库默认不启用。在详细表单中选择「SQLite（SeaORM）」可生成依赖、迁移和笔记 API。自动化创建可在 `adapterOptions["rust-server"]` 中设置 `serverDatabase` 为 `sqlite`。启动服务后可新增笔记或按编号查询，数据保存到服务运行目录的 `data/notes.sqlite3`。 [SQLite 示例用法](.agents/skills/rust-server-adapter/assets/server-sqlite/server/README.md)

```sh
curl -fsS http://127.0.0.1:8080/healthz
curl -fsS http://127.0.0.1:8080/api/v1/system/health-check
```

要构建当前工作树的本机二进制，选择 `rust-server.local-build`，再通过 Harness `build --local rust-server.local-build --packs-dir ..` 预览并按摘要执行。正式制品使用 `rust-server.package` 和打包表单，从确认的发布标签或提交构建。

## 来源

能力划分与 Harness 接线参考 [Go Server Skills](https://github.com/BFTools3666/bifang-skills-for-go-server/tree/330e5f11c4f796241a8a629bf24147925bfe602a)。[pack.json](pack.json) 登记本包的能力、依赖和 hook。
