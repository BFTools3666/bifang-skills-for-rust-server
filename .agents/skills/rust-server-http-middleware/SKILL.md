---
name: rust-server-http-middleware
description: 为 Rust Server 维护或验收 Axum 请求 ID、错误响应、CORS、请求预算、背压、重试、租户配额、身份认证、会话、资源授权、SSO 和第三方 Webhook 接收。
---

# 维护 Rust Server HTTP 中间件

1. 从实际 Axum 路由装配确认顺序。模板用 `tower-http` 生成并传播服务侧 `x-request-id`，通过 `TraceLayer` 记录路由模板、状态和耗时，在边界处理 404、405 与 panic。使用 Axum 提取器和 `IntoResponse` 适配既有身份和业务错误合同。 [生态组件与接线验收](../rust-server-adapter/references/tokio-axum-ecosystem.md) · [Rust Server 基础设施](../rust-server-adapter/references/infrastructure.md)
2. 按部署配置确切的浏览器 Origin，明确允许的方法和请求头。需要跨域凭据时按实际会话方式核对可信来源与 CSRF 边界。限流使用单进程计数，健康探针和 CORS 预检豁免。触发限流时返回 HTTP 429 和 `Retry-After`。需要跨实例的调用方限额时按项目部署合同另行实施。
3. 用装配后的服务核对正常响应和 404、405 的请求 ID 与错误体。使用受控路由验证 panic 返回 500，后续请求仍可处理。核对允许和拒绝的 Origin、预检响应、限流与恢复窗口。经过反向代理时复测实际浏览器来源和响应头。

- 有外部依赖、慢查询或高成本请求时，确定端到端预算、并发和排队上限，以及单层重试的条件。用慢依赖、满队列和写入结果未知的故障验证业务合同。 [请求预算、背压与重试](references/request-resilience.md)
- 大请求需要先验证再解析时，按实际字节数、空闲时长和总时限控制接收。核对[请求体流式暂存与同句柄回卷](references/request-resilience.md#请求体流式暂存与同句柄回卷)。
- 有登录、角色、租户或私有资源时，在实际读写处校验权限范围，约定登出、过期与撤销的生效时间。用合法访问、跨租户读写、权限变更及会话失效验证。 [身份认证、会话与资源授权](references/authentication-and-authorization.md)
- 确认要自建邮箱账户、JWT 会话或团队 RBAC 时，按当前业务合同装配账户参考实现。 [账户、JWT 鉴权与团队权限](references/account-and-team.md)
- 慢依赖或高成本业务会影响其他接口时，根据实际容量决定并发隔离、熔断或降级。用独立可控依赖故障验证恢复、数据时效和其他业务的行为。 [服务流量保护](references/traffic-protection.md)
- 有业务追责、变更留痕或用户通知承诺时，确定审计持久化、读取权限、通知送达及断线恢复边界。 [业务审计与用户通知](references/audit-and-notifications.md)
- 有企业单点登录、自建账号登录保护或敏感操作二次验证时，按已确认的身份提供方和会话合同接入。 [身份提供方、SSO 与登录保护](references/identity-provider.md)
- 接收支付、物流或外部平台事件时，按供应商合同验证入口，持久记录合法事件，验证重复、延迟和中断后的恢复。 [第三方 Webhook 接收与恢复](references/webhook-ingress.md)
- 产品承诺租户独立额度或部署多个实例时，约定额度归属、共享范围与状态不可用时的响应。 [租户配额与多实例限流](references/tenant-quotas.md)
