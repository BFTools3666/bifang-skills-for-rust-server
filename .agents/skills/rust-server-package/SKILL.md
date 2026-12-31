---
name: rust-server-package
description: 从已确认的源码标签或提交生成 Rust Server 本机架构 ZIP，验证归档内容、版本、启动和健康检查。
---

# 打包 Rust Server

从 Harness 的 `form package` 读取[打包表单](references/package-form.json)中当前宿主可用的目标，再用 `build` 预览并按摘要执行。按标签打包使用 `--tag <Tag> --stage <test|beta|release> --capability rust-server.package --target <目标>`。按指定提交打包使用 `--commit <SHA> --stage release --local rust-server.package --target <目标>`。Workspace 场景另外选择对应成员。

使用当前宿主的 Rust 目标三元组构建发布二进制，按工作区的 Cargo 锁文件策略执行。包内含服务二进制和 `server.env.example`。打包入口支持最大 128 MiB 的单个二进制。从 ZIP 副本解出二进制，通过进程环境传入 `BIFANG_LISTEN_ADDR=127.0.0.1:0`，再从服务启动日志获取临时端口。两个健康探针的 HTTP 200 JSON 都须包含 `status: "ok"` 与所选源码版本。验收使用临时目录和无凭据的进程环境。新版模板选用外部依赖时，归档副本在隔离的回环端口装配两个健康探针。归档检查覆盖二进制启动和版本。外部依赖联通和生产配置按部署环境另外验证。

需要去符号时，按 [Linux 动态链接 ELF 验收](references/linux-elf.md) 处理归档副本并检查解包后的程序。

部署时核对清单中的系统、架构和 ZIP 摘要。解包后由部署系统注入环境变量，从配置样例确认 `BIFANG_LISTEN_ADDR`。这个样例可复制作为部署配置的起点，运行时由进程环境提供实际值。服务默认只监听回环。在目标环境确认代理与依赖配置后，重新检查 `/healthz` 与 `/api/v1/system/health-check`，并报告实际结果。生产地址、凭据或机器配置留在部署系统中。

交付 Harness 收集的归档与清单。项目启用 `rust-server.local-build` 时可用它构建现场调试所需的开发二进制。

在服务二进制的 `Cargo.toml` 所在目录（通常是 `server/`）声明[随包公开验证材料](https://github.com/BFTools3666/bifang-skills-for-release/blob/main/.agents/skills/bifang-release-workflow/references/public-verification.md)时，构建保留其归档相对路径，验收从 ZIP 副本核对字节、摘要和对应指纹。`--apply` 后确认 `manifest` 的 `verification.artifacts.publicVerification` 列出每个声明文件，缺失时停止交付。部署时保留目录并核对实际服务读取的公开身份。
