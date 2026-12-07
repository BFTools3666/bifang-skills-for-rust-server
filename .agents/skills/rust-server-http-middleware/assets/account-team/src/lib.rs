//! Axum and SQLite reference routes for accounts, authentication, and team access.

mod account;
#[cfg(feature = "smtp")]
mod smtp;
mod team;
mod verification;

use std::fmt;
use std::sync::Arc;

use axum::extract::{FromRequest, Request};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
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

fn request_id(headers: &HeaderMap) -> &str {
    headers
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
}

pub(crate) fn ok(headers: &HeaderMap, model: &'static str, data: impl Serialize) -> Json<Value> {
    Json(json!({ "model": model, "data": data, "request_id": request_id(headers) }))
}

pub(crate) fn empty(headers: &HeaderMap) -> Json<Value> {
    Json(json!({ "model": "empty", "request_id": request_id(headers) }))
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
            Self::BadRequest => (StatusCode::BAD_REQUEST, "invalid_request"),
            Self::Unauthorized => (StatusCode::UNAUTHORIZED, "authentication_required"),
            Self::Forbidden => (StatusCode::FORBIDDEN, "permission_denied"),
            Self::NotFound => (StatusCode::NOT_FOUND, "not_found"),
            Self::Conflict => (StatusCode::CONFLICT, "conflict"),
            Self::TooManyRequests => (StatusCode::TOO_MANY_REQUESTS, "rate_limited"),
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
        let body = json!({
            "model": "errors",
            "errors": {
                "model": "data.set",
                "datas": [{ "model": "error", "code": code, "message": code }],
                "total": 1,
            }
        });
        let mut response = (status, Json(body)).into_response();
        if status == StatusCode::UNAUTHORIZED {
            response
                .headers_mut()
                .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        response
    }
}
