# 本地 Redis 联调

需要验证 Rust 服务的共享缓存、库号隔离或 TTL 时，用[独立脚本](../scripts/setup-local-redis.mjs)启动 Redis 7。先查项目现有开发实例。内存缓存项目可单独做实验，不会自动改成 Redis。

## 创建和复用

复制 `setup-local-redis.mjs` 到自己的开发目录。宿主机只需 Node.js 和支持 BuildKit、`--wait` 与 `start_interval` 的本机 Docker Compose。首次构建需要拉取固定摘要的 Redis 和 Ruby 镜像，Ruby 仅在初始化容器内生成证书及密码。后续命令在同一目录执行。

```sh
node setup-local-redis.mjs myapp-dev 16379 0
node setup-local-redis.mjs myapp-dev check
node setup-local-redis.mjs myapp-dev cli PING
node setup-local-redis.mjs myapp-dev down
node setup-local-redis.mjs myapp-dev up
```

- 首次传项目名、本机端口和可选库号。项目名用 1 至 40 位小写字母、数字或内嵌短横线。端口范围 1024 至 65535，库号 0 至 63，默认 0。多个项目分开取名和选端口。
- 脚本拒绝远端 TCP/SSH Docker、同名目录和已有的 Compose 项目容器或卷。初次创建和 `up` 会自检 TLS、认证、PING、临时键读写、删除与过期。失败后排查端口和镜像，再用原项目名执行 `up`。保留生成的 `local-redis-myapp-dev/`，`down` 停容器并保留 AOF 数据和凭据卷。
- 仅映射 `127.0.0.1:16379`。宿主机密码和信任根为生成目录下的 `private/redis-password` 和 `private/redis-ca.crt`。不要打印连接串、提交凭据或把 CA 加入系统。容器客户端加入 `local-redis-myapp-dev_default` 网络后连 `redis-myapp-dev:6379`，单独只读挂载客户端文件。

## Rust 客户端

Rust Server 选 `serverCache = "redis"`。用子进程注入本机配置，例如在脚本所在目录运行下列命令，按项目调整清单路径。

```sh
node setup-local-redis.mjs myapp-dev run cargo run --manifest-path server/Cargo.toml
```

`run` 在子进程里设置 `BIFANG_REDIS_URL`（`rediss://`、默认用户、随机密码及库号）和 `BIFANG_REDIS_CA_FILE`，同时提供 `REDIS_HOST`、`REDIS_PORT`、`REDIS_DB`、`REDIS_USERNAME`、`REDIS_PASSWORD`、`REDIS_TLS`、`REDIS_CA_FILE`。沿用项目独立的 `BIFANG_REDIS_KEY_PREFIX`。

模板默认只读 URL，需要给开发配置接入本地 CA。仅在明确的本地模式且连接目标为本机时，给 redis-rs 的 Rustls 客户端提供该 CA。用以下代码替换开发分支中的 `Client::open`，然后沿用已有连接管理器。

```rust
let ca = std::fs::read(std::env::var("BIFANG_REDIS_CA_FILE")?)?;
let client = redis::Client::build_with_tls(
    std::env::var("BIFANG_REDIS_URL")?,
    redis::TlsCertificates { client_tls: None, root_cert: Some(ca) },
)?;
let mut connection = client.get_connection_manager().await?;
```

用服务自己的客户端验证选库、写入、过期和删除，再用错误 CA 或密码确认建连失败。证书到期前一天起可用 `up` 重建并重新读取客户端文件。保留证书链和主机校验，连接失败时停止，不切到生产地址。
