//! Password authentication, account self-service, and persistent session revocation.

use std::{
    fmt,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use axum::{
    Router,
    extract::{FromRequestParts, State},
    http::{HeaderMap, header::AUTHORIZATION, request::Parts},
    response::Response,
    routing::{get, post, put},
};
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation, decode, encode};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{
    ActiveValue::Set, ColumnTrait, Condition, ConnectionTrait, DatabaseConnection,
    DatabaseTransaction, EntityTrait, QueryFilter, QuerySelect,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::{
    ApiError, ApiJson, AppState, begin_immediate, created,
    entity::{account_sessions, accounts},
    no_content, ok, team, unix_now,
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
#[serde(rename_all = "camelCase")]
struct TokenPair {
    access_token: String,
    refresh_token: String,
    token_type: &'static str,
    expires_in: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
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

impl From<accounts::Model> for Account {
    fn from(account: accounts::Model) -> Self {
        Self {
            id: account.id,
            username: account.username,
            email: account.email,
            display_name: account.display_name,
            status: i64::from(account.enabled),
            last_login_at: account.last_login_at,
            created_time: account.created_at,
            updated_time: account.updated_at,
        }
    }
}

async fn load_account(db: &impl ConnectionTrait, id: &str) -> Result<Account, ApiError> {
    accounts::Entity::find_by_id(id)
        .one(db)
        .await?
        .map(Account::from)
        .ok_or(ApiError::NotFound)
}

/// Matches an enabled account whose credential version is still current.
fn current_account(id: &str, version: i64) -> Condition {
    Condition::all()
        .add(accounts::Column::Id.eq(id))
        .add(accounts::Column::Enabled.eq(true))
        .add(accounts::Column::TokenVersion.eq(version))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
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
#[serde(rename_all = "camelCase")]
struct Refresh {
    refresh_token: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangePassword {
    old_password: String,
    new_password: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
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
    ApiJson(request): ApiJson<Register>,
) -> Result<Response, ApiError> {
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
    let tx = begin_immediate(&state.db).await?;
    let tx = verify_code(tx, &state, &email, Purpose::Register, &request.code).await?;
    accounts::Entity::insert(accounts::ActiveModel {
        id: Set(id.clone()),
        username: Set(username.to_owned()),
        email: Set(email),
        display_name: Set(display_name.to_owned()),
        password_hash: Set(password_hash),
        ..Default::default()
    })
    .exec_without_returning(&tx)
    .await?;
    team::create_personal_team(&tx, &id, display_name).await?;
    let account = load_account(&tx, &id).await?;
    tx.commit().await?;
    Ok(created(account))
}

async fn login(
    State(state): State<AppState>,
    ApiJson(request): ApiJson<Login>,
) -> Result<Response, ApiError> {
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
    let mut identity_match = Condition::any().add(accounts::Column::Username.eq(identity));
    if let Some(email) = email {
        identity_match = identity_match.add(accounts::Column::Email.eq(email));
    }
    let account = accounts::Entity::find()
        .filter(accounts::Column::Enabled.eq(true))
        .filter(identity_match)
        .one(&state.db)
        .await?;
    let password_hash = account
        .as_ref()
        .map(|account| account.password_hash.clone());
    if !verify_password(request.password, password_hash).await? {
        return Err(ApiError::Unauthorized);
    }
    let accounts::Model {
        id,
        token_version: version,
        ..
    } = account.ok_or(ApiError::Unauthorized)?;
    let session = Uuid::new_v4().to_string();
    let refresh_id = Uuid::new_v4().to_string();
    let (pair, expires_at) = state.jwt.issue(&id, version, &session, &refresh_id)?;
    let tx = begin_immediate(&state.db).await?;
    let result = accounts::Entity::update_many()
        .col_expr(accounts::Column::LastLoginAt, unix_now())
        .col_expr(accounts::Column::UpdatedAt, unix_now())
        .filter(current_account(&id, version))
        .exec(&tx)
        .await?;
    if result.rows_affected != 1 {
        return Err(ApiError::Unauthorized);
    }
    account_sessions::Entity::delete_many()
        .filter(account_sessions::Column::AccountId.eq(id.as_str()))
        .filter(Expr::col(account_sessions::Column::ExpiresAt).lte(unix_now()))
        .exec(&tx)
        .await?;
    account_sessions::Entity::insert(account_sessions::ActiveModel {
        id: Set(session),
        account_id: Set(id.clone()),
        refresh_id: Set(refresh_id),
        expires_at: Set(expires_at),
    })
    .exec_without_returning(&tx)
    .await?;
    let account = load_account(&tx, &id).await?;
    tx.commit().await?;
    Ok(ok(json!({"token": pair, "account": account})))
}

async fn refresh(
    State(state): State<AppState>,
    ApiJson(request): ApiJson<Refresh>,
) -> Result<Response, ApiError> {
    let claims = state
        .jwt
        .read(&request.refresh_token, TokenPurpose::Refresh)?;
    let refresh_id = Uuid::new_v4().to_string();
    let (pair, expires_at) = state
        .jwt
        .issue(&claims.sub, claims.ver, &claims.sid, &refresh_id)?;
    let tx = begin_immediate(&state.db).await?;
    let result = account_sessions::Entity::update_many()
        .col_expr(account_sessions::Column::RefreshId, Expr::value(refresh_id))
        .col_expr(account_sessions::Column::ExpiresAt, Expr::value(expires_at))
        .filter(account_sessions::Column::Id.eq(claims.sid.as_str()))
        .filter(account_sessions::Column::AccountId.eq(claims.sub.as_str()))
        .filter(account_sessions::Column::RefreshId.eq(claims.jti.as_str()))
        .filter(Expr::col(account_sessions::Column::ExpiresAt).gt(unix_now()))
        .filter(Expr::exists(
            Query::select()
                .expr(Expr::val(1))
                .from(accounts::Entity)
                .and_where(Expr::col((accounts::Entity, accounts::Column::Id)).equals((
                    account_sessions::Entity,
                    account_sessions::Column::AccountId,
                )))
                .and_where(accounts::Column::Enabled.eq(true))
                .and_where(accounts::Column::TokenVersion.eq(claims.ver))
                .to_owned(),
        ))
        .exec(&tx)
        .await?;
    if result.rows_affected != 1 {
        return Err(ApiError::Unauthorized);
    }
    let account = load_account(&tx, &claims.sub).await?;
    tx.commit().await?;
    Ok(ok(json!({"token": pair, "account": account})))
}

pub(crate) struct Session(Claims);

impl Session {
    pub(crate) fn account_id(&self) -> &str {
        &self.0.sub
    }

    pub(crate) async fn revalidate(&self, database: &impl ConnectionTrait) -> Result<(), ApiError> {
        let expires_at = i64::try_from(self.0.exp).map_err(|_| ApiError::Unauthorized)?;
        let valid = database
            .query_one(
                &Query::select()
                    .expr(Expr::val(1))
                    .from(accounts::Entity)
                    .inner_join(
                        account_sessions::Entity,
                        Expr::col((
                            account_sessions::Entity,
                            account_sessions::Column::AccountId,
                        ))
                        .equals((accounts::Entity, accounts::Column::Id)),
                    )
                    .cond_where(current_account(&self.0.sub, self.0.ver))
                    .and_where(account_sessions::Column::Id.eq(self.0.sid.as_str()))
                    .and_where(
                        Expr::col((
                            account_sessions::Entity,
                            account_sessions::Column::ExpiresAt,
                        ))
                        .gt(unix_now()),
                    )
                    .and_where(Expr::val(expires_at).gt(unix_now()))
                    .to_owned(),
            )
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
    db: &DatabaseConnection,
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
    db: &DatabaseConnection,
    jwt: &JwtSettings,
    headers: &HeaderMap,
) -> Result<AuthenticatedAccount, ApiError> {
    Ok(AuthenticatedAccount {
        id: session(db, jwt, headers).await?.0.sub,
    })
}

async fn profile(State(state): State<AppState>, session: Session) -> Result<Response, ApiError> {
    let account = load_account(&state.db, session.account_id()).await?;
    let org = team::personal_team(&state.db, session.account_id()).await?;
    Ok(ok(json!({"account": account, "org": org})))
}

async fn logout(
    State(state): State<AppState>,
    Session(claims): Session,
) -> Result<Response, ApiError> {
    let tx = begin_immediate(&state.db).await?;
    let result = accounts::Entity::update_many()
        .col_expr(
            accounts::Column::TokenVersion,
            Expr::col(accounts::Column::TokenVersion).add(1),
        )
        .col_expr(accounts::Column::UpdatedAt, unix_now())
        .filter(current_account(&claims.sub, claims.ver))
        .exec(&tx)
        .await?;
    if result.rows_affected != 1 {
        return Err(ApiError::Unauthorized);
    }
    clear_sessions(&tx, &claims.sub).await?;
    tx.commit().await?;
    Ok(no_content())
}

async fn change_password(
    State(state): State<AppState>,
    Session(claims): Session,
    ApiJson(request): ApiJson<ChangePassword>,
) -> Result<Response, ApiError> {
    let password_hash = accounts::Entity::find()
        .select_only()
        .column(accounts::Column::PasswordHash)
        .filter(current_account(&claims.sub, claims.ver))
        .into_tuple::<String>()
        .one(&state.db)
        .await?
        .ok_or(ApiError::Unauthorized)?;
    if !verify_password(request.old_password, Some(password_hash)).await? {
        return Err(ApiError::BadRequest);
    }
    let next = hash_password(request.new_password).await?;
    let tx = begin_immediate(&state.db).await?;
    let result = replace_password(next)
        .filter(current_account(&claims.sub, claims.ver))
        .exec(&tx)
        .await?;
    if result.rows_affected != 1 {
        return Err(ApiError::Unauthorized);
    }
    clear_sessions(&tx, &claims.sub).await?;
    tx.commit().await?;
    Ok(no_content())
}

async fn reset_password(
    State(state): State<AppState>,
    ApiJson(request): ApiJson<ResetPassword>,
) -> Result<Response, ApiError> {
    if request.target_type != "email" {
        return Err(ApiError::BadRequest);
    }
    let email = normalize_email(&request.target)?;
    let next = hash_password(request.new_password).await?;
    let tx = begin_immediate(&state.db).await?;
    let tx = verify_code(tx, &state, &email, Purpose::ResetPassword, &request.code).await?;
    let id = replace_password(next)
        .filter(accounts::Column::Email.eq(email))
        .filter(accounts::Column::Enabled.eq(true))
        .exec_with_returning(&tx)
        .await?
        .into_iter()
        .next()
        .ok_or(ApiError::BadRequest)?
        .id;
    clear_sessions(&tx, &id).await?;
    tx.commit().await?;
    Ok(no_content())
}

/// Stores a new password hash and revokes every token issued for the old credential.
fn replace_password(password_hash: String) -> sea_orm::UpdateMany<accounts::Entity> {
    accounts::Entity::update_many()
        .col_expr(accounts::Column::PasswordHash, Expr::value(password_hash))
        .col_expr(
            accounts::Column::TokenVersion,
            Expr::col(accounts::Column::TokenVersion).add(1),
        )
        .col_expr(accounts::Column::UpdatedAt, unix_now())
}

async fn verify_code(
    tx: DatabaseTransaction,
    state: &AppState,
    email: &str,
    purpose: Purpose,
    code: &str,
) -> Result<DatabaseTransaction, ApiError> {
    match consume(&tx, &state.verification_key, email, purpose, code).await {
        Ok(()) => Ok(tx),
        Err(error @ (ApiError::BadRequest | ApiError::TooManyRequests)) => {
            // Keep the failed attempt without committing any account changes.
            tx.commit().await?;
            Err(error)
        }
        Err(error) => Err(error),
    }
}

async fn clear_sessions(tx: &DatabaseTransaction, account_id: &str) -> Result<(), ApiError> {
    account_sessions::Entity::delete_many()
        .filter(account_sessions::Column::AccountId.eq(account_id))
        .exec(tx)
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
    use sea_orm::{ConnectOptions, Database};
    use tower::ServiceExt;

    struct DisabledDelivery;

    impl Delivery for DisabledDelivery {
        fn send<'a>(&'a self, _: &'a str, _: &'a str) -> DeliveryFuture<'a> {
            Box::pin(async { Err(DeliveryError::Unavailable) })
        }
    }

    async fn memory_database() -> DatabaseConnection {
        let mut options = ConnectOptions::new("sqlite::memory:");
        options.max_connections(1).sqlx_logging(false);
        Database::connect(options)
            .await
            .expect("open isolated SQLite")
    }

    async fn json_body(response: Response) -> serde_json::Value {
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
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
        let db = memory_database().await;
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
        let db = memory_database().await;
        crate::migrate(&db).await.unwrap();
        let password = "only-for-this-test";
        accounts::Entity::insert(accounts::ActiveModel {
            id: Set("account".to_owned()),
            username: Set("demo".to_owned()),
            email: Set("demo@example.com".to_owned()),
            display_name: Set("Demo".to_owned()),
            password_hash: Set(hash_password(password.to_owned()).await.unwrap()),
            ..Default::default()
        })
        .exec_without_returning(&db)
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
                ApiJson(Login {
                    account: "demo".to_owned(),
                    password: password.to_owned(),
                }),
            )
        };
        let first_device = json_body(login_on_device().await.unwrap()).await;
        let second_device = json_body(
            login(
                State(state.clone()),
                ApiJson(Login {
                    account: "  Demo@Example.Com  ".to_owned(),
                    password: password.to_owned(),
                }),
            )
            .await
            .unwrap(),
        )
        .await;
        let original_refresh = first_device["token"]["refreshToken"].as_str().unwrap();
        let access = bearer(first_device["token"]["accessToken"].as_str().unwrap());
        let second_access = bearer(second_device["token"]["accessToken"].as_str().unwrap());
        let refresh_on_device = |refresh_token: &str| {
            refresh(
                State(state.clone()),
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
                json_body(pair).await
            }
            _ => panic!("expected exactly one accepting refresh"),
        };
        let rotated_refresh = new_pair["token"]["refreshToken"].as_str().unwrap();
        let caller = authenticate_request(&state.db, &state.jwt, &second_access)
            .await
            .unwrap();
        assert_eq!(caller.id(), "account");
        let pending_write = session(&state.db, &state.jwt, &second_access)
            .await
            .unwrap();
        let logout_session = session(&state.db, &state.jwt, &access).await.unwrap();
        let response = logout(State(state.clone()), logout_session).await.unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert_eq!(
            authenticate_request(&state.db, &state.jwt, &second_access).await,
            Err(ApiError::Unauthorized)
        );
        assert!(matches!(
            refresh_on_device(rotated_refresh).await,
            Err(ApiError::Unauthorized)
        ));
        let tx = begin_immediate(&state.db).await.unwrap();
        assert_eq!(
            pending_write.revalidate(&tx).await,
            Err(ApiError::Unauthorized)
        );
    }
}
