//! Password authentication, account self-service, and persistent session revocation.

use std::{
    fmt,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use axum::{
    Json, Router,
    extract::{FromRequestParts, State},
    http::{HeaderMap, header::AUTHORIZATION, request::Parts},
    routing::{get, post, put},
};
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation, decode, encode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{Executor, Sqlite, SqlitePool, Transaction};
use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::{
    ApiError, ApiJson, AppState, empty, ok, team,
    verification::{Purpose, consume, normalize_email},
};

const MIN_PASSWORD_BYTES: usize = 8;
const MAX_PASSWORD_BYTES: usize = 128;
static PASSWORD_JOBS: Semaphore = Semaphore::const_new(4);

/// Uses HS256 JWTs for an application with a deployment-owned signing key.
#[derive(Clone)]
pub struct JwtSettings(Arc<JwtKeys>);

struct JwtKeys {
    encoding: EncodingKey,
    decoding: DecodingKey,
    validation: Validation,
    issuer: String,
    access_ttl: u64,
    refresh_ttl: u64,
}

impl fmt::Debug for JwtSettings {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("JwtSettings")
            .field("issuer", &self.0.issuer)
            .field("access_ttl", &self.0.access_ttl)
            .field("refresh_ttl", &self.0.refresh_ttl)
            .finish_non_exhaustive()
    }
}

impl JwtSettings {
    /// Builds token settings with separate lifetimes for access and refresh tokens.
    ///
    /// # Errors
    ///
    /// Fails for a short signing key, a blank issuer, or invalid lifetimes.
    pub fn new(
        secret: impl AsRef<[u8]>,
        issuer: impl Into<String>,
        access_ttl_seconds: u64,
        refresh_ttl_seconds: u64,
    ) -> Result<Self, ApiError> {
        let secret = secret.as_ref();
        let issuer = issuer.into();
        if secret.len() < 32
            || secret.iter().all(|byte| *byte == 0)
            || issuer.trim().is_empty()
            || access_ttl_seconds == 0
            || refresh_ttl_seconds <= access_ttl_seconds
            || refresh_ttl_seconds > i64::MAX as u64
        {
            return Err(ApiError::BadRequest);
        }
        let mut validation = Validation::new(Algorithm::HS256);
        validation.set_issuer(&[&issuer]);
        validation.set_required_spec_claims(&["exp", "iss", "sub", "nbf"]);
        validation.validate_nbf = true;
        validation.leeway = 0;
        validation.reject_tokens_expiring_in_less_than = 1;
        Ok(Self(Arc::new(JwtKeys {
            encoding: EncodingKey::from_secret(secret).map_err(|_| ApiError::BadRequest)?,
            decoding: DecodingKey::from_secret(secret).map_err(|_| ApiError::BadRequest)?,
            validation,
            issuer,
            access_ttl: access_ttl_seconds,
            refresh_ttl: refresh_ttl_seconds,
        })))
    }

    fn issue(
        &self,
        account_id: &str,
        version: i64,
        session_id: &str,
        refresh_id: &str,
    ) -> Result<(TokenPair, i64), ApiError> {
        let issued_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| ApiError::Internal)?
            .as_secs();
        let access_expiry = issued_at
            .checked_add(self.0.access_ttl)
            .ok_or(ApiError::Internal)?;
        let refresh_expiry = issued_at
            .checked_add(self.0.refresh_ttl)
            .ok_or(ApiError::Internal)?;
        let expires_at = i64::try_from(refresh_expiry).map_err(|_| ApiError::Internal)?;
        let mut claims = Claims {
            sub: account_id.to_owned(),
            iss: self.0.issuer.clone(),
            exp: access_expiry,
            nbf: issued_at,
            iat: issued_at,
            sid: session_id.to_owned(),
            jti: Uuid::new_v4().to_string(),
            ver: version,
            typ: TokenPurpose::Access,
        };
        let header = Header::new(Algorithm::HS256);
        let access_token =
            encode(&header, &claims, &self.0.encoding).map_err(|_| ApiError::Internal)?;
        claims.exp = refresh_expiry;
        claims.jti = refresh_id.to_owned();
        claims.typ = TokenPurpose::Refresh;
        let refresh_token =
            encode(&header, &claims, &self.0.encoding).map_err(|_| ApiError::Internal)?;
        Ok((
            TokenPair {
                access_token,
                refresh_token,
                token_type: "Bearer",
                expires_in: self.0.access_ttl,
            },
            expires_at,
        ))
    }

    fn read(&self, token: &str, purpose: TokenPurpose) -> Result<Claims, ApiError> {
        let claims = decode::<Claims>(token, &self.0.decoding, &self.0.validation)
            .map_err(|_| ApiError::Unauthorized)?
            .claims;
        if claims.typ != purpose || claims.sub.is_empty() || claims.sid.is_empty() {
            return Err(ApiError::Unauthorized);
        }
        Ok(claims)
    }
}

