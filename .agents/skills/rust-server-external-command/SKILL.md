---
name: rust-server-external-command
description: 为 Rust HTTP 服务接入已授权的本地工具调用，处理参数边界、资源限额、请求取消、退出结果和进程回收。
---

# 实施 Rust 服务子进程调用

应用 [Rust 外部进程合同](https://github.com/BFTools3666/bifang-skills-for-rust/blob/main/.agents/skills/bifang-rust-external-process/references/external-process.md)。HTTP 请求携带领域输入。服务端选择固定或已授权的程序路径、专属工作目录和环境，通过 `tokio::process::Command` 以 argv 传递经过验证的参数。按工具语义防止不可信值变成选项或可执行内容，避免 shell 解释。服务部署配置决定并发和副作用范围。

同时给 stdout/stderr 和执行时间设上限，消费输出时避免两路管道相互阻塞。同步请求和后台作业分别指定取消所有者。超时、取消或超限时停止所属进程并回收退出状态。允许工具创建后代时验证平台对应的进程树回收。`kill_on_drop` 只用作兜底。 [Tokio Child](https://docs.rs/tokio/latest/tokio/process/struct.Child.html)

由领域按实际退出码和产出判断成功。映射稳定错误，避免向日志或响应泄露原始命令行和秘密。用受控程序验证成功、非零退出、参数边界、超时及清理，并用受影响 HTTP 路由验证错误和状态。
