---
name: rust-server-app-update
description: 在 Rust 服务的 Axum 路由、配置和存储入口实现应用更新、整包上传和 OTA 查询，并验证部署链路和公开信任材料。
---

# Rust 应用更新服务

依据 [应用更新与整包升级 SOP](https://github.com/BFTools3666/bifang-harness/blob/main/WORKFLOWS.md#应用更新与整包升级) 复核项目的协议、Axum 路由和 Tower 层。先通过现有认证与资源授权，再读取 multipart 请求体。核对网关、路由和 multipart 提取器各自的上限，按项目配置限制请求与文件、以流式暂存计算字节数和摘要，检查平台、格式、渠道和版本后才提交草稿。发布、撤回、恢复引用同一持久状态与审计记录。

无签名或无构建回执的整包可以按上述校验上传。记录实际签名状态，有回执时核对其摘要、平台和版本与上传制品，产品或分发平台明确规定的要求在对应阶段单独执行。已出现的签名要用实际发行证书或验证材料校验，清单签名与 OTA 信任各自核查。

按首发整包的协议校验查询，区分安装的宿主与正在运行的构建。按应用、渠道、平台和架构限定候选。OTA 要求取自已验签制品，按请求逐一核对运行时、模块和组件。允许按摘要缓存制品要求，不能跨宿主复用决策。强更发布前验证每个目标都有可执行的升级路径。发布与撤回同步更新制品和策略的可见性，防止缓存继续返回已撤回的更新。

按 [OTA 分发策略与宿主筛选](references/ota-distribution.md) 逐目标核对候选、强更优先级和历史构建号。制作增量补丁时，按客户端所需的字节表示判断[增量补丁能否复用基线](references/ota-distribution.md#增量补丁复用基线)，签发清单前回放验证。

本地上传存储复用 Rust 服务文件操作的目录创建和暂存入口，并验收首次有权限上传。 [Rust 服务文件操作](https://github.com/BFTools3666/bifang-skills-for-rust-server/blob/main/.agents/skills/rust-server-file-operations/SKILL.md) · [上传文件的存储目录](https://github.com/BFTools3666/bifang-harness/blob/main/WORKFLOWS.md#上传文件的存储目录)

使用私有桶时，按[独享制品的写入与对账](../rust-server-object-storage/references/private-objects.md)处理上传批次。清单保留稳定下载入口，按客户端能力选择[预签名下载或 API 代理](../rust-server-object-storage/references/signed-downloads.md)。撤回验收区分新请求和先前已签发的地址。

若服务读取公开验证文件，配置 [随包公开验证材料](https://github.com/BFTools3666/bifang-skills-for-release/blob/main/.agents/skills/bifang-release-workflow/references/public-verification.md)。以 `rust-server.package` 从 Harness 构建，验收 ZIP 内路径、内容摘要与公开指纹并随二进制解包部署。通过实际运行配置让服务读取这些文件，记录其生效来源。回环健康检查提供归档启动证据，外部依赖、上传请求和公网路由验证各自记录。

演练复用实际中间件和路由，验证无签名及无回执上传、草稿隔离、发布、客户端查询、下载、验签和撤回或恢复。用请求 ID、HTTP 状态和对应进程日志定位网关、路由限额、配置、校验、存储或应用错误。分别记录无更新、服务故障、服务端下发、客户端暂存和设备激活结果。
