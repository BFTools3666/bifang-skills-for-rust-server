use std::{env, error::Error, io, net::SocketAddr};

use axum::{Json, Router, body::Bytes, http::header, response::Html, routing::get};
use serde_json::{Value, json};
use tokio::net::TcpListener;

#[cfg(feature = "graphql")]
mod graphql;
#[cfg(feature = "sse")]
mod sse;
#[cfg(feature = "websocket")]
mod websocket;

const DEFAULT_LISTEN_ADDR: &str = "127.0.0.1:8080";
const LIVENESS_PATH: &str = "/healthz";
const HEALTH_CHECK_PATH: &str = "/api/v1/system/health-check";
const OPENAPI_PATH: &str = "/openapi.json";
const SCALAR_SCRIPT_PATH: &str = "/docs/scalar.js";
const HEALTH_BODY: &str = concat!(
    r#"{"status":"ok","version":""#,
    env!("CARGO_PKG_VERSION"),
    r#""}"#
);

#[cfg(any(feature = "websocket", feature = "sse"))]
#[derive(Clone)]
struct ProtocolShutdown(tokio::sync::watch::Receiver<bool>);

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let address = match env::var("BIFANG_LISTEN_ADDR") {
        Ok(address) => address,
        Err(env::VarError::NotPresent) => DEFAULT_LISTEN_ADDR.to_owned(),
        Err(error) => return Err(error.into()),
    };
    let address = address.parse::<SocketAddr>().map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid BIFANG_LISTEN_ADDR: {error}"),
        )
    })?;
    let listener = TcpListener::bind(address).await?;
    let shutdown = shutdown_signal()?;
    let router = app();
    #[cfg(any(feature = "websocket", feature = "sse"))]
    let (router, shutdown) = {
        let (signal, receiver) = tokio::sync::watch::channel(false);
        let router = router.layer(axum::Extension(ProtocolShutdown(receiver)));
        let shutdown = async move {
            shutdown.await;
            signal.send_replace(true);
        };
        (router, shutdown)
    };
    eprintln!("listening on {}", listener.local_addr()?);
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown)
        .await?;
    Ok(())
}

fn app() -> Router {
    let docs = scalar_api_reference::scalar_html(
        &json!({ "url": OPENAPI_PATH, "agent": { "disabled": true } }),
        Some(SCALAR_SCRIPT_PATH),
    );
    let scalar_script = Bytes::from(
        scalar_api_reference::get_asset("scalar.js").expect("Scalar ships its JavaScript bundle"),
    );
    let router = Router::new()
        .route(LIVENESS_PATH, get(health))
        .route(HEALTH_CHECK_PATH, get(health))
        .route(OPENAPI_PATH, get(openapi))
        .route("/docs", get(move || async { Html(docs) }))
        .route(
            SCALAR_SCRIPT_PATH,
            get(move || async {
                (
                    [(header::CONTENT_TYPE, "application/javascript")],
                    scalar_script,
                )
            }),
        );
    #[cfg(feature = "graphql")]
    let router = router.merge(graphql::router());
    #[cfg(feature = "websocket")]
    let router = router.merge(websocket::router());
    #[cfg(feature = "sse")]
    let router = router.merge(sse::router());
    router
}

async fn openapi() -> Json<Value> {
    let health_operation = |operation_id, summary| {
        json!({
            "get": {
                "operationId": operation_id,
                "summary": summary,
                "responses": {
                    "200": {
                        "description": "Service is running",
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/Health" }
                            }
                        }
                    }
                }
            }
        })
    };
    let paths = json!({
        (LIVENESS_PATH): health_operation("liveness", "Liveness"),
        (HEALTH_CHECK_PATH): health_operation("healthCheck", "System health check")
    });
    #[cfg(any(feature = "graphql", feature = "websocket", feature = "sse"))]
    let paths = protocol_paths(paths);
    Json(json!({
        "openapi": "3.1.0",
        "info": {
            "title": env!("CARGO_PKG_NAME"),
            "version": env!("CARGO_PKG_VERSION")
        },
        "paths": paths,
        "components": {
            "schemas": {
                "Health": {
                    "type": "object",
                    "required": ["status", "version"],
                    "properties": {
                        "status": { "type": "string", "const": "ok" },
                        "version": { "type": "string" }
                    }
                }
            }
        }
    }))
}

#[cfg(any(feature = "graphql", feature = "websocket", feature = "sse"))]
fn protocol_paths(mut paths: Value) -> Value {
    #[cfg(feature = "graphql")]
    {
        paths[graphql::PATH] = json!({ "post": {
            "summary": "Execute a GraphQL query",
            "requestBody": {
                "required": true,
                "content": { "application/json": {
                    "schema": { "type": "object", "required": ["query"], "properties": {
                        "query": { "type": "string", "example": "{ health { status version } }" },
                        "operationName": { "type": "string" },
                        "variables": { "type": "object" }
                    } }
                } }
            },
            "responses": { "200": { "description": "GraphQL data or errors" } }
        } });
    }
    #[cfg(feature = "websocket")]
    {
        paths[websocket::PATH] = json!({ "get": {
            "summary": "Open a WebSocket connection",
            "description": "After connecting, send a text ping to receive a text pong.",
            "responses": { "101": { "description": "Switching protocols" } }
        } });
    }
    #[cfg(feature = "sse")]
    {
        paths[sse::PATH] = json!({ "get": {
            "summary": "Subscribe to service health events",
            "responses": { "200": {
                "description": "A stream of health events",
                "content": { "text/event-stream": { "schema": { "type": "string" } } }
            } }
        } });
    }
    paths
}

async fn health() -> ([(header::HeaderName, &'static str); 1], &'static str) {
    ([(header::CONTENT_TYPE, "application/json")], HEALTH_BODY)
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
        let body = to_bytes(response.into_body(), 8192)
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
