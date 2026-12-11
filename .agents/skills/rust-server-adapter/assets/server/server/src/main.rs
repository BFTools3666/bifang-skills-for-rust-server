#![cfg_attr(feature = "mq-rocketmq", recursion_limit = "256")]

use std::{io, net::SocketAddr};

use axum::{Json, Router, body::Bytes, http::header, response::Html, routing::get};
use bifang_example_server::settings::Settings;
use serde::Serialize;
use serde_json::json;
use tokio::net::TcpListener;
use utoipa::{OpenApi, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

#[cfg(feature = "graphql")]
mod graphql;
#[cfg(feature = "grpc")]
mod grpc;
mod http_baseline;
#[cfg(feature = "sse")]
mod sse;
#[cfg(feature = "websocket")]
mod websocket;

const DEFAULT_LISTEN_ADDR: &str = "127.0.0.1:8080";
const LIVENESS_PATH: &str = "/healthz";
const HEALTH_CHECK_PATH: &str = "/api/v1/system/health-check";
const OPENAPI_PATH: &str = "/openapi.json";
const SCALAR_SCRIPT_PATH: &str = "/docs/scalar.js";

#[cfg(any(
    feature = "websocket",
    feature = "sse",
    feature = "graphql-subscription"
))]
#[derive(Clone)]
struct ProtocolShutdown(tokio::sync::watch::Receiver<bool>);

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let settings = Settings::from_env()?;
    let address = settings
        .listen_addr
        .as_deref()
        .unwrap_or(DEFAULT_LISTEN_ADDR);
    let address = address.parse::<SocketAddr>().map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid BIFANG_LISTEN_ADDR: {error}"),
        )
    })?;
    let uses_external_infrastructure = cfg!(any(
        feature = "postgres",
        feature = "mysql",
        feature = "mongo",
        feature = "cache-redis",
        feature = "mq-rabbitmq",
        feature = "mq-kafka",
        feature = "mq-nats",
        feature = "mq-rocketmq",
        feature = "storage-s3",
        feature = "storage-aliyun",
        feature = "storage-cos",
    ));
    if uses_external_infrastructure && settings.package_smoke.as_deref() == Some("1") {
        if !address.ip().is_loopback() || address.port() != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "archive smoke needs a dynamic loopback address",
            )
            .into());
        }
        let listener = TcpListener::bind(address).await?;
        eprintln!("listening on {}", listener.local_addr()?);
        axum::serve(listener, health_routes())
            .with_graceful_shutdown(shutdown_signal()?)
            .await?;
        return Ok(());
    }

    #[cfg(feature = "provider-tls")]
    bifang_example_server::initialize_tls();
    let _logging = http_baseline::Logging::init(&settings)?;
    let listener = TcpListener::bind(address).await?;
    #[cfg(feature = "grpc")]
    let grpc_listener = grpc::bind(&settings).await?;
    let shutdown = shutdown_signal()?;
    let router =
        configure_infrastructure(http_baseline::configure(app(), &settings)?, &settings).await?;
    #[cfg(any(
        feature = "mq-rabbitmq",
        feature = "mq-kafka",
        feature = "mq-nats",
        feature = "mq-rocketmq"
    ))]
    let queue = bifang_example_server::message_queue::connect(&settings).await?;
    #[cfg(any(
        feature = "mq-rabbitmq",
        feature = "mq-kafka",
        feature = "mq-nats",
        feature = "mq-rocketmq"
    ))]
    let router = router.layer(axum::Extension(queue.clone()));
    #[cfg(any(
        feature = "websocket",
        feature = "sse",
        feature = "grpc",
        feature = "graphql-subscription"
    ))]
    let (signal, receiver) = tokio::sync::watch::channel(false);
    #[cfg(any(
        feature = "websocket",
        feature = "sse",
        feature = "graphql-subscription"
    ))]
    let router = router.layer(axum::Extension(ProtocolShutdown(receiver.clone())));
    #[cfg(all(
        not(feature = "grpc"),
        any(
            feature = "websocket",
            feature = "sse",
            feature = "graphql-subscription"
        )
    ))]
    drop(receiver);
    #[cfg(any(
        feature = "websocket",
        feature = "sse",
        feature = "grpc",
        feature = "graphql-subscription"
    ))]
    let shutdown = async move {
        shutdown.await;
        signal.send_replace(true);
    };
    eprintln!("listening on {}", listener.local_addr()?);
    let http = axum::serve(listener, router).with_graceful_shutdown(shutdown);
    #[cfg(feature = "grpc")]
    let served = {
        eprintln!("gRPC listening on {}", grpc_listener.local_addr()?);
        tokio::try_join!(async { http.await }, grpc::serve(grpc_listener, receiver)).map(|_| ())
    };
    #[cfg(not(feature = "grpc"))]
    let served = http.await;
    #[cfg(any(
        feature = "mq-rabbitmq",
        feature = "mq-kafka",
        feature = "mq-nats",
        feature = "mq-rocketmq"
    ))]
    let closed = queue.close().await;
    served?;
    #[cfg(any(
        feature = "mq-rabbitmq",
        feature = "mq-kafka",
        feature = "mq-nats",
        feature = "mq-rocketmq"
    ))]
    closed.map_err(anyhow::Error::from_boxed)?;
    Ok(())
}

