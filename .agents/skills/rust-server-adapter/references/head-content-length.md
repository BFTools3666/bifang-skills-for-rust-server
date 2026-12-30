# HEAD 响应与表示长度

先确认请求成功且 HEAD 与 GET 选择了相同表示，包括内容编码。HEAD 没有正文，若提供 `Content-Length`，它表示对应 GET 将发送的内容字节数。协议解析失败时保留错误。不要用接收字节数或默认值 0 填补缺失的头。 [RFC 9110 §8.6](https://www.rfc-editor.org/rfc/rfc9110.html#section-8.6)

使用 `reqwest` 时，读取 `response.headers().get(reqwest::header::CONTENT_LENGTH)`。`response.content_length()` 返回的是正文大小提示，不能用来判断长度头是否存在。用 `Option<u64>` 区分已知长度和未知长度，数值超出可表示范围时显式处理。[reqwest Response](https://docs.rs/reqwest/latest/reqwest/struct.Response.html#method.content_length)

用回环服务验证下面四种 200 响应。

| 方法 | Content-Length | 收到的正文 | 长度信息 |
| --- | --- | --- | --- |
| HEAD | `3` | 无 | `Some(3)` |
| HEAD | `0` | 无 | `Some(0)` |
| HEAD | 缺失 | 无 | `None` |
| GET | `3` | `abc` | `Some(3)` |
