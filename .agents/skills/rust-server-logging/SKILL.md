---
name: rust-server-logging
description: 为 Rust Server 配置与验收 tracing 结构化日志、请求关联、跨服务追踪、业务指标、按需遥测导出、控制台和轮转文件输出。
---

# 配置 Rust Server 日志

1. 从实际成员确认日志输出及运行目录。模板在进程入口初始化一次 `tracing_subscriber`，采用文本或 JSON 格式。文件模式使用 `tracing-appender` 按天轮转，文件写入守卫随服务进程持有，退出时负责刷新。监听地址记录在标准错误，供启动工具读取。配置见 [Rust Server 基础设施](../rust-server-adapter/references/infrastructure.md)。
2. 业务日志复用 `tracing` 与请求 ID，使用稳定事件名和结构化字段。日志记录路由模板、方法、状态和时长，业务字段仅保留定位所需的非敏感摘要。排除认证头、凭据、原始请求体、敏感查询参数及连接串。按部署核对日志目录权限、磁盘预算及后续采集和保留责任。
3. 用真实服务发起成功和失败请求，核对响应 `x-request-id` 与对应日志、级别过滤和所选输出。文件模式使用隔离目录，验证正常退出后事件已写入。双输出时核对同一事件的两个输出。用无效或不可写目录验证文件初始化错误可定位。

跨服务调用、慢依赖或后台任务需要定位时，约定关联上下文、低基数指标和稳定故障字段。用可控故障核对事件链、指标归类及凭证排除。 [服务可观测性](references/service-observability.md)

项目已有集中采集平台或需要跨服务检索时，按部署合同选择采集信号和通路。启用 OTLP 时，从实际请求验证到 Collector 和查询端的完整链路。 [遥测导出与 Collector](references/telemetry-export.md)
