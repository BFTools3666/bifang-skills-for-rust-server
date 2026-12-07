# 健康探针与有界停机

在反向代理或实例编排下部署服务，或者有关键外部依赖、长连接、后台任务时，明确新实例何时可接流量、依赖故障时如何摘除流量，以及退出总时限。

## 探针

- 模板的 `/healthz` 与 `/api/v1/system/health-check` 返回进程能够响应的状态和版本。按部署约定区分启动、存活与就绪。启动探针适用于需要初始化或预热的服务，存活检查进程，实例未就绪时从新流量中移除。
- 就绪条件依据核心业务可用性选择。订单服务若必须写库，连接或轻量查询失败可以让实例退出新流量。服务若能按合同绕过缓存继续正常响应，缓存故障由诊断与降级路径反映。给探针及依赖检查设超时，避免高频探测进一步耗尽连接池。
- 验收启动等待、关键依赖不可用和恢复。用真实选定的依赖及部署探针核对就绪变化，并验证同一进程仍可响应存活探针。有意降级的功能通过其实际接口核对。 [Kubernetes 探针](https://kubernetes.io/docs/concepts/workloads/pods/probes/)

## 有界排空

1. 复用应用入口的 `tokio::signal` 和 `axum::serve(...).with_graceful_shutdown(...)`。收到退出信号后将实例标为未就绪，按部署约定停止接新流量和认领新任务。对已启用的长连接和 worker，复用同一停机通知。模板使用 `tokio::sync::watch`，已有 `tokio-util` 的应用也可共享 `CancellationToken`。 [Axum 优雅停机](https://docs.rs/axum/0.8.9/axum/serve/struct.Serve.html#method.with_graceful_shutdown) · [Tokio 优雅停机](https://tokio.rs/tokio/topics/shutdown)
2. 持有 worker 的 `JoinHandle`，需要集中管理同类任务时使用 `JoinSet` 并持续 `join_next`，处理任务结果和 `JoinError`。从多个入口登记、只需等待退出时，可用已有的 `TaskTracker`。先由应用入口停止接收和派生工作，再 `close()` 并等待 `wait()`。 [Tokio JoinSet](https://docs.rs/tokio/1.54.1/tokio/task/struct.JoinSet.html) · [Tokio TaskTracker](https://docs.rs/tokio-util/latest/tokio_util/task/task_tracker/struct.TaskTracker.html)
3. 从进入排空开始按 `tokio::time::Instant` 记同一截止时间，给任务等待、长连接和资源收尾分配剩余预算。到达时限时，仅取消业务允许中断的异步任务，等待其退出，把未完成记录交给恢复或重投。已经运行的 `spawn_blocking` 无法用 Tokio 中止，使用底层超时或任务自检约束耗时，部署强制终止期限作为最终上界。按所有权释放连接池、Broker 和日志守卫。 [Tokio 阻塞任务](https://docs.rs/tokio/1.54.1/tokio/task/fn.spawn_blocking.html) · [可靠投递和失败重放](../../rust-server-message-queue/references/reliable-delivery.md)

用隔离进程和实际退出信号验收。记录新请求及新认领停止的时点、在途完成或中断后的业务状态、退出总时间和任务恢复结果。

模板已接入 Ctrl-C、Unix SIGTERM、Axum 优雅停机和启用协议的关闭通知。业务 worker 的终止与恢复、部署摘流和排空上限由实际项目配置及验收。归档制品的探针启动检查覆盖二进制可达性。学习案例 `request-10-graceful-shutdown` 的排空没有最大期限，`security-07-health-probes` 的依赖开关是进程内模拟。
