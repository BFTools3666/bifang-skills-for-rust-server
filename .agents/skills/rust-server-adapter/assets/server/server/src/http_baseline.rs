use std::{
    collections::HashMap,
    env, io,
    num::NonZeroU32,
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

use axum::{
    Router,
    body::{Body, HttpBody, to_bytes},
    extract::{MatchedPath, Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header},
    middleware::{self, Next},
    response::Response,
};
use bifang_example_server::rest::{PROBLEM_JSON, problem};
use serde_json::Value;
use tower_http::{
    catch_panic::CatchPanicLayer,
    cors::CorsLayer,
    request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer},
    trace::TraceLayer,
};
use tracing_subscriber::{EnvFilter, fmt::writer::BoxMakeWriter};

const X_REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");
const X_LANG: HeaderName = HeaderName::from_static("x-lang");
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

const FALLBACK_LOCALE: &str = "zh-CN";
/// Error bodies above this size are passed through untranslated.
const MAX_LOCALIZED_ERROR_BYTES: u64 = 64 * 1024;

/// The language negotiated for the current request, available to handlers as an extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Locale(pub(crate) &'static str);

fn catalog(locale: &str) -> &'static HashMap<String, String> {
    static ZH_CN: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("locales/zh-CN.json")).expect("valid zh-CN messages")
    });
    static EN_US: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("locales/en-US.json")).expect("valid en-US messages")
    });
    if locale == "en-US" { &EN_US } else { &ZH_CN }
}

/// Maps a language tag such as `zh`, `zh_CN` or `en-GB` to a supported locale.
fn supported_locale(tag: &str) -> Option<&'static str> {
    let primary = tag.trim().split(['-', '_']).next()?;
    if primary.eq_ignore_ascii_case("zh") {
        Some("zh-CN")
    } else if primary.eq_ignore_ascii_case("en") {
        Some("en-US")
    } else {
        None
    }
}

/// `X-Lang` wins; otherwise the highest-weighted supported `Accept-Language` range.
fn negotiate_locale(headers: &HeaderMap) -> &'static str {
    if let Some(locale) = headers
        .get(X_LANG)
        .and_then(|value| value.to_str().ok())
        .and_then(supported_locale)
    {
        return locale;
    }
    let mut ranges: Vec<(f32, &str)> = headers
        .get_all(header::ACCEPT_LANGUAGE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .filter_map(|range| {
            let mut parts = range.split(';');
            let tag = parts.next()?.trim();
            let weight = match parts.find_map(|part| part.trim().strip_prefix("q=")) {
                Some(weight) => weight.trim().parse::<f32>().ok()?,
                None => 1.0,
            };
            (weight > 0.0).then_some((weight, tag))
        })
        .collect();
    // A stable sort keeps the client's order among equal weights.
    ranges.sort_by(|left, right| right.0.total_cmp(&left.0));
    ranges
        .into_iter()
        .find_map(|(_, tag)| supported_locale(tag))
        .unwrap_or(FALLBACK_LOCALE)
}

/// Completes an RFC 9457 problem: localized `detail` when it is missing or equals `code`,
/// plus `instance` and the `request_id` extension member.
fn localize_problem(body: &mut Value, locale: &str, request_id: &str, path: &str) -> bool {
    let Some(code) = body["code"].as_str().map(str::to_owned) else {
        return false;
    };
    let untranslated = body["detail"]
        .as_str()
        .is_none_or(|detail| detail.is_empty() || detail == code);
    if let (true, Some(detail)) = (untranslated, catalog(locale).get(&code)) {
        body["detail"] = Value::String(detail.clone());
    }
    if body.get("instance").is_none() {
        body["instance"] = Value::String(path.to_owned());
    }
    body["request_id"] = Value::String(request_id.to_owned());
    true
}