/// The account identified by a checked access token and an active session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthenticatedAccount {
    id: String,
}

impl AuthenticatedAccount {
    /// Returns the account ID for the host's resource authorization checks.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }
}

#[derive(Clone, Copy, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum TokenPurpose {
    Access,
    Refresh,
}

#[derive(Clone, Deserialize, Serialize)]
struct Claims {
    sub: String,
    iss: String,
    exp: u64,
    nbf: u64,
    iat: u64,
    sid: String,
    jti: String,
    ver: i64,
    typ: TokenPurpose,
}

#[derive(Serialize)]
struct TokenPair {
    access_token: String,
    refresh_token: String,
    token_type: &'static str,
    expires_in: u64,
}

#[derive(Serialize, sqlx::FromRow)]
struct Account {
    id: String,
    username: String,
    email: String,
    #[serde(rename = "nickname")]
    display_name: String,
    status: i64,
    last_login_at: Option<i64>,
    created_time: i64,
    updated_time: i64,
}

async fn load_account<'db>(
    db: impl sqlx::Executor<'db, Database = Sqlite>,
    id: &str,
) -> Result<Account, ApiError> {
    sqlx::query_as(
        "SELECT id, username, email, display_name, enabled AS status, last_login_at,
                created_at AS created_time, updated_at AS updated_time
         FROM accounts WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(db)
    .await?
    .ok_or(ApiError::NotFound)
}

#[derive(Deserialize)]
struct Register {
    email: String,
    password: String,
    code: String,
    username: Option<String>,
    nickname: Option<String>,
    code_type: Option<String>,
}

#[derive(Deserialize)]
struct Login {
    account: String,
    password: String,
}

#[derive(Deserialize)]
struct Refresh {
    refresh_token: String,
}

#[derive(Deserialize)]
struct ChangePassword {
    old_password: String,
    new_password: String,
}

#[derive(Deserialize)]
struct ResetPassword {
    target: String,
    target_type: String,
    code: String,
    new_password: String,
}

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/auth/register", post(register))
        .route("/api/v1/auth/login", post(login))
        .route("/api/v1/auth/refresh", post(refresh))
        .route("/api/v1/auth/profile", get(profile))
        .route("/api/v1/auth/logout", post(logout))
        .route("/api/v1/auth/password", put(change_password))
        .route("/api/v1/auth/password/reset", post(reset_password))
}

