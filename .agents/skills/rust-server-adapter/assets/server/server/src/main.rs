use std::{env, error::Error, io, net::SocketAddr};

use axum::{Router, http::header, routing::get};
use tokio::net::TcpListener;

const DEFAULT_LISTEN_ADDR: &str = "127.0.0.1:8080";
const HEALTH_BODY: &str = concat!(
    r#"{"status":"ok","version":""#,
    env!("CARGO_PKG_VERSION"),
    r#""}"#
);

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
    eprintln!("listening on {}", listener.local_addr()?);
    axum::serve(listener, app())
        .with_graceful_shutdown(shutdown)
        .await?;
    Ok(())
}

fn app() -> Router {
    Router::new()
        .route("/healthz", get(health))
        .route("/api/v1/system/health-check", get(health))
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

    use super::app;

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
