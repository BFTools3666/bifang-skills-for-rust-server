use std::{
    env, io,
    num::NonZeroU32,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    extract::{MatchedPath, Request, State},
    http::{HeaderName, HeaderValue, Method, StatusCode, Uri, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use serde_json::json;
use tower_http::{
    catch_panic::CatchPanicLayer,
    cors::CorsLayer,
    request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer},
    trace::TraceLayer,
};
use tracing_subscriber::{EnvFilter, fmt::writer::BoxMakeWriter};

const X_REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");
const X_LANG: HeaderName = HeaderName::from_static("x-lang");
const X_HTTP_REQUEST: HeaderName = HeaderName::from_static("x-http-request");
const X_AUTH_TOKEN: HeaderName = HeaderName::from_static("x-auth-token");
const LOG_OUTPUT: &str = "console";
const DEFAULT_DEV_CORS_ORIGINS: &str = "";

pub(crate) struct Logging {
    #[cfg(feature = "log-file")]
    _writer_guard: Option<tracing_appender::non_blocking::WorkerGuard>,
}

impl Logging {
    pub(crate) fn init() -> Result<Self, Box<dyn std::error::Error>> {
        let writer = BoxMakeWriter::new(io::stderr);

        #[cfg(feature = "log-file")]
        let (writer, _writer_guard) = if matches!(LOG_OUTPUT, "file" | "both") {
            use tracing_subscriber::fmt::writer::MakeWriterExt;

            let directory = env::var_os("BIFANG_LOG_DIR").unwrap_or_else(|| "logs".into());
            let appender = tracing_appender::rolling::Builder::new()
                .rotation(tracing_appender::rolling::Rotation::DAILY)
                .filename_prefix("server")
                .filename_suffix("log")
                .max_log_files(14)
                .build(directory)?;
            let (file, guard) = tracing_appender::non_blocking(appender);
            let writer = if LOG_OUTPUT == "both" {
                BoxMakeWriter::new(file.and(io::stderr))
            } else {
                BoxMakeWriter::new(file)
            };
            (writer, Some(guard))
        } else {
            (writer, None)
        };

        if !cfg!(feature = "log-file") && LOG_OUTPUT != "console" {
            return Err(io::Error::other("file logging requires the log-file feature").into());
        }

        let filter = match env::var("RUST_LOG") {
            Ok(value) => EnvFilter::try_new(value)?,
            Err(env::VarError::NotPresent) => EnvFilter::new("info"),
            Err(error) => return Err(error.into()),
        };
        let logger = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_writer(writer);
        match env::var("BIFANG_LOG_FORMAT") {
            Ok(value) if value == "json" => logger.json().try_init().map_err(io::Error::other)?,
            Ok(value) if value == "text" => logger
                .with_ansi(false)
                .try_init()
                .map_err(io::Error::other)?,
            Err(env::VarError::NotPresent) => logger
                .with_ansi(false)
                .try_init()
                .map_err(io::Error::other)?,
            _ => return Err(io::Error::other("BIFANG_LOG_FORMAT must be json or text").into()),
        };
        Ok(Self {
            #[cfg(feature = "log-file")]
            _writer_guard,
        })
    }
}

fn error_response(status: StatusCode, code: &'static str) -> Response {
    (status, Json(json!({ "error": { "code": code } }))).into_response()
}

fn with_request_layers(router: Router) -> Router {
    let trace = TraceLayer::new_for_http()
        .make_span_with(|request: &Request| {
            let request_id = request
                .headers()
                .get(X_REQUEST_ID)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default();
            let route = request
                .extensions()
                .get::<MatchedPath>()
                .map_or("<unmatched>", MatchedPath::as_str);
            tracing::info_span!("http.request", request_id, method = %request.method(), route)
        })
        .on_request(())
        .on_failure(())
        .on_response(
            |response: &Response, latency: Duration, span: &tracing::Span| {
                tracing::info!(
                    parent: span,
                    status = response.status().as_u16(),
                    duration_ms = latency.as_secs_f64() * 1000.0,
                    "HTTP request"
                );
            },
        );

    // The service owns correlation IDs on both sides of the trust boundary.
    router
        .layer(middleware::map_response(
            |mut response: Response| async move {
                response.headers_mut().remove(X_REQUEST_ID);
                response
            },
        ))
        .layer(PropagateRequestIdLayer::x_request_id())
        .layer(trace)
        .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
        .layer(middleware::map_request(|mut request: Request| async move {
            request.headers_mut().remove(X_REQUEST_ID);
            request
        }))
}

#[derive(Clone)]
struct RateLimit {
    limit: NonZeroU32,
    window: Arc<Mutex<(Instant, u32)>>,
}

async fn limit_requests(State(rate): State<RateLimit>, request: Request, next: Next) -> Response {
    if matches!(
        request.uri().path(),
        "/healthz" | "/api/v1/system/health-check"
    ) {
        return next.run(request).await;
    }
    let allowed = match rate.window.lock() {
        Ok(mut window) => {
            if window.0.elapsed() >= Duration::from_secs(1) {
                *window = (Instant::now(), 0);
            }
            let allowed = window.1 < rate.limit.get();
            if allowed {
                window.1 += 1;
            }
            allowed
        }
        Err(_) => {
            return error_response(StatusCode::SERVICE_UNAVAILABLE, "rate_limiter_unavailable");
        }
    };
    if !allowed {
        let mut response = error_response(StatusCode::TOO_MANY_REQUESTS, "rate_limited");
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
        return response;
    }
    next.run(request).await
}

fn allowed_origins(origins: &str) -> io::Result<Vec<HeaderValue>> {
    origins
        .split(',')
        .map(|origin| {
            let origin = origin.trim();
            let invalid = || {
                io::Error::other(
                    "BIFANG_CORS_ORIGINS requires a comma-separated list of HTTP(S) or browser extension origins",
                )
            };
            let uri = origin.parse::<Uri>().map_err(|_| invalid())?;
            if !matches!(
                uri.scheme_str(),
                Some("http" | "https" | "chrome-extension" | "moz-extension")
            ) || uri
                .authority()
                .is_none_or(|value| value.as_str().contains('@'))
                || origin.ends_with('/')
                || origin.contains('#')
                || (uri.path() != "/" && !uri.path().is_empty())
                || uri.query().is_some()
            {
                return Err(invalid());
            }
            HeaderValue::from_str(origin).map_err(|_| invalid())
        })
        .collect()
}

fn cors(allowed: Vec<HeaderValue>) -> CorsLayer {
    CorsLayer::new()
        .allow_origin(allowed)
        .allow_methods([
            Method::GET,
            Method::HEAD,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
        ])
        .allow_headers([
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            X_REQUEST_ID,
            X_LANG,
            X_HTTP_REQUEST,
            X_AUTH_TOKEN,
        ])
        .expose_headers([X_REQUEST_ID])
}

#[cfg(feature = "graphql-subscription")]
#[derive(Clone)]
pub(super) struct SubscriptionOrigins(Vec<HeaderValue>);

#[cfg(feature = "graphql-subscription")]
impl SubscriptionOrigins {
    pub(super) fn permits(&self, headers: &axum::http::HeaderMap) -> bool {
        let mut origins = headers.get_all(header::ORIGIN).iter();
        let Some(origin) = origins.next() else {
            // Native WebSocket clients need not provide Origin.
            return true;
        };
        if origins.next().is_some() {
            return false;
        }
        if self.0.contains(origin) {
            return true;
        }
        // Same-host browser traffic does not need cross-origin configuration.
        let Some(host) = headers
            .get(header::HOST)
            .and_then(|value| value.to_str().ok())
        else {
            return false;
        };
        origin
            .to_str()
            .ok()
            .and_then(|value| value.parse::<Uri>().ok())
            .is_some_and(|uri| {
                matches!(uri.scheme_str(), Some("http" | "https"))
                    && uri.path() == "/"
                    && uri.query().is_none()
                    && uri
                        .authority()
                        .is_some_and(|authority| authority.as_str().eq_ignore_ascii_case(host))
            })
    }
}

pub(crate) fn configure(router: Router) -> Result<Router, Box<dyn std::error::Error>> {
    let mut router = router
        .fallback(|| async { error_response(StatusCode::NOT_FOUND, "not_found") })
        .method_not_allowed_fallback(|| async {
            error_response(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed")
        });
    match env::var("BIFANG_RATE_LIMIT_PER_SECOND") {
        Ok(value) => {
            let limit = value.parse::<NonZeroU32>().map_err(|_| {
                io::Error::other("BIFANG_RATE_LIMIT_PER_SECOND requires a positive integer")
            })?;
            let rate = RateLimit {
                limit,
                window: Arc::new(Mutex::new((Instant::now(), 0))),
            };
            router = router.layer(middleware::from_fn_with_state(rate, limit_requests));
        }
        Err(env::VarError::NotPresent) => {}
        Err(error) => return Err(error.into()),
    }
    let origins = match env::var("BIFANG_CORS_ORIGINS") {
        Ok(origins) if !origins.trim().is_empty() => allowed_origins(&origins)?,
        Err(env::VarError::NotPresent)
            if cfg!(debug_assertions) && !DEFAULT_DEV_CORS_ORIGINS.is_empty() =>
        {
            allowed_origins(DEFAULT_DEV_CORS_ORIGINS)?
        }
        Ok(_) | Err(env::VarError::NotPresent) => Vec::new(),
        Err(error) => return Err(error.into()),
    };
    #[cfg(feature = "graphql-subscription")]
    let mut router = router.layer(axum::Extension(SubscriptionOrigins(origins.clone())));
    if !origins.is_empty() {
        router = router.layer(cors(origins));
    }
    Ok(with_request_layers(router.layer(CatchPanicLayer::custom(
        |_| error_response(StatusCode::INTERNAL_SERVER_ERROR, "internal_error"),
    ))))
}

#[cfg(test)]
mod tests {
    use super::{Router, X_REQUEST_ID, with_request_layers};
    use axum::{
        body::{Body, to_bytes},
        http::{HeaderMap, HeaderValue, Request},
        routing::get,
    };
    use tower::ServiceExt;

    #[tokio::test]
    async fn response_id_matches_the_server_id_seen_by_the_handler() {
        let route = get(|headers: HeaderMap| async move {
            (
                [(X_REQUEST_ID, HeaderValue::from_static("handler-supplied"))],
                headers[&X_REQUEST_ID]
                    .to_str()
                    .expect("request ID is ASCII")
                    .to_owned(),
            )
        });
        let response = with_request_layers(Router::new().route("/", route))
            .oneshot(
                Request::builder()
                    .uri("/")
                    .header(X_REQUEST_ID, "client-supplied")
                    .body(Body::empty())
                    .expect("valid request"),
            )
            .await
            .expect("call router");
        let id = response.headers()[&X_REQUEST_ID]
            .to_str()
            .expect("response ID is ASCII")
            .to_owned();
        assert!(
            uuid::Uuid::parse_str(&id).is_ok(),
            "server ID must replace both supplied values"
        );
        let observed = to_bytes(response.into_body(), 64)
            .await
            .expect("handler response");
        assert_eq!(observed.as_ref(), id.as_bytes());
    }
}
