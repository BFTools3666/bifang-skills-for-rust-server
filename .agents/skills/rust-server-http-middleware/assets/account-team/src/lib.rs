//! Axum and SQLite reference routes for accounts, authentication, and team access.

mod account;
pub mod entity;
mod migration;
mod profile;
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
use sea_orm::sea_query::Expr;
use sea_orm::{
    DatabaseConnection, DatabaseTransaction, DbErr, SqlErr, SqliteTransactionMode,
    TransactionOptions, TransactionTrait,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;
use tower_http::set_header::SetResponseHeaderLayer;

pub use account::{AuthenticatedAccount, JwtSettings, authenticate_request};
pub use migration::{migrate, migrations};
#[cfg(feature = "smtp")]
pub use smtp::{SmtpDelivery, SmtpSecurity};
pub use verification::{Delivery, DeliveryError, DeliveryFuture};

#[derive(Clone)]
pub(crate) struct AppState {
    pub(crate) db: DatabaseConnection,
    pub(crate) jwt: JwtSettings,
    pub(crate) verification_key: [u8; 32],
    pub(crate) delivery: Arc<dyn Delivery>,
}

/// Starts a SQLite write transaction that holds the writer lock from `BEGIN`.
pub(crate) async fn begin_immediate(db: &DatabaseConnection) -> Result<DatabaseTransaction, DbErr> {
    db.begin_with_options(TransactionOptions {
        sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
        ..TransactionOptions::default()
    })
    .await
}

/// The database clock in Unix seconds, so time checks match the stored defaults.
pub(crate) fn unix_now() -> Expr {
    Expr::cust("unixepoch()")
}

/// Builds the reference routes after the host applies the domain migrations.
///
/// Keep SQLite foreign keys enabled for every pool connection, as SeaORM does by default. Use distinct cryptographically
/// random values for the JWT signing secret and the verification code key.
///
/// # Errors
/// Returns [`ApiError::BadRequest`] if the verification key is all zeroes.
pub fn router(
    db: DatabaseConnection,
    jwt: JwtSettings,
    verification_key: [u8; 32],
    delivery: Arc<dyn Delivery>,
) -> Result<Router, ApiError> {
    if verification_key == [0; 32] {
        return Err(ApiError::BadRequest);
    }

    Ok(Router::new()
        .merge(account::routes())
        .merge(profile::routes())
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
        "pageSize": page_size,
        "totalSize": total,
        "totalPages": total_pages,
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
            Self::BadRequest => (StatusCode::BAD_REQUEST, "request.invalid"),
            Self::Unauthorized => (StatusCode::UNAUTHORIZED, "auth.required"),
            Self::Forbidden => (StatusCode::FORBIDDEN, "auth.forbidden"),
            Self::NotFound => (StatusCode::NOT_FOUND, "resource.notFound"),
            Self::Conflict => (StatusCode::CONFLICT, "resource.conflict"),
            Self::TooManyRequests => (StatusCode::TOO_MANY_REQUESTS, "request.rateLimited"),
            Self::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "server.unavailable"),
            Self::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "server.internal"),
        }
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.details().1)
    }
}

impl std::error::Error for ApiError {}

impl From<DbErr> for ApiError {
    fn from(error: DbErr) -> Self {
        if matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_))) {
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
