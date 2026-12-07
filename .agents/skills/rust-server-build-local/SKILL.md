---
name: rust-server-build-local
description: 从当前源码构建 Rust Server 的本机开发二进制，核对 Cargo 的实际制品，并告知开发启动方式。
---

# 构建 Rust Server 开发制品

在 Harness 已启用本能力的项目中执行 `node scripts/harness.mjs build --local rust-server.local-build --root <项目根>`。对 Workspace 使用 `--root <Workspace> --project <ID>`。确认预览的源码目录、Cargo 目标和归档位置，追加 `--apply <摘要>` 从当前源码构建。

使用项目声明的可执行目标和宿主 Cargo 配置。已有独立项目锁文件或工作区声明跟踪锁文件时启用 `--locked`。Harness 从本次 Cargo 的编译记录定位二进制，并在制品清单记录架构目标和摘要。

在中性模板中，从服务项目目录执行 `cargo run` 可直接启动调试服务。归档二进制可用完整路径启动。默认监听 `127.0.0.1:8080`，可设置 `BIFANG_LISTEN_ADDR`，随后请求 `GET /healthz` 确认服务已启动。正式交付使用 [Rust Server 发布包](../rust-server-package/SKILL.md)。