async fn register(
    State(state): State<AppState>,
    headers: HeaderMap,
    ApiJson(request): ApiJson<Register>,
) -> Result<Json<Value>, ApiError> {
    if request
        .code_type
        .as_deref()
        .is_some_and(|kind| kind != "email")
    {
        return Err(ApiError::BadRequest);
    }
    let email = normalize_email(&request.email)?;
    let id = Uuid::new_v4();
    let default_username = format!("user_{}", id.simple());
    let id = id.to_string();
    let username = request
        .username
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(&default_username);
    if username.len() > 40
        || !username
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
    {
        return Err(ApiError::BadRequest);
    }
    let display_name = request
        .nickname
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(username);
    if display_name.chars().count() > 64 || display_name.chars().any(char::is_control) {
        return Err(ApiError::BadRequest);
    }
    let password_hash = hash_password(request.password).await?;
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    tx = verify_code(tx, &state, &email, Purpose::Register, &request.code).await?;
    sqlx::query(
        "INSERT INTO accounts (id, username, email, display_name, password_hash)
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(username)
    .bind(email)
    .bind(display_name)
    .bind(password_hash)
    .execute(&mut *tx)
    .await?;
    team::create_personal_team(&mut tx, &id, display_name).await?;
    let account = load_account(&mut *tx, &id).await?;
    tx.commit().await?;
    Ok(ok(&headers, "account", account))
}

async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    ApiJson(request): ApiJson<Login>,
) -> Result<Json<Value>, ApiError> {
    let identity = request.account.trim();
    if identity.is_empty() {
        return Err(ApiError::Unauthorized);
    }
    let email = if identity.contains('@') {
        Some(normalize_email(identity).map_err(|_| ApiError::Unauthorized)?)
    } else {
        if identity.len() > 128 {
            return Err(ApiError::Unauthorized);
        }
        None
    };
    let account = sqlx::query_as::<_, (String, String, i64)>(
        "SELECT id, password_hash, token_version FROM accounts
         WHERE enabled = 1 AND (username = ? OR email = ?)",
    )
    .bind(identity)
    .bind(email)
    .fetch_optional(&state.db)
    .await?;
    let password_hash = account.as_ref().map(|(_, hash, _)| hash.clone());
    if !verify_password(request.password, password_hash).await? {
        return Err(ApiError::Unauthorized);
    }
    let (id, _, version) = account.ok_or(ApiError::Unauthorized)?;
    let session = Uuid::new_v4().to_string();
    let refresh_id = Uuid::new_v4().to_string();
    let (pair, expires_at) = state.jwt.issue(&id, version, &session, &refresh_id)?;
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    let result = sqlx::query(
        "UPDATE accounts SET last_login_at = unixepoch(), updated_at = unixepoch()
         WHERE id = ? AND enabled = 1 AND token_version = ?",
    )
    .bind(&id)
    .bind(version)
    .execute(&mut *tx)
    .await?;
    if result.rows_affected() != 1 {
        return Err(ApiError::Unauthorized);
    }
    sqlx::query("DELETE FROM account_sessions WHERE account_id = ? AND expires_at <= unixepoch()")
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO account_sessions (id, account_id, refresh_id, expires_at) VALUES (?, ?, ?, ?)",
    )
    .bind(session)
    .bind(&id)
    .bind(refresh_id)
    .bind(expires_at)
    .execute(&mut *tx)
    .await?;
    let account = load_account(&mut *tx, &id).await?;
    tx.commit().await?;
    Ok(ok(
        &headers,
        "auth.token",
        json!({"token": pair, "account": account}),
    ))
}

async fn refresh(
    State(state): State<AppState>,
    headers: HeaderMap,
    ApiJson(request): ApiJson<Refresh>,
) -> Result<Json<Value>, ApiError> {
    let claims = state
        .jwt
        .read(&request.refresh_token, TokenPurpose::Refresh)?;
    let refresh_id = Uuid::new_v4().to_string();
    let (pair, expires_at) = state
        .jwt
        .issue(&claims.sub, claims.ver, &claims.sid, &refresh_id)?;
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    let result = sqlx::query(
        "UPDATE account_sessions SET refresh_id = ?, expires_at = ?
         WHERE id = ? AND account_id = ? AND refresh_id = ? AND expires_at > unixepoch()
           AND EXISTS (SELECT 1 FROM accounts
                       WHERE id = account_sessions.account_id AND enabled = 1 AND token_version = ?)",
    )
    .bind(refresh_id)
    .bind(expires_at)
    .bind(&claims.sid)
    .bind(&claims.sub)
    .bind(&claims.jti)
    .bind(claims.ver)
    .execute(&mut *tx)
    .await?;
    if result.rows_affected() != 1 {
        return Err(ApiError::Unauthorized);
    }
    let account = load_account(&mut *tx, &claims.sub).await?;
    tx.commit().await?;
    Ok(ok(
        &headers,
        "auth.token",
        json!({"token": pair, "account": account}),
    ))
}

pub(crate) struct Session(Claims);

impl Session {
    pub(crate) fn account_id(&self) -> &str {
        &self.0.sub
    }

