---
name: rust-server-graphql
description: 为 Rust 服务实施 GraphQL 查询、SDL 与 resolver，按需接入 GraphQL 订阅，并维护与 RESTful API 的边界。
---

# 实施 Rust GraphQL 查询

- 新建 Rust Server 默认用 `async-graphql` 和 `async-graphql-axum` 提供 `POST /graphql`。初始 `health { status version }` 查询用于验证传输和 schema。业务查询按确认的接口合同新增。需要 GraphQL Subscription 时从创建表单启用，并在 `/graphql/ws` 验证。 [GraphQL Subscription](../rust-server-adapter/references/http-protocols.md#graphql-subscription)
- 按操作语义确定协议。远端列表和带业务查询条件的读取使用 GraphQL Query。按路径 ID 定位的单对象详情、健康、会话和写入使用 RESTful。只装配本次真实查询，并按返回形状声明 SDL、variables、可空性与字段权限。分页集合明确过滤与稳定排序，并二选一：可跳页列表用从 1 开始的 `page`/`pageSize`（缺省 20、上限 100）返回 `items` 与 `pageInfo: OffsetPageInfo`（`rest::OffsetPageInfo`），无限滚动或持续写入的列表用 async-graphql Relay `connection`（`first`/`after` → `edges`/`pageInfo`/`totalCount`）。错误项 `extensions` 携带与 REST 相同的 snake_case `code` 和 `request_id`。 [毕方数据访问规范](https://github.com/BFTools3666/bifang-skills-for-react/blob/main/.agents/skills/web-review-api-contract/references/data-access.md#12-rest-与-graphql-分工)
- 已有服务复用真实 schema 和项目已采用的 engine。Axum 服务首次接入时可选 `async-graphql` 与 `async-graphql-axum`，先核对 Axum、Rust 最低版本及配套 crate 的兼容性，再锁定项目依赖。使用类型化 Query root，按实际路由挂载 schema 和请求上下文。导出实际 schema 并更新受影响的 typed client。设置查询深度、复杂度和集合上限。 [Async-graphql 查询限制](https://async-graphql.github.io/async-graphql/en/depth_and_complexity.html)
- resolver 复用现有领域 service。混合端点解析可选的身份，上下文携带经验证的主体。公开查询允许匿名，仅暴露批准的字段。受限查询在业务和数据访问层实施组织范围，条目和 `total` 使用相同权限过滤。客户端按 GraphQL `data/errors` 解析，沿用已确定的缓存所有权。
- 通过 `$rust-server-test` 覆盖真实 HTTP 成功、空页、非法变量和适用的超限请求。公开查询断言匿名成功与字段投影，受限查询断言匿名和跨组织请求的结果。

## 避免 N+1 查询

列表中每一项再解析关联字段时，逐条查库会让一次查询放大成 1+N 次。按下列方式处理：

1. 列表本身由数据访问层一次分页读取，一对一的必需关联在同一条 SQL 中 `JOIN` 带出；列表 resolver 不在循环里调用单条 service。
2. 跨项解析的关联字段使用 async-graphql 内置的 [`dataloader`](https://async-graphql.github.io/async-graphql/en/dataloader.html)：为数据访问层实现 `Loader<K>`，`load(&self, keys: &[K])` 用一条 `WHERE id = ANY($1)`（SQLite 用 `IN (...)`）读取并返回 `HashMap<K, V>`，查询同样带组织作用域过滤。`ComplexObject` 字段中用 `ctx.data_unchecked::<DataLoader<_>>().load_one(id)` 读取。
3. `DataLoader::new(loader, tokio::spawn)` 按请求创建，在 GraphQL handler 中用 `request.data(...)` 注入。不放进 `Schema::build(...).data(...)`，否则缓存跨请求共享，会把一个用户的结果泄漏给另一个用户。
4. 只在 SDL 真正暴露该关联时添加 loader，没有关联字段就不引入。
5. 服务已设置 `limit_depth(16)` 与 `limit_complexity(256)`，再配合 `pageSize` 上限 100 拦截深层嵌套。测试断言一页 N 条数据的查询次数是常数。
