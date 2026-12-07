---
name: rust-server-http-middleware
description: 为 Rust Server 维护或验收 Axum 请求 ID、异常响应、显式 CORS 与单实例限流。
---

# 维护 Rust Server HTTP 中间件

1. 从实际 Axum 路由装配确认中间件顺序。模板为每个请求生成新的 `x-request-id`，用于响应和日志关联。保留 404、405 与 panic 的稳定 JSON 错误，在项目既有合同中统一业务错误映射，并在业务路由落实身份及资源权限。配置见 [Rust Server 基础设施](../rust-server-adapter/references/infrastructure.md)。
2. 按部署配置确切的浏览器 Origin，明确允许的方法和请求头。需要跨域凭据时按实际会话方式核对可信来源与 CSRF 边界。限流使用单进程计数，健康探针和 CORS 预检豁免。触发限流时返回 HTTP 429 和 `Retry-After`。需要跨实例的调用方限额时按项目部署合同另行实施。
3. 用装配后的服务核对正常响应和 404、405 的请求 ID 与错误体。使用受控路由验证 panic 返回 500，后续请求仍可处理。核对允许和拒绝的 Origin、预检响应、限流与恢复窗口。经过反向代理时复测实际浏览器来源和响应头。
