# 批量 API 与请求内查询合并

一次展示多项资料、聚合列表关联数据，或对一组资源执行业务动作时，先明确调用方需要一次 HTTP 往返、减少下游查询还是保证一组写入结果。远端列表与带业务条件的读取按已有 GraphQL Query 合同，按 ID 定位的单资源详情及写入沿用 REST。已有消费者继续使用原入口，新增批量合同在接口评审时确认。 [GraphQL 与 REST 边界](../../rust-server-graphql/SKILL.md) · [API 契约与客户端兼容](http-protocols.md#api-契约与客户端兼容)

- 限制输入项数、请求体、响应大小、并发及总耗时。请求内合并相同授权范围的等价查询，优先使用目标存储支持的集合查询。需要多个下游调用时共享请求预算并限制并发。GraphQL resolver 按项目实际装配使用请求内加载器，键匹配资源与权限范围。正反缓存结果只在所属授权上下文复用。 [请求预算与背压](../../rust-server-http-middleware/references/request-resilience.md)
- 批量读取约定输入顺序或稳定排序、重复标识、缺失与无权资源、以及单项失败如何映射。逐项校验资源和租户范围。以隐藏资源存在性为要求时，各项返回一致的不可见结果。批量写入在合同上选定整批原子提交或逐项处理，明确逐项结果、关联标识，以及失败或结果未知后的重放范围。 [写入幂等与结果恢复](../../rust-server-persistence/references/write-consistency.md) · [HTTP 幂等语义](https://www.rfc-editor.org/rfc/rfc9110.html#section-9.2.2)
- 业务需要大量记录、文件产物或跨请求恢复时，按当前后台任务合同返回任务及状态入口。 [后台任务与可靠投递](../../rust-server-message-queue/references/reliable-delivery.md)

用实际装配的服务验证输入顺序、重复项、缺失项、跨租户项和超过预算时的结果。核对目标数据库或下游的调用次数，覆盖部分失败或整批回滚，并测试未知结果后的重放。用旧消费者复跑单项请求。学习例 `api-02-api-batching` 只合并 HTTP 往返，后端仍按输入并发模拟查询，真实查询次数与连接预算需要另验。
