# 用 Docker 启动本地阿里云 OSS 模拟器

需要在本地验证 Rust 服务的 OSS 接口时，使用[独立脚本](../scripts/setup-local-oss.mjs)启动 [aliyun/oss-emulator](https://github.com/aliyun/oss-emulator)。模拟器允许匿名访问，仅用于隔离测试数据。云端签名、RAM 权限、IP 白名单和真实地域需要另行验收。

## 创建和复用

复制 `setup-local-oss.mjs` 到自己的开发目录。宿主机只需 Node.js 和支持 BuildKit、`--wait` 与 `start_interval` 的本机 Docker Compose。首次构建需要访问镜像仓库、GitHub 和 RubyGems。脚本固定镜像、模拟器源码和依赖摘要，Ruby 仅在容器中运行。

```sh
node setup-local-oss.mjs myapp-dev 19444
node setup-local-oss.mjs myapp-dev check
node setup-local-oss.mjs myapp-dev down
node setup-local-oss.mjs myapp-dev up
```

- 首次传本地桶名和本机端口。桶名用 3 至 63 位小写字母、数字或内嵌短横线，端口范围 1024 至 65535。不同项目分开取名和选端口。脚本拒绝远端 TCP/SSH Docker、同名目录和已有的 Compose 项目容器或卷。
- 首次和 `up` 自动建桶并自检。检查 HTTPS、地域、按桶域名上传、HEAD、下载比对、范围读取、列举、删除和删除后 404。只用唯一的临时对象。模拟器的地域查询可在桶缺失时成功，建桶判断使用列表请求。
- 保留生成的 `local-oss-myapp-dev/`，后续命令在原工作目录执行。`down` 保留对象卷和证书卷。首次启动失败时排查端口及下载，恢复后用 `up` 重试。证书临近到期时执行 `down`、`up` 后重新加载 CA。

## Rust 客户端

Rust Server 选 `serverStorage = "aliyun"`。在脚本所在目录运行下列命令，按项目调整清单路径。

```sh
node setup-local-oss.mjs myapp-dev run cargo run --manifest-path server/Cargo.toml
```

`run` 仅为子进程设置 `BIFANG_STORAGE_ENDPOINT=https://oss.localhost:19444`、`BIFANG_STORAGE_BUCKET=myapp-dev`、`BIFANG_STORAGE_REGION=cn-hangzhou`、本地占位的 `BIFANG_STORAGE_ACCESS_KEY_ID` 和 `BIFANG_STORAGE_ACCESS_KEY_SECRET`，清除继承的 `BIFANG_STORAGE_SECURITY_TOKEN`。模拟器地域固定，独立于云端设置。

模板的 OpenDAL 连接需要为本机开发单独接入 `BIFANG_STORAGE_CA_FILE` 和域名解析。该变量指向 `local-oss-myapp-dev/local-oss-ca.crt`。仅在开发模式为此客户端加载本地 CA，使用 Rustls 校验证书链和主机名，禁用代理与外部重定向。OSS 使用虚拟主机寻址，将 `myapp-dev.oss.localhost` 在客户端解析到 `127.0.0.1`，保留端口、Host 和 TLS 主机名。容器客户端可加入 `local-oss-myapp-dev_default` 网络，用 `https://oss.localhost:8443` 和同一份只读 CA。

### OpenDAL 0.60 本地测试示例

模拟器原版会把桶域名 PUT 的对象键当成命令，流式 GET 还缺少内容长度。脚本在容器内将该桶的请求交给路径解析器，并补齐整段和范围响应的长度。这样可沿用 OpenDAL 默认的虚拟主机寻址。

以下示例只用于本机集成测试。沿用模板 `storage-aliyun` 的 OpenDAL 特性和 Rustls 初始化。测试代码直接使用其请求栈时，在工作区按锁文件声明 `opendal-http-transport-reqwest` 0.60 和 `reqwest` 0.13，关闭默认特性并启用 `rustls`，在测试成员的开发依赖中继承。保留服务现有的 `opendal::install_default()`。

```rust
use opendal::{HttpTransporter, Operator};
use opendal_http_transport_reqwest::ReqwestTransport;
use std::{env, fs};

let endpoint = env::var("BIFANG_STORAGE_ENDPOINT")?;
let bucket = env::var("BIFANG_STORAGE_BUCKET")?;
let url = reqwest::Url::parse(&endpoint)?;
assert_eq!(url.scheme(), "https");
assert_eq!(url.host_str(), Some("oss.localhost"));
let builder = opendal::services::Oss::default()
    .endpoint(&endpoint).bucket(&bucket)
    .disable_config_load().skip_signature();
let operator = Operator::new(builder)?;
let ca = fs::read(env::var("BIFANG_STORAGE_CA_FILE")?)?;
let host = format!("{bucket}.oss.localhost");
let http = reqwest::Client::builder()
    .no_proxy()
    .redirect(reqwest::redirect::Policy::none())
    .tls_certs_only([reqwest::Certificate::from_pem(&ca)?])
    .resolve(&host, ([127, 0, 0, 1], 0).into())
    .build()?;
let transport = HttpTransporter::new(ReqwestTransport::new(http));
let ctx = operator.context().with_http_transport(transport);
let operator = operator.with_context(ctx);
```

用该客户端对唯一测试键执行写入、读取比对和删除。仅在这个匿名模拟器测试里使用 `skip_signature()`。正式 OSS 保留签名，单独确认签名提供方已经配置。证书或主机名不匹配时停止，禁止回退到云端。不要把模拟器的 CA、占位凭据或域名映射带入生产。
