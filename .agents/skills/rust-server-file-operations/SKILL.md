---
name: rust-server-file-operations
description: 为 Rust HTTP 服务接入实际文件导入、导出和读写操作，处理调用方目录边界、流式传输、冲突及请求失败的数据保留。
---

# 实施 Rust 服务文件操作

输出文件按[文件提交与恢复](https://github.com/BFTools3666/bifang-skills-for-rust/blob/main/.agents/skills/bifang-rust-file-operations/references/file-recovery.md)由实际驱动负责。对同一输出的多个工作进程按实际目标串行提交，流式处理保持大小上限，独立读回后报告结果。

应用 [Rust 文件操作合同](https://github.com/BFTools3666/bifang-skills-for-rust/blob/main/.agents/skills/bifang-rust-file-operations/references/file-operations.md)。服务把经过授权的业务文件标识映射至服务拥有的允许目录，下载和上传均核验归属。按实际部署约束目录和符号链接，路径检查与打开之间可能被其他主体改动时，应限制该主体写权限或使用基于目录句柄的受控访问。

按请求和对象限制字节数并流式读取，同时验证实际文件内容和格式。上传先落入请求专属的同目录临时文件，只有内容验证、必要刷新和已批准的冲突策略都满足才提交。取消、限额或 I/O 失败只清理当前请求生成的部分数据。下载按合同设置响应类型与文件名，日志和错误体只保留稳定错误和必要上下文。

在隔离目录通过真实 HTTP 验证允许范围、越界拒绝、同名并发和适用的取消或写入失败。写入失败同时检查旧数据和临时文件状态。

直接写本地文件时，用现有异步文件系统入口的 `create_dir_all` 准备已授权的暂存或落盘父目录。使用本地 OpenDAL 时，复用它在首次写入时创建对象父目录的行为，并按项目约定核对目录权限。 [上传文件的存储目录](https://github.com/BFTools3666/bifang-harness/blob/main/WORKFLOWS.md#上传文件的存储目录)

批量导入和长时间导出按业务定义部分失败、可续跑进度、数据快照、传输上限和成品权限。 [批量导入与流式导出](references/batch-file-workflows.md)

中转或读取定长响应时，检查[正文截断、等长损坏和流式校验](references/response-integrity.md)。
