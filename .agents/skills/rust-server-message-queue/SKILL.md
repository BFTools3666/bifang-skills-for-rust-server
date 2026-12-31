---
name: rust-server-message-queue
description: 为 Rust Server 接入 RabbitMQ、Kafka、NATS JetStream 或 RocketMQ 4.x 的消息发布、消费、确认和重投验证。
---

# Rust Server 消息队列

1. 核对服务成员的 `serverMq` 选型、已启用的 `mq-rabbitmq`、`mq-kafka`、`mq-nats` 或 `mq-rocketmq` feature，以及部署预先配置的队列、主题和消费组。创建时默认关闭，部署参数查阅[基础设施指南](../rust-server-adapter/references/infrastructure.md#消息队列)。NATS durable 使用显式确认，并用单一 filter 匹配发布 subject。RocketMQ 4.x 连接 NameServer，走 Remoting 协议。
2. HTTP handler 从 `Extension<message_queue::MessageQueue>` 取得客户端，业务任务直接持有该客户端。使用 `publish(id, body)` 等待 Broker 确认，消息 ID 使用稳定的业务标识，消息体上限 1 MiB。发布超时后可能已写入，先按业务状态核对结果。需要重发时沿用消息 ID 并按业务幂等合同处理。
3. 业务显式启动 `consume(handler, stop)`。至少一次投递下，以消息 ID 在业务事务内去重，成功持久化后才向 handler 返回成功，由驱动确认或提交偏移。失败时按所选 Broker 的重投约定处理，配置重试上限和死信策略。停机时先通知并等待消费任务结束，再执行 `close()`。
4. 用隔离的真实 Broker 验证发布、消费、成功确认、失败重投和重复投递只产生一次业务结果。查验 Broker 的确认计数或消费偏移，并记录部署所用的 TLS、认证和关闭结果。
5. 后台任务需要跨重启恢复时，定义任务身份、可见状态和完成条件。业务提交必须带出事件时，在同一数据库事务记录业务与 Outbox。按所选存储和 Broker 验证中断恢复、消费去重、死信处理及受控重放。 [后台任务与可靠投递](references/reliable-delivery.md)
6. 到期取消、定时报表等任务需要跨重启或多副本执行时，明确调度身份、认领、漏执行策略和续跑证据。涉及多个服务各自提交时，定义数据归属、事件版本与补偿或对账。 [延时任务与定时调度](references/task-scheduling.md) · [跨服务事件与业务补偿](references/service-workflows.md)

保留模板已接线的客户端与 Broker 原生能力。扩展消费并发、重投或交付确认时，按实际 Broker 选择原生 API 和部署策略。业务幂等与事务归应用层。

| 客户端 | 原生入口 |
| --- | --- |
| RabbitMQ `lapin` | `confirm_select` 与 `PublisherConfirm` 判断发布，`basic_qos` 控制预取，业务提交后 `ack`，按队列策略使用 `nack`。 [发布确认](https://docs.rs/lapin/latest/lapin/struct.PublisherConfirm.html) · [Channel](https://docs.rs/lapin/latest/lapin/struct.Channel.html) |
| Kafka `krafka` | `Kafka` 共用 Rustls 配置与连接池。账号认证使用 TLS 上的 SASL/PLAIN。用 `Producer::send` 等待确认，消费组禁用自动提交，`Consumer::recv` 每次交付一条，处理成功后才调用 `commit`。替换既有客户端时核对按键分区、幂等生产权限和消费位点。 [Krafka](https://docs.rs/krafka/0.44.0/krafka/) |
| NATS `async-nats` | 使用 JetStream 发布回执和 durable pull consumer 的显式确认，按服务端配置核对 `Nats-Msg-Id` 去重窗口。 [JetStream](https://docs.rs/async-nats/latest/async_nats/jetstream/index.html) · [JetStream Stream 配置](https://docs.nats.io/learn/jetstream/your-first-stream) |
| RocketMQ `rocketmq-client-rust` | 沿用支持 NameServer 和 Remoting 的生产者、消费者及消费结果回调，由客户端处理路由与连接。 [RocketMQ Rust 客户端](https://github.com/mxsm/rocketmq-rust/tree/main/rocketmq-client) |

升级到 Krafka 0.44 时，关闭默认特性的模板将 `rustls-aws-lc-rs` 改为 `aws-lc-rs`，保留 `native-tls-roots`，并要求 Rustls 至少为 0.23.48。消费组收到授权拒绝时，`recv` 会返回错误，须向上报告，避免把它当作空闲等待。 [Krafka 升级说明](https://github.com/hupe1980/krafka/blob/v0.44.0/CHANGELOG.md)
