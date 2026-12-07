---
name: rust-server-message-queue
description: 为 Rust Server 接入 RabbitMQ、Kafka、NATS JetStream 或 RocketMQ 4.x 的消息发布、消费、确认和重投验证。
---

# Rust Server 消息队列

1. 核对服务成员的 `serverMq` 选型、已启用的 `mq-rabbitmq`、`mq-kafka`、`mq-nats` 或 `mq-rocketmq` feature，以及部署预先配置的队列、主题和消费组。创建时默认关闭，部署参数查阅[基础设施指南](../rust-server-adapter/references/infrastructure.md#消息队列)。NATS durable 使用显式确认，并用单一 filter 匹配发布 subject。RocketMQ 4.x 连接 NameServer，走 Remoting 协议。
2. HTTP handler 从 `Extension<message_queue::MessageQueue>` 取得客户端，业务任务直接持有该客户端。使用 `publish(id, body)` 等待 Broker 确认，消息 ID 使用稳定的业务标识，消息体上限 1 MiB。发布超时后可能已写入，先按业务状态核对结果。需要重发时沿用消息 ID 并按业务幂等合同处理。
3. 业务显式启动 `consume(handler, stop)`。至少一次投递下，以消息 ID 在业务事务内去重，成功持久化后才向 handler 返回成功，由驱动确认或提交偏移。失败时按所选 Broker 的重投约定处理，配置重试上限和死信策略。停机时先通知并等待消费任务结束，再执行 `close()`。
4. 用隔离的真实 Broker 验证发布、消费、成功确认、失败重投和重复投递只产生一次业务结果。查验 Broker 的确认计数或消费偏移，并记录部署所用的 TLS、认证和关闭结果。
