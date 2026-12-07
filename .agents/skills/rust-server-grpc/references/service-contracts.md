# HTTP 与 gRPC 服务契约

对独立发布的调用方、服务端或经过协议转换的业务 API，记录实际在用消费者、各自发布窗口、共享领域操作与错误条件。HTTP 路由和 OpenAPI 遵循已发布合同，gRPC 服务和 Protobuf 方法按已启用入口验收。涉及消息事件的版本与重放走生产者及消费者合同。 [HTTP API 兼容](../../rust-server-adapter/references/http-protocols.md#api-契约与客户端兼容) · [业务流程与事件版本](../../rust-server-message-queue/references/service-workflows.md)

## 混合版本与协议一致性

- 从预计的部署顺序列出需要共存的调用方和服务端版本。保留已发布的服务和方法名称、流方向、字段号及业务语义。移除字段时保留其编号和名称，避免复用。新增字段要定义旧端缺省行为，考察枚举未知值、字段存在性和实际使用的 ProtoJSON 或代理映射。二进制可解码和业务结果兼容分别验证。 [Protobuf 消息演进](https://protobuf.dev/programming-guides/proto3/#updating)
- 同一业务用例经 HTTP 和 gRPC 暴露时，采用各自协议的稳定错误映射，让两端的权限、数据变更、冲突和可重放承诺一致。分别确认 REST 请求与响应、gRPC metadata 和状态码。对写操作复用同一作用域的业务幂等标识。批准破坏性变更后约定并行入口或迁移顺序、旧端何时停止调用和退役条件。 [持久化与幂等](../../rust-server-persistence/SKILL.md)
- 按实际 TLS 与调用方身份策略验证 gRPC 认证，在用例内执行资源授权。跨服务调用携带按合同缩短的剩余 deadline。核对客户端和服务端各自的超时行为，以及流断开后传给下游工作和任务清理的取消信号。 [身份认证、会话与资源授权](../../rust-server-http-middleware/references/authentication-and-authorization.md) · [请求预算、背压与重试](../../rust-server-http-middleware/references/request-resilience.md) · [gRPC Deadlines](https://grpc.io/docs/guides/deadlines/)

## 验收

- 用已发布 Protobuf 生成的旧客户端连接新服务，覆盖实际使用的请求、字段缺省、拒绝状态和流式行为。需要新客户端先上线时，用新客户端验证旧服务及其协议能力，记录新调用延后启用或走已确认兼容入口的条件。HTTP 有旧调用方时同步验证路由、请求和可解析的响应。
- 对同时提供两种协议的一个代表性用例，验证成功、权限拒绝和冲突在各协议的状态与业务副作用。向受控依赖注入超时，核对实际剩余期限和后续任务清理。经过代理时，复测真实 HTTP/2、TLS、metadata 传递与持续响应，证据记录使用的客户端、服务端与代理版本。
