# Rust Server 的 WebSocket、SSE 与 Scalar

## WebSocket

- 在实际 Axum 路由处理握手。业务连接在升级前核对身份、作用域和适用的浏览器 Origin。每条消息按合同解析和授权，在作用域变更或撤权后关闭旧连接。根据载荷设定帧、消息和发送队列上限，协议错误、慢消费者及并发上限按项目合同处理。 [Axum WebSocketUpgrade](https://docs.rs/axum/0.8.9/axum/extract/ws/struct.WebSocketUpgrade.html)
- 确定心跳、空闲超时、关闭和重连语义。关闭、传输失败和服务退出都应释放订阅、会话与任务。说明重连后是重新握手并读取快照，还是按已确认的游标重放。基线的文本 `ping` / `pong` 用于验证收发，业务心跳与 WebSocket Ping/Pong 控制帧分别处理。
- 验收启动真实回环服务，用项目采用的 WebSocket 客户端完成升级、收发和关闭。覆盖协议禁用、授权拒绝、超限消息、断线重连及服务退出清理。经过部署代理时复测公开路径、升级头、TLS 和空闲超时。 [NGINX WebSocket 代理](https://nginx.org/en/docs/http/websocket.html)

## SSE

- 用 Axum `Sse` 返回 `text/event-stream`，装配已校验的身份和事件作用域。约定事件名、数据格式、心跳和流终止条件。限制每个订阅的缓冲。客户端断开或服务退出时释放源订阅及任务。 [Axum SSE 实现](https://github.com/tokio-rs/axum/blob/axum-v0.8.9/axum/src/response/sse.rs)
- 有持久重放时，明确事件 ID、`Last-Event-ID`、保留窗口和游标失效时的快照恢复。只提供实时事件时，重连通过独立接口重新读取快照。浏览器接入按实际客户端验证认证、CORS 和重连。 [HTML SSE 规范](https://html.spec.whatwg.org/multipage/server-sent-events.html)
- 用有超时的真实 HTTP 客户端验证首条事件在连接结束前收到，后续事件能独立到达。按所选能力检查禁用与授权拒绝、断开清理和约定的续读或重取快照。经过部署代理时复测增量传输、代理缓冲和读超时。 [NGINX 代理缓冲](https://nginx.org/en/docs/http/ngx_http_proxy_module.html#proxy_buffering)

## Scalar 和 OpenAPI

- `/docs` 提供 Scalar 页面，`/openapi.json` 提供 HTTP 合同。按服务已声明的 OpenAPI 版本维护实际 method、path、认证、参数、状态码和响应结构。SSE 描述 `text/event-stream`；WebSocket 消息格式、关闭码与重连由项目的协议合同单独描述。
- 启动实际服务验证页面及随包脚本可加载、合同可解析、已启用路径可见、关闭的可选入口缺席。用浏览器验证许可的「试用」操作，已有服务沿用约定的文档访问控制。 [Scalar 的 Axum 接入](https://scalar.com/products/api-references/integrations/rust/axum) · [OpenAPI 规范](https://spec.openapis.org/oas/latest.html)
