# 遥测导出与 Collector

多个服务或 worker 需要集中定位时，先确认现有采集平台、待收集的 traces、metrics 或 logs、接收端和负责查询的人。现有结构化日志和部署采集已能定位的问题，继续使用现有通路。需要通过 OpenTelemetry 导出时，仅接入业务需要的信号。 [服务可观测性](service-observability.md)

## 集成边界

- 复用项目已审定的 SDK、Collector 和采集后端。新接入时成组使用 `opentelemetry`、`opentelemetry_sdk`、`opentelemetry-otlp` 和版本匹配的 `tracing-opentelemetry`，指标可改用 `metrics` 加 `metrics-exporter-prometheus` 由 Prometheus 拉取。确认应用至 Collector 所用的 OTLP/gRPC 或 OTLP/HTTP、接收地址、TLS 与认证，以及每种信号的独立 pipeline 和目标后端。为服务声明稳定的 `service.name`，按既有命名约定区分版本和部署环境。实际凭据由部署注入，日志和遥测属性排除凭据及原始业务载荷。 [OTLP 规范](https://opentelemetry.io/docs/specs/otlp/)
- 让导出批处理、队列大小、发送时限和重试窗口符合资源预算。评估 Collector 或后端不可用时允许丢失多少遥测，监控队列占用、导出失败和丢弃。业务请求按自身预算完成，关停只在剩余排空时间内刷新。业务承诺必须保留的审计记录采用单独的持久化与验收。 [Collector 韧性](https://opentelemetry.io/docs/collector/resiliency/) · [有界停机](../../rust-server-adapter/references/service-lifecycle.md) · [业务审计](../../rust-server-http-middleware/references/audit-and-notifications.md#业务审计)

## 验收

1. 用隔离环境启动已装配的 Rust 服务、实际接收 OTLP 的 Collector，以及项目要交付的后端或测试接收端。使用已确认的协议和端点发起一次成功请求和一次可控失败。核对 Collector 实际接收和导出信号的记录，并在查询端按服务名及相应 Trace ID 或指标维度取回结果。使用测试接收端时，证据覆盖该接收端，部署后端在部署环境补测。
2. 在隔离环境暂停接收端或拒绝导出，验证业务仍按合同完成，缓冲和重试耗时保持有界，丢弃或失败可观察。恢复后检查新信号可到达。若项目承诺恢复后补发，再按所用持久化机制验证此前信号的恢复范围。
3. 用虚构敏感字段验证应用日志、导出数据和采集后端没有这些值。通过实际退出信号核对刷新耗时。交付记录须标明各个已启用信号、采集与查询端、命中的记录，以及仅在受控环境覆盖的故障。
