---
name: rust-server-object-storage
description: 为 Rust Server 用 OpenDAL 接入 S3 兼容存储、阿里云 OSS 或腾讯云 COS，处理授权域内的对象读写、删除和部署验收。
---

# Rust Server 对象存储

1. 核对服务成员的 `serverStorage` 选型和 `storage-s3`、`storage-aliyun` 或 `storage-cos` feature。创建时默认关闭。端点、桶、区域和凭据的配置见[基础设施指南](../rust-server-adapter/references/infrastructure.md#数据库缓存与对象存储)。启动阶段用 `ObjectStorage::from_env()` 建立客户端，目标桶的权限和连通性通过实际对象操作验证。
2. 从 `Extension<object_storage::ObjectStorage>` 取得客户端。通过真实鉴权上下文确定单段 `scope`，在该作用域内使用相对 `key` 调用 `put`、`get`、`delete`。`scope` 最长 128 字节，完整的 `scope/key` 最长 1023 字节。每段只允许 ASCII 字母、数字、点、下划线和连字符，拒绝空段、`.` 和 `..`。上传下载路由及授权由业务实现。写入会替换同键对象，覆盖敏感场景用唯一键或业务版本控制。
3. 单对象读写上限为 16 MiB。HTTP 上传在缓冲请求体前设置限制，下载按并发预算使用返回缓冲。按接口合同处理 `InvalidInput`、`FileTooLarge`、`NotFound` 和服务商错误。读取缺失对象返回 `NotFound`，删除缺失对象按已删除处理。
4. 用隔离的真实桶或同协议测试服务验证写入、读回和删除。覆盖重复删除、越域访问、非法键、超限读写和服务商失败，核对被拒绝的写入保留原对象。部署验收记录实际目标服务、凭据授权范围和 HTTPS 结果。
