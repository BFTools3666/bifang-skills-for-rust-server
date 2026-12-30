# Rust Server 的 HTTP 协议、API 文档与兼容

HEAD 与 GET 的正文及长度对照见 [HEAD 响应与表示长度](head-content-length.md)。

## WebSocket

- 在实际 Axum 路由处理握手。业务连接在升级前核对身份、作用域和适用的浏览器 Origin。每条消息按合同解析和授权，在作用域变更或撤权后关闭旧连接。根据载荷设定帧、消息和发送队列上限，协议错误、慢消费者及并发上限按项目合同处理。 [Axum WebSocketUpgrade](https://docs.rs/axum/0.8.9/axum/extract/ws/struct.WebSocketUpgrade.html)
- 确定心跳、空闲超时、关闭和重连语义。关闭、传输失败和服务退出都应释放订阅、会话与任务。说明重连后是重新握手并读取快照，还是按已确认的游标重放。基线的文本 `ping` / `pong` 用于验证收发，业务心跳与 WebSocket Ping/Pong 控制帧分别处理。
- 验收启动真实回环服务，用项目采用的 WebSocket 客户端完成升级、收发和关闭。覆盖协议禁用、授权拒绝、超限消息、断线重连及服务退出清理。经过部署代理时复测公开路径、升级头、TLS 和空闲超时。 [NGINX WebSocket 代理](https://nginx.org/en/docs/http/websocket.html)

## SSE

- 用 Axum `Sse` 返回 `text/event-stream`，装配已校验的身份和事件作用域。约定事件名、数据格式、心跳和流终止条件。限制每个订阅的缓冲。客户端断开或服务退出时释放源订阅及任务。 [Axum SSE 实现](https://github.com/tokio-rs/axum/blob/axum-v0.8.9/axum/src/response/sse.rs)
- 有持久重放时，明确事件 ID、`Last-Event-ID`、保留窗口和游标失效时的快照恢复。只提供实时事件时，重连通过独立接口重新读取快照。浏览器接入按实际客户端验证认证、CORS 和重连。 [HTML SSE 规范](https://html.spec.whatwg.org/multipage/server-sent-events.html)
- 用有超时的真实 HTTP 客户端验证首条事件在连接结束前收到，后续事件能独立到达。按所选能力检查禁用与授权拒绝、断开清理和约定的续读或重取快照。经过部署代理时复测增量传输、代理缓冲和读超时。 [NGINX 代理缓冲](https://nginx.org/en/docs/http/ngx_http_proxy_module.html#proxy_buffering)

## GraphQL Subscription

- 可选订阅通过 `GET /graphql/ws` 升级为 WebSocket，使用 `graphql-transport-ws` 子协议。默认的查询在 `POST /graphql`，两个入口分别验收。
- 用 `subscription { health { status version } }` 验证订阅。连接初始化后应能收到首条数据，之后约每 5 秒收到一条，服务关闭时结束。接入业务订阅后验证连接身份、订阅授权、断开与重连，并通过目标代理验证升级和空闲超时。

## Scalar 和 OpenAPI

- `/docs` 提供 Scalar 页面，`/openapi.json` 提供 HTTP 合同。新项目的合同由 `utoipa` 从处理函数注解和 `ToSchema` 类型生成，路由经 `utoipa-axum` 的 `OpenApiRouter` 注册，避免手写合同与实际路由分叉。按服务已声明的 OpenAPI 版本维护实际 method、path、认证、参数、状态码和响应结构。SSE 描述 `text/event-stream`；WebSocket 消息格式、关闭码与重连由项目的协议合同单独描述。
- 启动实际服务验证页面及随包脚本可加载、合同可解析、已启用路径可见、关闭的可选入口缺席。用浏览器验证许可的「试用」操作，已有服务沿用约定的文档访问控制。 [Scalar 的 Axum 接入](https://scalar.com/products/api-references/integrations/rust/axum) · [OpenAPI 规范](https://spec.openapis.org/oas/latest.html)

## API 契约与客户端兼容

Web、桌面、移动端和第三方依赖已发布的 API 时，为变更列出实际消费者、调用权限、请求和响应结构、字段含义、默认值、可空性、状态码、稳定错误码和重试约定。接口保留已有鉴权和错误语义。REST 路由、OpenAPI 和 Scalar 一起验收。涉及 GraphQL 时同时核对实际 SDL、已有查询和 typed client。

- 按实际消费者判断兼容性。例如订单查询增加可选字段时，用旧客户端或固定解析夹具验证它接受未知字段。枚举新增取值、字段从可空变必填、时间格式、排序和分页含义变化，都需要对应兼容性判断。
- 需要破坏性变更时，约定并行版本、兼容转换或受控切换的窗口。写明旧客户端的最低支持版本、切换负责人、流量或迁移完成证据及退役条件。旧入口在承诺窗口内继续提供原有合同。
- 实际启动服务，验收成功、校验失败、权限拒绝和适用的重复请求。检查客户端读取稳定错误码并遵循重试约定。对变更的 API，用旧消费者复跑关键请求并解析响应，再验证新消费者的新增行为。跨端改动走实际前端适配层。

并存路由本身只提供演进机制；项目发布是否兼容由真实消费者、访问权限和合同测试决定。