    pub(crate) async fn revalidate<'executor>(
        &self,
        database: impl Executor<'executor, Database = Sqlite>,
    ) -> Result<(), ApiError> {
        let expires_at = i64::try_from(self.0.exp).map_err(|_| ApiError::Unauthorized)?;
        let valid = sqlx::query_scalar::<_, i64>(
            "SELECT 1 FROM accounts JOIN account_sessions ON account_sessions.account_id = accounts.id
             WHERE accounts.id = ? AND accounts.enabled = 1 AND accounts.token_version = ?
               AND account_sessions.id = ? AND account_sessions.expires_at > unixepoch()
               AND ? > unixepoch()",
        )
        .bind(&self.0.sub)
        .bind(self.0.ver)
        .bind(&self.0.sid)
        .bind(expires_at)
        .fetch_optional(database)
        .await?;
        valid.map(|_| ()).ok_or(ApiError::Unauthorized)
    }
}

impl FromRequestParts<AppState> for Session {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        session(&state.db, &state.jwt, &parts.headers).await
    }
}

async fn session(
    db: &SqlitePool,
    jwt: &JwtSettings,
    headers: &HeaderMap,
) -> Result<Session, ApiError> {
    let bearer = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("Bearer"))
        .map(|(_, value)| value)
        .ok_or(ApiError::Unauthorized)?;
    let session = Session(jwt.read(bearer, TokenPurpose::Access)?);
    session.revalidate(db).await?;
    Ok(session)
}

/// Authenticates a host request against the same access-token and session rules as the account routes.
///
/// Use the account ID for resource authorization in the host route.
///
/// # Errors
///
/// A missing or invalid bearer credential, disabled account, or inactive session returns
/// an unauthorized error. Database errors are handled by the reference API.
pub async fn authenticate_request(
    db: &SqlitePool,
    jwt: &JwtSettings,
    headers: &HeaderMap,
) -> Result<AuthenticatedAccount, ApiError> {
    Ok(AuthenticatedAccount {
        id: session(db, jwt, headers).await?.0.sub,
    })
}

async fn profile(
    State(state): State<AppState>,
    session: Session,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let account = load_account(&state.db, session.account_id()).await?;
    let org = team::personal_team(&state.db, session.account_id()).await?;
    Ok(ok(
        &headers,
        "account",
        json!({"account": account, "org": org}),
    ))
}

async fn logout(
    State(state): State<AppState>,
    Session(claims): Session,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    let result = sqlx::query(
        "UPDATE accounts SET token_version = token_version + 1, updated_at = unixepoch()
         WHERE id = ? AND enabled = 1 AND token_version = ?",
    )
    .bind(&claims.sub)
    .bind(claims.ver)
    .execute(&mut *tx)
    .await?;
    if result.rows_affected() != 1 {
        return Err(ApiError::Unauthorized);
    }
    clear_sessions(&mut tx, &claims.sub).await?;
    tx.commit().await?;
    Ok(empty(&headers))
}

async fn change_password(
    State(state): State<AppState>,
    Session(claims): Session,
    headers: HeaderMap,
    ApiJson(request): ApiJson<ChangePassword>,
) -> Result<Json<Value>, ApiError> {
    let password_hash = sqlx::query_scalar::<_, String>(
        "SELECT password_hash FROM accounts WHERE id = ? AND enabled = 1 AND token_version = ?",
    )
    .bind(&claims.sub)
    .bind(claims.ver)
    .fetch_optional(&state.db)
    .await?
    .ok_or(ApiError::Unauthorized)?;
    if !verify_password(request.old_password, Some(password_hash)).await? {
        return Err(ApiError::BadRequest);
    }
    let next = hash_password(request.new_password).await?;
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    let result = sqlx::query(
        "UPDATE accounts SET password_hash = ?, token_version = token_version + 1, updated_at = unixepoch()
         WHERE id = ? AND enabled = 1 AND token_version = ?",
    )
    .bind(next)
    .bind(&claims.sub)
    .bind(claims.ver)
    .execute(&mut *tx)
    .await?;
    if result.rows_affected() != 1 {
        return Err(ApiError::Unauthorized);
    }
    clear_sessions(&mut tx, &claims.sub).await?;
    tx.commit().await?;
    Ok(empty(&headers))
}

