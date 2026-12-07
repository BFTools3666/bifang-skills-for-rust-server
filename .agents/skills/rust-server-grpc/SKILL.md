---
name: rust-server-grpc
description: 为 Rust Server 接入或验收 Tonic gRPC 服务，覆盖 Protobuf 合同、Health Watch、独立监听和关停。
---

# 接入 Rust gRPC 服务

1. 确认成员启用 `grpc` feature。模板由 Tokio 管理独立的 gRPC 监听器，并在 Tonic 上注册标准 `grpc.health.v1.Health`。使用空服务名核对进程的健康状态和 `Watch` 流。部署配置见 [Rust Server 基础设施](../rust-server-adapter/references/infrastructure.md)。
2. 按已确认的 Protobuf 合同生成服务类型并注册业务实现，复用应用用例。声明服务和方法名、请求与响应、流方向、状态码、鉴权与期限。保留已发布字段号，核对现有客户端的兼容性。涉及网络代理时确认实际 HTTP/2、TLS、凭据和流超时。
3. 为业务流确定取消、背压和关停行为。模板收到退出信号后停止接受新 gRPC 连接，由运行时结束活动的健康 Watch。扩展业务服务时分别验收进行中的请求、长流和所有权归属。
4. 用真实 gRPC 客户端连接回环监听器。按项目使用生成客户端，或给命令行客户端提供对应的 Protobuf 描述。验证 `Check`、`Watch` 在连接仍打开时收到状态、服务退出后流关闭，以及停用 feature 时没有 gRPC 监听器。为业务方法覆盖实际请求和适用的鉴权拒绝、期限或取消。通过部署代理交付时复测公开入口。

多个服务独立发布，或同一用例同时提供 HTTP 与 gRPC 时，明确滚动部署期间允许的版本组合、协议状态映射和调用方迁移条件。 [HTTP 与 gRPC 服务契约](references/service-contracts.md)
