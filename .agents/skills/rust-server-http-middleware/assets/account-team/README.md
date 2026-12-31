# Rust Server 账户与团队参考实现

作为独立 crate 交付，供生成后的 Rust Server 成员按项目合同装配。资产含 Axum 路由、SQLite 迁移、账户和团队规则、可选 SMTP 投递及隔离数据库测试。启用账户功能前先核对 [业务范围和验收](../../references/account-and-team.md)。

## 接入已生成的服务

1. 将本目录复制到下游业务库目录，按 Workspace 组织方式作为成员使用，由服务 crate 路径依赖 `bifang-reference-account-team`。需要邮件投递时为该依赖启用 `smtp` feature。复用宿主的 SeaORM `DatabaseConnection`，保持 SQLite 连接默认的外键检查，按实际部署确定写入超时和并发。
2. 首次使用隔离 SQLite 时运行 `migrate(&db).await?`。与宿主共用数据库时，把 `migrations()` 追加到宿主 `MigratorTrait::migrations()` 的末尾，核对表名冲突。旧版用 SQLx 迁移台账建过表的库，升级前按 [迁移记录](MIGRATIONS.md) 登记已执行的迁移。
3. 从部署环境读取两个独立随机密钥。JWT 签发使用 `JwtSettings::new`，验证码使用随机 32 字节密钥。配置 `SmtpDelivery` 或现有 `Delivery`，把 `router(db, jwt, verification_key, delivery)?` 合并进现有 Axum 路由。继续使用宿主的日志脱敏、共享限流和 OpenAPI/Scalar 接线。响应遵循宿主的 HTTP 合同：成功直接返回资源，注册返回 `201`，写操作返回 `204`；团队列表用 `page`/`pageSize` 页码分页，返回 `{items,page,pageSize,totalSize,totalPages}` 并带 `Link` 头。错误为 RFC 9457 `application/problem+json`，`detail` 先填分层错误码，由宿主的语言中间件按 `X-Lang`/`Accept-Language` 翻译并补上 `instance` 与 `requestId`。为登录、发码和找回配置上游限流，避免账号枚举和无界密码散列并发。
4. 使用 `SmtpSecurity::ImplicitTls` 或 `SmtpSecurity::StartTls`。应用从部署环境读主机、端口、发件方和成对配置的可选账号密码。SMTP 发送失败有界处理。HTTP 响应持续省略验证码，本地联调通过测试投递器捕获验证码。真实邮件使用受控账号和收件地址验证，不记录验证码、令牌、密码或完整投递凭据。

其他业务路由可用 `authenticate_request(&db, &jwt, &headers).await?` 得到当前账号，资源归属、团队范围和业务动作仍由实际读写路径校验。找回邮件在进程内投递，进程中断时由用户在限额允许后重发。需要持久投递时沿用项目的可靠投递任务。

受保护路由通过 Axum 的 [`FromRequestParts`](https://docs.rs/axum/latest/axum/extract/trait.FromRequestParts.html) 先验证会话，再交给 `Json` 提取器读取请求体。团队写入在同一个 SQLite 写事务内重新核对会话和角色权限，避免已注销的会话在请求等待写锁时提交。写事务通过 SeaORM 的 `SqliteTransactionMode::Immediate` 在开始时取得写锁。数据访问使用 `entity` 模块的 SeaORM 实体，联表、`EXISTS` 子查询和冲突更新用 SeaQuery 构造，宿主可用同一组实体读取这些表。`Cache-Control: no-store` 由 Tower HTTP 的 [`SetResponseHeaderLayer`](https://docs.rs/tower-http/latest/tower_http/set_header/struct.SetResponseHeaderLayer.html) 设置。

账号路由挂在 `/api/v1/auth`，包括 `verification-code`、`register`、`login`、`refresh`、`logout`、`profile`、`password` 和 `password/reset`。团队路由挂在 `/api/v1/auth/teams`。登录输入可用用户名或已验证邮箱，刷新令牌每次成功仅消费一次。角色定义、角色授权和成员绑定都受团队范围约束，成员权限在授权时从数据库读取。

注册与资料查询在 [profile.rs](src/profile.rs) 中组合账户和个人团队。注册时在同一事务内写入账户和初始团队。团队路由复用账户模块的会话校验。

对接已有客户端时核对具体字段、状态码和错误码。参考实现使用 SQLite 和 Bearer JWT，按需适配既有数据、外部 SSO、客户端 GraphQL 或项目自有权限目录。

## 本地验证

在本目录执行以下验证。测试使用隔离 SQLite 和测试投递器；接入下游后由 Workspace 的 Cargo.lock 锁定依赖。

```sh
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
deslop-please --lang rust --all-features
```