async fn reset_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    ApiJson(request): ApiJson<ResetPassword>,
) -> Result<Json<Value>, ApiError> {
    if request.target_type != "email" {
        return Err(ApiError::BadRequest);
    }
    let email = normalize_email(&request.target)?;
    let next = hash_password(request.new_password).await?;
    let tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    let mut tx = verify_code(tx, &state, &email, Purpose::ResetPassword, &request.code).await?;
    let id = sqlx::query_scalar::<_, String>(
        "UPDATE accounts SET password_hash = ?, token_version = token_version + 1, updated_at = unixepoch()
         WHERE email = ? AND enabled = 1 RETURNING id",
    )
    .bind(next)
    .bind(email)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::BadRequest)?;
    clear_sessions(&mut tx, &id).await?;
    tx.commit().await?;
    Ok(empty(&headers))
}

async fn verify_code(
    mut tx: Transaction<'static, Sqlite>,
    state: &AppState,
    email: &str,
    purpose: Purpose,
    code: &str,
) -> Result<Transaction<'static, Sqlite>, ApiError> {
    match consume(&mut tx, &state.verification_key, email, purpose, code).await {
        Ok(()) => Ok(tx),
        Err(error @ (ApiError::BadRequest | ApiError::TooManyRequests)) => {
            // Keep the failed attempt without committing any account changes.
            tx.commit().await?;
            Err(error)
        }
        Err(error) => Err(error),
    }
}

async fn clear_sessions(
    tx: &mut Transaction<'_, Sqlite>,
    account_id: &str,
) -> Result<(), ApiError> {
    sqlx::query("DELETE FROM account_sessions WHERE account_id = ?")
        .bind(account_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

async fn hash_password(password: String) -> Result<String, ApiError> {
    if !(MIN_PASSWORD_BYTES..=MAX_PASSWORD_BYTES).contains(&password.len()) {
        return Err(ApiError::BadRequest);
    }
    let permit = PASSWORD_JOBS
        .try_acquire()
        .map_err(|_| ApiError::TooManyRequests)?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        Argon2::default()
            .hash_password(password.as_bytes())
            .map(|hash| hash.to_string())
            .map_err(|_| ApiError::Internal)
    })
    .await
    .map_err(|_| ApiError::Internal)?
}