/// Negotiates the request language, completes Problem Details and marks the response language.
async fn localize(mut request: Request, next: Next) -> Response {
    let locale = negotiate_locale(request.headers());
    let request_id = request
        .headers()
        .get(X_REQUEST_ID)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let path = request.uri().path().to_owned();
    request.extensions_mut().insert(Locale(locale));
    let mut response = next.run(request).await;
    let json = response
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|value| value.as_bytes().starts_with(PROBLEM_JSON.as_bytes()));
    let bounded = response
        .body()
        .size_hint()
        .upper()
        .is_some_and(|size| size <= MAX_LOCALIZED_ERROR_BYTES);
    if (response.status().is_client_error() || response.status().is_server_error())
        && json
        && bounded
    {
        let (mut parts, body) = response.into_parts();
        let bytes = to_bytes(body, MAX_LOCALIZED_ERROR_BYTES as usize)
            .await
            .unwrap_or_default();
        let localized = serde_json::from_slice::<Value>(&bytes)
            .ok()
            .and_then(|mut value| {
                localize_problem(&mut value, locale, &request_id, &path).then_some(value)
            });
        let body = match localized {
            Some(value) => {
                parts.headers.remove(header::CONTENT_LENGTH);
                Body::from(value.to_string())
            }
            None => Body::from(bytes),
        };
        response = Response::from_parts(parts, body);
    }
    let unauthorized = response.status() == StatusCode::UNAUTHORIZED;
    let headers = response.headers_mut();
    if unauthorized {
        // RFC 9110 §15.5.2 requires a challenge on every 401.
        headers
            .entry(header::WWW_AUTHENTICATE)
            .or_insert(HeaderValue::from_static("Bearer"));
    }
    headers
        .entry(header::CONTENT_LANGUAGE)
        .or_insert(HeaderValue::from_static(locale));
    headers.append(
        header::VARY,
        HeaderValue::from_static("x-lang, accept-language"),
    );
    response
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
                let headers = response.headers_mut();
                headers.remove(X_REQUEST_ID);
                headers.insert(
                    header::X_CONTENT_TYPE_OPTIONS,
                    HeaderValue::from_static("nosniff"),
                );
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
            return problem(StatusCode::SERVICE_UNAVAILABLE, "service_unavailable");
        }
    };
    if !allowed {
        let mut response = problem(StatusCode::TOO_MANY_REQUESTS, "too_many_requests");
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
            header::ACCEPT_LANGUAGE,
            X_REQUEST_ID,
            X_LANG,
        ])
        .expose_headers([
            X_REQUEST_ID,
            header::CONTENT_LANGUAGE,
            header::LINK,
            header::LOCATION,
            header::RETRY_AFTER,
            header::WWW_AUTHENTICATE,
        ])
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
        .fallback(|| async { problem(StatusCode::NOT_FOUND, "route_not_found") })
        .method_not_allowed_fallback(|| async {
            problem(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed")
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
    Ok(with_request_layers(
        router
            .layer(CatchPanicLayer::custom(|_| {
                problem(StatusCode::INTERNAL_SERVER_ERROR, "internal_error")
            }))
            .layer(middleware::from_fn(localize)),
    ))
}

#[cfg(test)]
mod tests {
    use super::{
        Locale, Router, X_REQUEST_ID, catalog, configure, negotiate_locale, problem,
        with_request_layers,
    };
    use axum::{
        Extension, Json,
        body::{Body, to_bytes},
        http::{HeaderMap, HeaderValue, Request, StatusCode, header},
        response::IntoResponse,
        routing::get,
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    fn languages(x_lang: Option<&str>, accept: Option<&str>) -> &'static str {
        let mut headers = HeaderMap::new();
        if let Some(value) = x_lang {
            headers.insert(
                "x-lang",
                HeaderValue::from_str(value).expect("valid header"),
            );
        }
        if let Some(value) = accept {
            headers.insert(
                header::ACCEPT_LANGUAGE,
                HeaderValue::from_str(value).expect("valid header"),
            );
        }
        negotiate_locale(&headers)
    }

    #[test]
    fn x_lang_wins_then_accept_language_weights_then_fallback() {
        assert_eq!(languages(Some("en"), Some("zh-CN")), "en-US");
        assert_eq!(languages(Some("zh_CN"), None), "zh-CN");
        assert_eq!(
            languages(Some("fr"), Some("fr, en-GB;q=0.8, zh;q=0.5")),
            "en-US"
        );
        assert_eq!(languages(None, Some("en;q=0, zh-TW;q=0.4")), "zh-CN");
        assert_eq!(languages(None, Some("de, *;q=0.1")), "zh-CN");
        assert_eq!(languages(None, None), "zh-CN");
    }

    #[test]
    fn message_catalogs_cover_the_same_codes() {
        let mut chinese: Vec<_> = catalog("zh-CN").keys().collect();
        let mut english: Vec<_> = catalog("en-US").keys().collect();
        chinese.sort();
        english.sort();
        assert_eq!(chinese, english);
    }

    async fn call(router: Router, uri: &str, x_lang: &str) -> (axum::http::response::Parts, Value) {
        let response = configure(router)
            .expect("configure router")
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .header("x-lang", x_lang)
                    .body(Body::empty())
                    .expect("valid request"),
            )
            .await
            .expect("call router");
        let (parts, body) = response.into_parts();
        let body = to_bytes(body, 64 * 1024).await.expect("read body");
        (parts, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }

    #[tokio::test]
    async fn errors_are_problem_details_in_the_request_language() {
        let (parts, body) = call(Router::new(), "/missing", "en").await;
        assert_eq!(parts.status, StatusCode::NOT_FOUND);
        assert_eq!(
            parts.headers[header::CONTENT_TYPE],
            "application/problem+json"
        );
        assert_eq!(parts.headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(parts.headers[header::CONTENT_LANGUAGE], "en-US");
        assert!(
            parts
                .headers
                .get_all(header::VARY)
                .iter()
                .any(|value| value == "x-lang, accept-language")
        );
        let request_id = parts.headers[&X_REQUEST_ID].to_str().expect("ASCII ID");
        assert_eq!(
            body,
            json!({
                "type": "about:blank",
                "title": "Not Found",
                "status": 404,
                "detail": "The requested endpoint does not exist",
                "instance": "/missing",
                "code": "route_not_found",
                "request_id": request_id,
            })
        );

        let (_, chinese) = call(Router::new(), "/missing", "zh").await;
        assert_eq!(chinese["detail"], "请求的接口不存在");
    }

    #[tokio::test]
    async fn explicit_details_and_successful_bodies_are_left_alone() {
        let router = Router::new()
            .route("/conflict", get(|| async {
                let mut response = problem(StatusCode::CONFLICT, "conflict");
                *response.body_mut() = Body::from(json!({
                    "type": "about:blank", "title": "Conflict", "status": 409, "code": "conflict", "detail": "名称已被占用",
                }).to_string());
                response
            }))
            .route("/private", get(|| async { problem(StatusCode::UNAUTHORIZED, "unauthorized") }))
            .route("/locale", get(|Extension(Locale(locale)): Extension<Locale>| async move {
                Json(json!({ "locale": locale })).into_response()
            }));
        let (_, conflict) = call(router.clone(), "/conflict", "en").await;
        assert_eq!(conflict["detail"], "名称已被占用");
        let (parts, _) = call(router.clone(), "/private", "en").await;
        assert_eq!(parts.headers[header::WWW_AUTHENTICATE], "Bearer");
        let (parts, body) = call(router, "/locale", "en").await;
        assert_eq!(parts.status, StatusCode::OK);
        assert_eq!(body, json!({ "locale": "en-US" }));
    }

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