#[allow(
    unused_variables,
    reason = "settings are read only by the enabled infrastructure features"
)]
async fn configure_infrastructure(router: Router, settings: &Settings) -> anyhow::Result<Router> {
    #[cfg(any(feature = "postgres", feature = "mysql"))]
    let router = router.layer(axum::Extension(
        bifang_example_server::sql_database::connect(settings).await?,
    ));
    #[cfg(feature = "mongo")]
    let router = router.layer(axum::Extension(
        bifang_example_server::mongo_database::connect(settings).await?,
    ));
    #[cfg(feature = "cache-redis")]
    let router = router.layer(axum::Extension(std::sync::Arc::new(
        bifang_example_server::cache::Cache::connect(settings).await?,
    )));
    #[cfg(all(feature = "cache-memory", not(feature = "cache-redis")))]
    let router = router.layer(axum::Extension(std::sync::Arc::new(
        bifang_example_server::cache::Cache::memory(),
    )));
    #[cfg(any(
        feature = "storage-local",
        feature = "storage-s3",
        feature = "storage-aliyun",
        feature = "storage-cos"
    ))]
    let router = router.layer(axum::Extension(
        bifang_example_server::object_storage::ObjectStorage::from_settings(settings)?,
    ));
    Ok(router)
}

/// Generates the OpenAPI 3.1 document from the annotated handlers.
#[derive(OpenApi)]
struct ApiDoc;

#[derive(Serialize, ToSchema)]
struct Health {
    #[schema(example = "ok")]
    status: &'static str,
    version: &'static str,
}

fn health_api() -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(liveness))
        .routes(routes!(health_check))
}

fn health_routes() -> Router {
    health_api().into()
}

fn app() -> Router {
    let api = OpenApiRouter::with_openapi(ApiDoc::openapi()).merge(health_api());
    #[cfg(feature = "graphql")]
    let api = api.merge(graphql::router());
    #[cfg(feature = "websocket")]
    let api = api.merge(websocket::router());
    #[cfg(feature = "sse")]
    let api = api.merge(sse::router());
    let (router, mut openapi) = api.split_for_parts();
    // Omit the package metadata fields Cargo leaves empty.
    openapi
        .info
        .description
        .take_if(|description| description.is_empty());
    openapi
        .info
        .license
        .take_if(|license| license.name.is_empty());
    let openapi = Json(openapi);
    let docs = scalar_api_reference::scalar_html(
        &json!({ "url": OPENAPI_PATH, "agent": { "disabled": true } }),
        Some(SCALAR_SCRIPT_PATH),
    );
    let scalar_script = Bytes::from(
        scalar_api_reference::get_asset("scalar.js").expect("Scalar ships its JavaScript bundle"),
    );
    router
        .route(OPENAPI_PATH, get(move || async move { openapi }))
        .route("/docs", get(move || async { Html(docs) }))
        .route(
            SCALAR_SCRIPT_PATH,
            get(move || async {
                (
                    [(header::CONTENT_TYPE, "application/javascript")],
                    scalar_script,
                )
            }),
        )
}

fn service_health() -> Json<Health> {
    Json(Health {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
    })
}

#[utoipa::path(
    get,
    path = LIVENESS_PATH,
    operation_id = "liveness",
    summary = "Liveness",
    responses((status = 200, description = "Service is running", body = Health))
)]
async fn liveness() -> Json<Health> {
    service_health()
}

#[utoipa::path(
    get,
    path = HEALTH_CHECK_PATH,
    operation_id = "healthCheck",
    summary = "System health check",
    responses((status = 200, description = "Service is running", body = Health))
)]
async fn health_check() -> Json<Health> {
    service_health()
}

