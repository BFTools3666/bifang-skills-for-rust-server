# 网关、服务发现与服务身份

存在多个独立部署的服务、统一外部入口或变化的后端实例时，从目标环境确认实际入口、路由规则、服务名、身份颁发方和各自负责人。使用部署平台已有的网关、DNS 或负载均衡、工作负载身份。新增平台组件前明确缺口与运维责任。

## 网关与发现

- 网关负责配置中明确的 TLS、主机和路径匹配、协议转发及入口限制。服务依据实际业务资源校验授权，并确认哪些来源允许传入身份和关联信息。沿代理链明确请求头所有权、改写、请求体和流超时。需要 SSE、WebSocket 或 gRPC 时分别核对平台支持的代理行为。 [Kubernetes Gateway API 入门](https://gateway-api.sigs.k8s.io/guides/getting-started/introduction/) · [HTTP 协议与兼容](http-protocols.md)
- 由部署平台提供稳定服务名和可接流量的目标，应用按环境读取目的地址。Kubernetes 上可以用 Service DNS。关注 DNS 缓存、长连接复用、摘流到连接排空的时间差，以及所有实例不可用时的客户端行为。配置客户端和网关的请求预算及重试责任。 [Kubernetes Service DNS](https://kubernetes.io/docs/concepts/services-networking/dns-pod-service/) · [健康探针与有界停机](service-lifecycle.md) · [请求预算与重试](../../rust-server-http-middleware/references/request-resilience.md)

## 服务身份

- 给独立部署的服务分配工作负载身份。在调用方校验目标身份，在接收方校验调用身份和允许操作。按部署用已有的 mTLS 或短期凭证方案，明确可信颁发方、适用受众、有效期与轮换责任。用户代理场景另外保留已验证的用户和租户范围，由接收服务执行资源授权。 [SPIFFE 工作负载身份](https://spiffe.io/docs/latest/spiffe-about/spiffe-concepts/) · [身份认证与资源授权](../../rust-server-http-middleware/references/authentication-and-authorization.md)

## 验收

- 从实际入口验证公开路径与目标对应、路由移除、健康目标替换和代理超时。启用长连接时验证流能持续、退出时能清理、重连符合协议合同。验证依赖完全不可用时的错误码与总时间。
- 通过隔离环境核对被授权的服务调用成功，缺少身份、错误身份、已失效凭证和资源无权限的调用失败。执行凭证轮换时验证新旧连接行为，并核对日志只保留诊断所需的身份摘要。

学习案例 `microservices-02-api-gateway` 采用教学令牌，`microservices-03-service-discovery` 用进程内注册表。这里的规则用于指导项目接入和验证。网关、注册中心、身份发行方均由实际平台或独立组件提供。
