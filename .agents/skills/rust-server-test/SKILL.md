---
name: rust-server-test
description: 验证 Rust HTTP 服务的真实路由、鉴权、持久化与恢复，适用于 Axum 接口改动、服务启动和前后端联调。
---

# 验证 Rust 服务行为

1. 从 Workspace 选择本次服务成员，核对 `Cargo.toml`、入口、启用特性和接口合同。沿用成员声明的测试命令和锁文件策略。项目显式跟踪 `Cargo.lock`（`dependency-lock-policy = "tracked"`）时，使用 `cargo test --locked`。普通变更按实际目标和用例名缩小范围，并确认选中用例数大于零。行为保持重构执行受影响服务包的完整套件。 [Cargo 测试命令](https://doc.rust-lang.org/cargo/commands/cargo-test.html)
2. 领域测试验证业务结果和最高风险失败。路由测试使用实际装配的 `axum::Router`，覆盖请求解析、中间件、状态码和响应体。handler、装配、协议或持久化变化时，在本机回环地址启动真实服务，用 HTTP 验证当前业务操作。服务能接收端口 `0` 并报告实际地址时优先用该方式，等待有界就绪后开始请求。健康接口只证明服务可达。 [Axum Router](https://docs.rs/axum/latest/axum/struct.Router.html)
3. 测试拥有自己的进程、临时目录和数据库。持久化用例至少断言真实写入与重启后可读，事务用例验证失败后的数据状态，权限和并发用例使用独立身份或并发请求。前端受到影响时，沿真实 typed adapter 验证成功和恢复。测试结束后关闭所启动的进程并清理测试资源。
4. WebSocket、SSE 或接口变更按 [HTTP 协议、API 文档与兼容](../rust-server-adapter/references/http-protocols.md) 验收对应分支，记录真实升级或持续响应、终止与适用的代理证据。接口变更核对实际路由、Scalar 页面及受影响消费者。
5. 从 [业务场景与验收](../rust-server-adapter/references/business-scenarios.md) 选定本次涉及的失败边界。提交结果未知和并发写入核对最终业务记录，权限拒绝核对数据和副作用，异步恢复核对业务结果及投递状态。部署探针和排空使用目标宿主支持的退出信号，按部署合同断言时限和恢复。区分真实依赖、夹具和进程内模拟证据。
6. 变更 [单体或微服务边界](../rust-server-adapter/references/architecture-boundaries.md) 时，单体验证模块公开用例、实际事务回滚和装配后的路由。拆分服务后验证真实独立进程之间的失败、恢复和版本交错，并核对权威写入方。涉及网关或灰度时，从配置的实际入口验证目标路由及回退后的业务结果。

报告源码状态、实际命令、用例数量和相关 HTTP、持久化与失败恢复证据。按同一源码和操作复用已覆盖证据。已归档二进制的验收由所选发布门禁执行。