fn shutdown_signal() -> io::Result<impl Future<Output = ()>> {
    #[cfg(unix)]
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    Ok(async move {
        #[cfg(unix)]
        tokio::select! {
            result = tokio::signal::ctrl_c() => {
                if let Err(error) = result {
                    eprintln!("failed to listen for Ctrl-C: {error}");
                    terminate.recv().await;
                }
            }
            _ = terminate.recv() => {}
        }
        #[cfg(not(unix))]
        if let Err(error) = tokio::signal::ctrl_c().await {
            eprintln!("failed to listen for Ctrl-C: {error}");
            std::future::pending::<()>().await;
        }
    })
}

#[cfg(test)]
mod tests {
    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode, header::CONTENT_TYPE},
    };
    use tower::ServiceExt;

    use super::{OPENAPI_PATH, app};

    #[tokio::test]
    async fn health_routes_expose_status_and_package_version() {
        for route in ["/healthz", "/api/v1/system/health-check"] {
            let response = app()
                .oneshot(
                    Request::builder()
                        .uri(route)
                        .body(Body::empty())
                        .expect("valid health route"),
                )
                .await
                .expect("router is infallible");
            assert_eq!(response.status(), StatusCode::OK, "{route}");
            assert_eq!(
                response.headers()[CONTENT_TYPE],
                "application/json",
                "{route}"
            );
            let body = to_bytes(response.into_body(), 1024)
                .await
                .expect("read health response");
            let expected = format!(
                r#"{{"status":"ok","version":"{}"}}"#,
                env!("CARGO_PKG_VERSION")
            );
            assert_eq!(body, expected.as_str(), "{route}");
        }
    }

    #[tokio::test]
    async fn openapi_describes_the_service_health_routes() {
        let response = app()
            .oneshot(
                Request::builder()
                    .uri(OPENAPI_PATH)
                    .body(Body::empty())
                    .expect("valid OpenAPI route"),
            )
            .await
            .expect("router is infallible");
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[CONTENT_TYPE], "application/json");
        let body = to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("read OpenAPI response");
        let document: serde_json::Value =
            serde_json::from_slice(&body).expect("valid OpenAPI JSON");
        assert_eq!(document["info"]["version"], env!("CARGO_PKG_VERSION"));
        for route in ["/healthz", "/api/v1/system/health-check"] {
            assert_eq!(
                document["paths"][route]["get"]["responses"]["200"]["content"]["application/json"]
                    ["schema"]["$ref"],
                "#/components/schemas/Health"
            );
        }
        assert_eq!(document["openapi"], "3.1.0");
        assert!(document["info"].get("license").is_none());
        assert!(document["components"]["schemas"]["Health"].is_object());
        let protocol_operations: &[(&str, &str)] = &[
            #[cfg(feature = "graphql")]
            ("/graphql", "post"),
            #[cfg(feature = "graphql-subscription")]
            ("/graphql/ws", "get"),
            #[cfg(feature = "websocket")]
            ("/ws", "get"),
            #[cfg(feature = "sse")]
            ("/sse", "get"),
        ];
        for (route, method) in protocol_operations {
            assert!(
                document["paths"][route][method]["responses"].is_object(),
                "{method} {route}"
            );
        }
    }

    #[tokio::test]
    async fn scalar_serves_its_page_and_script_from_the_service() {
        let router = app();
        let page = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/docs")
                    .body(Body::empty())
                    .expect("valid documentation route"),
            )
            .await
            .expect("router is infallible");
        assert_eq!(page.status(), StatusCode::OK);
        assert_eq!(page.headers()[CONTENT_TYPE], "text/html; charset=utf-8");
        let body = to_bytes(page.into_body(), 8192)
            .await
            .expect("read Scalar HTML");
        let html = std::str::from_utf8(&body).expect("valid Scalar HTML");
        assert!(html.contains("Scalar.createApiReference"));
        assert!(html.contains(OPENAPI_PATH));
        assert!(html.contains(r#"src="/docs/scalar.js""#));

        let script = router
            .oneshot(
                Request::builder()
                    .uri("/docs/scalar.js")
                    .body(Body::empty())
                    .expect("valid script route"),
            )
            .await
            .expect("router is infallible");
        assert_eq!(script.status(), StatusCode::OK);
        assert_eq!(script.headers()[CONTENT_TYPE], "application/javascript");
    }

    #[tokio::test]
    async fn unknown_route_is_not_successful() {
        let response = app()
            .oneshot(
                Request::builder()
                    .uri("/unknown")
                    .body(Body::empty())
                    .expect("valid request"),
            )
            .await
            .expect("router is infallible");
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
}
