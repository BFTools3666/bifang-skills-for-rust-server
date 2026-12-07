//! Axum and SQLite reference routes for accounts, authentication, and team access.

mod account;
#[cfg(feature = "smtp")]
mod smtp;
mod team;
mod verification;

use std::fmt;
use std::sync::Arc;

use axum::extract::{FromRequest, Request};
use axum::http::{HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;
use sqlx::SqlitePool;
use tower_http::set_header::SetResponseHeaderLayer;

pub use account::{AuthenticatedAccount, JwtSettings, authenticate_request};
#[cfg(feature = "smtp")]
pub use smtp::{SmtpDelivery, SmtpSecurity};
pub use verification::{Delivery, DeliveryError, DeliveryFuture};

#[derive(Clone)]
pub(crate) struct AppState {
    pub(crate) db: SqlitePool,
    pub(crate) jwt: JwtSettings,
    pub(crate) verification_key: [u8; 32],
    pub(crate) delivery: Arc<dyn Delivery>,
}

/// Applies the reference schema to an isolated or deliberately selected SQLite database.
///
/// # Errors
/// Returns the migration error if the schema could not be applied or verified.
pub async fn migrate(db: &SqlitePool) -> Result<(), sqlx::migrate::MigrateError> {
    sqlx::migrate!().run(db).await
}

/// Builds the reference routes after the host applies the domain migrations.
///
/// Enable SQLite foreign keys for every pool connection. Use distinct cryptographically
/// random values for the JWT signing secret and the verification code key.
///
/// # Errors
/// Returns [`ApiError::BadRequest`] if the verification key is all zeroes.
pub fn router(
    db: SqlitePool,
    jwt: JwtSettings,
    verification_key: [u8; 32],
    delivery: Arc<dyn Delivery>,
) -> Result<Router, ApiError> {
    if verification_key == [0; 32] {
        return Err(ApiError::BadRequest);
    }

    Ok(Router::new()
        .merge(account::routes())
        .merge(team::routes())
        .merge(verification::routes())
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ))
        .with_state(AppState {
            db,
            jwt,
            verification_key,
            delivery,
        }))
}

pub(crate) struct ApiJson<T>(pub(crate) T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for ApiJson<T> {
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        let Json(body) = Json::from_request(request, state)
            .await
            .map_err(|_| ApiError::BadRequest)?;
        Ok(Self(body))
    }
}

/// `200` with the bare resource.
pub(crate) fn ok(data: impl Serialize) -> Response {
    Json(data).into_response()
}

/// `201` with the newly created resource.
pub(crate) fn created(data: impl Serialize) -> Response {
    (StatusCode::CREATED, Json(data)).into_response()
}

/// `204` without a body.
pub(crate) fn no_content() -> Response {
    StatusCode::NO_CONTENT.into_response()
}

/// `200` page-mode list with RFC 8288 navigation links, matching the host `rest::page_response`.
pub(crate) fn page(
    uri: &Uri,
    page: i64,
    page_size: i64,
    total: i64,
    items: impl Serialize,
) -> Response {
    let total_pages = (total + page_size - 1) / page_size;
    let target = |number: i64| {
        let mut query: Vec<String> = uri
            .query()
            .unwrap_or_default()
            .split('&')
            .filter(|pair| !pair.is_empty() && !pair.starts_with("page="))
            .map(str::to_owned)
            .collect();
        query.push(format!("page={number}"));
        query.sort();
        format!("<{}?{}>", uri.path(), query.join("&"))
    };
    let mut links = vec![format!("{}; rel=\"first\"", target(1))];
    if page > 1 {
        links.push(format!("{}; rel=\"prev\"", target(page - 1)));
    }
    if page < total_pages {
        links.push(format!("{}; rel=\"next\"", target(page + 1)));
    }
    if total_pages > 0 {
        links.push(format!("{}; rel=\"last\"", target(total_pages)));
    }
    let mut response = Json(json!({
        "items": items,
        "page": page,
        "page_size": page_size,
        "total_size": total,
        "total_pages": total_pages,
    }))
    .into_response();
    if let Ok(value) = HeaderValue::from_str(&links.join(", ")) {
        response.headers_mut().insert(header::LINK, value);
    }
    response
}

/// An HTTP-safe error reported by the reference routes or their configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiError {
    /// The request did not match the business input contract.
    BadRequest,
    /// An active authentication credential is required.
    Unauthorized,
    /// The account lacks the required permission.
    Forbidden,
    /// The requested record is missing or outside the actor's visibility.
    NotFound,
    /// The requested state conflicts with a newer or existing record.
    Conflict,
    /// A resend interval or an attempt quota has been reached.
    TooManyRequests,
    /// A required upstream dependency is unavailable.
    Unavailable,
    /// The operation could not be completed.
    Internal,
}

impl ApiError {
    fn details(self) -> (StatusCode, &'static str) {
        match self {
            Self::BadRequest => (StatusCode::BAD_REQUEST, "bad_request"),
            Self::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized"),
            Self::Forbidden => (StatusCode::FORBIDDEN, "forbidden"),
            Self::NotFound => (StatusCode::NOT_FOUND, "not_found"),
            Self::Conflict => (StatusCode::CONFLICT, "conflict"),
            Self::TooManyRequests => (StatusCode::TOO_MANY_REQUESTS, "too_many_requests"),
            Self::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "service_unavailable"),
            Self::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "internal_error"),
        }
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.details().1)
    }
}

impl std::error::Error for ApiError {}

impl From<sqlx::Error> for ApiError {
    fn from(error: sqlx::Error) -> Self {
        if error
            .as_database_error()
            .is_some_and(|error| error.is_unique_violation())
        {
            return Self::Conflict;
        }
        Self::Internal
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code) = self.details();
        // RFC 9457 Problem Details; the host fills the localized detail, instance and request_id.
        let body = json!({
            "type": "about:blank",
            "title": status.canonical_reason().unwrap_or("Error"),
            "status": status.as_u16(),
            "detail": code,
            "code": code,
        });
        let mut response = (
            status,
            [(header::CONTENT_TYPE, "application/problem+json")],
            body.to_string(),
        )
            .into_response();
        if status == StatusCode::UNAUTHORIZED {
            response
                .headers_mut()
                .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        response
    }
}
