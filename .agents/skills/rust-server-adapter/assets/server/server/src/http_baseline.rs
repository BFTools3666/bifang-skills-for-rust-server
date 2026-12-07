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
use tower_http::{catch_panic::CatchPanicLayer, cors::CorsLayer};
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

async fn request_context(mut request: Request, next: Next) -> Response {
    let id = uuid::Uuid::new_v4().hyphenated().to_string();
    let header = HeaderValue::from_str(&id).expect("UUID is an ASCII header value");
    request.headers_mut().insert(X_REQUEST_ID, header.clone());
    let method = request.method().clone();
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map(|path| path.as_str().to_owned());
    let started = Instant::now();
    let mut response = next.run(request).await;
    response.headers_mut().insert(X_REQUEST_ID, header);
    tracing::info!(
        request_id = %id,
        %method,
        route = route.as_deref().unwrap_or("<unmatched>"),
        status = response.status().as_u16(),
        duration_ms = started.elapsed().as_secs_f64() * 1000.0,
        "HTTP request"
    );
    response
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

fn cors(origins: &str) -> io::Result<CorsLayer> {
    let allowed: Result<Vec<_>, _> = origins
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
        .collect();
    Ok(CorsLayer::new()
        .allow_origin(allowed?)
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
        .expose_headers([X_REQUEST_ID]))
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
    match env::var("BIFANG_CORS_ORIGINS") {
        Ok(origins) if !origins.trim().is_empty() => router = router.layer(cors(&origins)?),
        Ok(_) => {}
        Err(env::VarError::NotPresent) => {
            if cfg!(debug_assertions) && !DEFAULT_DEV_CORS_ORIGINS.is_empty() {
                router = router.layer(cors(DEFAULT_DEV_CORS_ORIGINS)?);
            }
        }
        Err(error) => return Err(error.into()),
    }
    Ok(router
        .layer(CatchPanicLayer::custom(|_| {
            error_response(StatusCode::INTERNAL_SERVER_ERROR, "internal_error")
        }))
        .layer(middleware::from_fn(request_context)))
}
