# Rust Server 业务场景与验收

设计或评审服务时，在 Plan 中列出实际调用者、涉及的数据、部署单元和外部依赖。Agent 根据当前任务和成员事实选用规则，把适用的失败结果写成验收断言。业务不变量由应用用例和领域层所有，传输、存储及部署实现遵循相应 Skill。

| 业务场景 | 知识与验收入口 |
| --- | --- |
| 维护已有客户端的 API | [API 契约与客户端兼容](http-protocols.md#api-契约与客户端兼容) |
| 依赖调用变慢、流量突增、滚动发布 | [请求预算、背压与重试](../../rust-server-http-middleware/references/request-resilience.md) · [服务可观测性](../../rust-server-logging/references/service-observability.md) · [健康探针与有界停机](service-lifecycle.md) |
| 重复提交、并发扣减、结果未知 | [幂等与并发写入](../../rust-server-persistence/references/write-consistency.md) |
| 登录、团队和私有资源 | [身份认证、会话与资源授权](../../rust-server-http-middleware/references/authentication-and-authorization.md) |
| 自建邮箱账户、JWT 鉴权、团队角色和成员权限 | [账户、JWT 鉴权与团队权限](../../rust-server-http-middleware/references/account-and-team.md) |
| 持续翻页、有历史数据的迁移 | [查询与数据库迁移](../../rust-server-persistence/references/query-and-migration.md) |
| 提交后通知、导入导出任务 | [可靠投递与失败重放](../../rust-server-message-queue/references/reliable-delivery.md) |
| 单体模块拆分、共享数据库的写入归属 | [模块化单体](architecture-boundaries.md#模块化单体) |
| 独立部署、拆出服务和版本兼容 | [微服务拆分](architecture-boundaries.md#微服务拆分) · [服务契约与独立发布](../../rust-server-grpc/references/service-contracts.md) |
| 对外网关、后端实例变化、服务间认证 | [网关、服务发现与服务身份](service-topology.md) |
| 跨服务订单、库存预留、异常补偿 | [跨服务流程与补偿](../../rust-server-message-queue/references/service-workflows.md) |
| 定期任务、多个实例同时触发或执行中断 | [任务调度与恢复](../../rust-server-message-queue/references/task-scheduling.md) |
| 缓存热点、回源积压、写后旧数据 | [缓存一致性与过载保护](../../rust-server-cache/references/cache-resilience.md) |
| 服务跨进程追踪和遥测采集 | [遥测导出与验证](../../rust-server-logging/references/telemetry-export.md) |
| 接口过载、依赖持续故障和限额隔离 | [流量保护与降级](../../rust-server-http-middleware/references/traffic-protection.md) |
| 管理操作审计、状态变化通知和告警 | [业务审计与通知](../../rust-server-http-middleware/references/audit-and-notifications.md) |
| 试用功能、变更分批上线与恢复 | [功能开关与灰度发布](feature-rollout.md) |
| 环境配置优先级、热重载和凭据轮换 | [运行配置](runtime-configuration.md) |
| 列表关联查询、批量读取与批量写入 | [批量 API 与请求内查询合并](batch-api.md) |
| 数据库故障、恢复演练和数据核对 | [备份与数据恢复](../../rust-server-persistence/references/data-recovery.md) |
| 金额与账期、软删除和保留期 | [业务数据规则](../../rust-server-persistence/references/business-data.md) |
| 大文件直传、分片与断点续传 | [对象存储分片传输](../../rust-server-object-storage/references/multipart-transfer.md) |
| 大批量文件导入、失败明细和导出恢复 | [批量文件工作流](https://github.com/BFTools3666/bifang-skills-for-rust-server/blob/main/.agents/skills/rust-server-file-operations/references/batch-file-workflows.md) |
| 支付回调、外部事件验签与重复送达 | [外部 Webhook 接收](../../rust-server-http-middleware/references/webhook-ingress.md) |
| 第三方登录、SSO 与身份提供方接入 | [身份提供方集成](../../rust-server-http-middleware/references/identity-provider.md) |
| 多租户限流、资源预算与服务容量 | [租户与调用方配额](../../rust-server-http-middleware/references/tenant-quotas.md) |

保留当前客户端的接口合同，按实际基础设施验证可承诺的行为。记录使用了真实依赖、替身夹具还是进程内模拟，并按场景核对业务结果、重启后的记录和对外响应。