async fn verify_password(password: String, hash: Option<String>) -> Result<bool, ApiError> {
    if password.is_empty() || password.len() > MAX_PASSWORD_BYTES {
        return Ok(false);
    }
    let permit = PASSWORD_JOBS
        .try_acquire()
        .map_err(|_| ApiError::TooManyRequests)?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let argon = Argon2::default();
        let Some(hash) = hash else {
            // Spend comparable time for a missing account without accepting a dummy credential.
            argon
                .hash_password(password.as_bytes())
                .map_err(|_| ApiError::Internal)?;
            return Ok(false);
        };
        let parsed = PasswordHash::new(&hash).map_err(|_| ApiError::Internal)?;
        Ok(argon.verify_password(password.as_bytes(), &parsed).is_ok())
    })
    .await
    .map_err(|_| ApiError::Internal)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verification::{Delivery, DeliveryError, DeliveryFuture};
    use axum::body::Body;
    use axum::http::{HeaderValue, Request, StatusCode, header};
    use sqlx::sqlite::SqlitePoolOptions;
    use tower::ServiceExt;

    struct DisabledDelivery;

    impl Delivery for DisabledDelivery {
        fn send<'a>(&'a self, _: &'a str, _: &'a str) -> DeliveryFuture<'a> {
            Box::pin(async { Err(DeliveryError::Unavailable) })
        }
    }

    fn bearer(token: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
        );
        headers
    }

    #[tokio::test]
    async fn protected_writes_authenticate_before_reading_json() {
        let db = SqlitePoolOptions::new()
            .connect_lazy("sqlite::memory:")
            .unwrap();
        let jwt = JwtSettings::new([29; 32], "reference-account", 60, 600).unwrap();
        let router = crate::router(db, jwt, [7; 32], Arc::new(DisabledDelivery)).unwrap();

        for path in ["/api/v1/auth/password", "/api/v1/auth/teams/name"] {
            let request = Request::put(path)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("not JSON"))
                .unwrap();
            let response = router.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            assert_eq!(response.headers()[header::WWW_AUTHENTICATE], "Bearer");
        }
    }

    #[test]
    fn jwt_rejects_the_wrong_purpose_or_issuer() {
        let key = [29; 32];
        let jwt = JwtSettings::new(key, "reference-account", 60, 600).unwrap();
        let other = JwtSettings::new(key, "another-issuer", 60, 600).unwrap();
        let (pair, _) = jwt.issue("account", 0, "session", "refresh").unwrap();
        assert!(jwt.read(&pair.access_token, TokenPurpose::Access).is_ok());
        assert!(jwt.read(&pair.access_token, TokenPurpose::Refresh).is_err());
        assert!(
            other
                .read(&pair.access_token, TokenPurpose::Access)
                .is_err()
        );
    }

    #[tokio::test]
    async fn one_refresh_wins_and_logout_revokes_every_device() {
        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        crate::migrate(&db).await.unwrap();
        let password = "only-for-this-test";
        sqlx::query(
            "INSERT INTO accounts (id, username, email, display_name, password_hash)
             VALUES ('account', 'demo', 'demo@example.com', 'Demo', ?)",
        )
        .bind(hash_password(password.to_owned()).await.unwrap())
        .execute(&db)
        .await
        .unwrap();
        let state = AppState {
            db,
            jwt: JwtSettings::new([29; 32], "reference-account", 60, 600).unwrap(),
            verification_key: [7; 32],
            delivery: Arc::new(DisabledDelivery),
        };

        let login_on_device = || {
            login(
                State(state.clone()),
                HeaderMap::new(),
                ApiJson(Login {
                    account: "demo".to_owned(),
                    password: password.to_owned(),
                }),
            )
        };
        let first_device = login_on_device().await.unwrap();
        let second_device = login(
            State(state.clone()),
            HeaderMap::new(),
            ApiJson(Login {
                account: "  Demo@Example.Com  ".to_owned(),
                password: password.to_owned(),
            }),
        )
        .await
        .unwrap();
        let original_refresh = first_device["data"]["token"]["refresh_token"]
            .as_str()
            .unwrap();
        let access = bearer(
            first_device["data"]["token"]["access_token"]
                .as_str()
                .unwrap(),
        );
        let second_access = bearer(
            second_device["data"]["token"]["access_token"]
                .as_str()
                .unwrap(),
        );
        let refresh_on_device = |refresh_token: &str| {
            refresh(
                State(state.clone()),
                HeaderMap::new(),
                ApiJson(Refresh {
                    refresh_token: refresh_token.to_owned(),
                }),
            )
        };
        let (left, right) = tokio::join!(
            refresh_on_device(original_refresh),
            refresh_on_device(original_refresh),
        );
        let new_pair = match (left, right) {
            (Ok(pair), Err(ApiError::Unauthorized)) | (Err(ApiError::Unauthorized), Ok(pair)) => {
                pair
            }
            _ => panic!("expected exactly one accepting refresh"),
        };
        let rotated_refresh = new_pair["data"]["token"]["refresh_token"].as_str().unwrap();
        let caller = authenticate_request(&state.db, &state.jwt, &second_access)
            .await
            .unwrap();
        assert_eq!(caller.id(), "account");
        let pending_write = session(&state.db, &state.jwt, &second_access)
            .await
            .unwrap();
        let logout_session = session(&state.db, &state.jwt, &access).await.unwrap();
        let response = logout(State(state.clone()), logout_session, access)
            .await
            .unwrap();
        assert_eq!(response["model"], "empty");
        assert_eq!(
            authenticate_request(&state.db, &state.jwt, &second_access).await,
            Err(ApiError::Unauthorized)
        );
        assert!(matches!(
            refresh_on_device(rotated_refresh).await,
            Err(ApiError::Unauthorized)
        ));
        let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await.unwrap();
        assert_eq!(
            pending_write.revalidate(&mut *tx).await,
            Err(ApiError::Unauthorized)
        );
    }
}
