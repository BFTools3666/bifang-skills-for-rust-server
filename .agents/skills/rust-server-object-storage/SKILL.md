---
name: rust-server-object-storage
description: 为 Rust Server 用 OpenDAL 接入本地或云端对象存储，用 Docker 启动本地阿里云 OSS 模拟器，处理授权域内的对象读写、删除和部署验收。
---

# Rust Server 对象存储

本地联调阿里云 OSS 时优先复用 [Docker 模拟器与 Rustls 接线指南](references/local-oss.md) 和[独立启动脚本](scripts/setup-local-oss.mjs)。需要验证云端权限或签名时，另用获准的隔离测试桶。

1. 核对服务成员的 `serverStorage` 选型和 `storage-local`、`storage-s3`、`storage-aliyun` 或 `storage-cos` feature。新项目默认使用本地存储，目录默认为 `data/storage`。启动阶段用 `ObjectStorage::from_settings(&settings)` 建立并复用 OpenDAL `Operator`，由所选服务实现文件系统或云存储协议。用实际对象操作验证本地目录可写或云端目标桶的权限和连通性。 [基础设施指南](../rust-server-adapter/references/infrastructure.md#数据库缓存与对象存储) · [OpenDAL](https://docs.rs/crate/opendal/latest)
2. 从 `Extension<object_storage::ObjectStorage>` 取得客户端。通过真实鉴权上下文确定单段 `scope`，在该作用域内使用相对 `key` 调用 `put`、`get`、`delete`。`scope` 最长 128 字节，完整的 `scope/key` 最长 1023 字节。每段只允许 ASCII 字母、数字、点、下划线和连字符，拒绝空段、`.` 和 `..`。上传下载路由及授权由业务实现。写入会替换同键对象，覆盖敏感场景用唯一键或业务版本控制。
3. 单对象读写上限为 16 MiB。HTTP 上传在缓冲请求体前设置限制，下载按并发预算使用返回缓冲。按接口合同处理 `InvalidInput`、`FileTooLarge`、`NotFound` 和服务商错误。读取缺失对象返回 `NotFound`，删除缺失对象按已删除处理。
4. 用隔离的本地目录、真实桶或同协议测试服务验证写入、读回和删除。覆盖重复删除、越域访问、非法键和超限读写，核对被拒绝的写入保留原对象。使用云端存储时验证服务商失败，并记录实际目标服务、凭据授权范围和 HTTPS 结果。
5. 文件超过当前单对象缓冲入口限制，或业务要求直传、分片续传时，先核对 `Operator` 的流式读写与签名入口，以及实际提供方的分片能力。业务保留授权上传会话、完整性校验、可重试完成及孤立分片清理。 [大文件直传与分片续传](references/multipart-transfer.md)

## 私有桶的业务接入

以下方案按项目需要实现，模板只提供基础对象操作。

- [私有对象与业务引用](references/private-objects.md)　区分共享附件和独享制品，处理并发创建、回读校验及提交结果不明。
- [附件迁移与版本化资源部署](references/attachment-migration.md)　先复制验证，再切引用或切目录，保留回退路径。
- [预签名下载与 API 代理](references/signed-downloads.md)　选择短时直连或逐次核权，验证凭据刷新、分段下载与撤回。
