//! Email challenge delivery, rate limits, and transactional consumption.

use std::{
    future::Future,
    pin::Pin,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::HeaderMap,
    routing::post,
};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Sha256;
use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use crate::{ApiError, ApiJson, AppState, ok};

const CODE_LENGTH: usize = 6;
const CODE_RANGE: u32 = 1_000_000;
const LIFETIME: i64 = 300;
const RESEND_INTERVAL: i64 = 60;
const SECONDS_PER_DAY: i64 = 86_400;
const DAILY_LIMIT: i64 = 10;
const ATTEMPT_LIMIT: i64 = 5;
const DELIVERY_TIMEOUT: Duration = Duration::from_secs(20);

/// The result of offering a challenge to the transport.
pub type DeliveryFuture<'a> = Pin<Box<dyn Future<Output = Result<(), DeliveryError>> + Send + 'a>>;

/// Deliver a challenge through an application-owned mail transport.
pub trait Delivery: Send + Sync + 'static {
    /// Submit a code without exposing its value to HTTP clients or logs.
    ///
    /// # Errors
    ///
    /// Return [`DeliveryError::Unavailable`] for rejection or an unknown result.
    fn send<'a>(&'a self, target: &'a str, code: &'a str) -> DeliveryFuture<'a>;
}

/// The transport could not confirm that it accepted a challenge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeliveryError {
    /// Delivery was rejected, unavailable, or returned an unknown result.
    Unavailable,
}

impl std::fmt::Display for DeliveryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("verification delivery unavailable")
    }
}

impl std::error::Error for DeliveryError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Purpose {
    Register,
    ResetPassword,
}

impl Purpose {
    fn parse(value: Option<&str>) -> Result<Self, ApiError> {
        match value
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "" | "register" => Ok(Self::Register),
            "reset_password" => Ok(Self::ResetPassword),
            _ => Err(ApiError::BadRequest),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Register => "register",
            Self::ResetPassword => "reset_password",
        }
    }
}

#[derive(Deserialize)]
struct SendRequest {
    target: String,
    target_type: String,
    scene: Option<String>,
}

#[derive(Serialize)]
struct Receipt {
    target: String,
    target_type: &'static str,
    scene: &'static str,
    expires_in: i64,
    expires_at: i64,
    code_length: usize,
    resend_after: i64,
    mock: bool,
}

struct Reservation {
    target: String,
    purpose: Purpose,
    id: String,
    expires_at: i64,
}

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/auth/verification-code", post(send))
        .layer(DefaultBodyLimit::max(1024))
}

pub(crate) fn normalize_email(input: &str) -> Result<String, ApiError> {
    let target = input.trim().to_ascii_lowercase();
    let Some((local, domain)) = target.split_once('@') else {
        return Err(ApiError::BadRequest);
    };
    let valid_local = !local.is_empty()
        && local.len() <= 64
        && local.split('.').all(|part| {
            !part.is_empty()
                && part.bytes().all(|byte| {
                    byte.is_ascii_alphanumeric() || b"!#$%&'*+-/=?^_`{|}~".contains(&byte)
                })
        });
    let valid_domain = domain.contains('.')
        && domain.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        });
    if target.len() > 128 || !valid_local || !valid_domain {
        return Err(ApiError::BadRequest);
    }
    Ok(target)
}

async fn send(
    State(state): State<AppState>,
    headers: HeaderMap,
    ApiJson(request): ApiJson<SendRequest>,
) -> Result<Json<Value>, ApiError> {
    if !request.target_type.trim().eq_ignore_ascii_case("email") {
        return Err(ApiError::BadRequest);
    }
    let target = normalize_email(&request.target)?;
    let purpose = Purpose::parse(request.scene.as_deref())?;
    let now = unix_time()?;
    let mut id = [0; 16];
    getrandom::fill(&mut id).map_err(|_| ApiError::Internal)?;
    let reservation = Reservation {
        target,
        purpose,
        id: Uuid::from_bytes(id).simple().to_string(),
        expires_at: now + LIFETIME,
    };
    let eligible = reserve(&state, &reservation, now).await?;
    let receipt = Receipt {
        target: reservation
            .target
            .split_once('@')
            .map(|(_, domain)| format!("***@{domain}"))
            .ok_or(ApiError::Internal)?,
        target_type: "email",
        scene: purpose.as_str(),
        expires_in: LIFETIME,
        expires_at: reservation.expires_at,
        code_length: CODE_LENGTH,
        resend_after: RESEND_INTERVAL,
        mock: false,
    };
    match purpose {
        Purpose::Register => activate(state, reservation).await?,
        Purpose::ResetPassword => {
            // Keep account existence and transport outcomes out of the reset receipt.
            tokio::spawn(async move {
                if eligible {
                    let _ = activate(state, reservation).await;
                }
            });
        }
    }
    Ok(ok(&headers, "verification.code", receipt))
}

async fn reserve(state: &AppState, reservation: &Reservation, now: i64) -> Result<bool, ApiError> {
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    let result = sqlx::query(
        "INSERT INTO verification_codes (target, purpose, reservation_id, reserved_at, reservation_day, daily_count)
         VALUES (?1, ?2, ?3, ?4, ?5, 1)
         ON CONFLICT (target, purpose) DO UPDATE SET
             reservation_id = excluded.reservation_id, reserved_at = excluded.reserved_at,
             reservation_day = excluded.reservation_day,
             daily_count = CASE WHEN verification_codes.reservation_day = excluded.reservation_day
                 THEN verification_codes.daily_count + 1 ELSE 1 END
         WHERE verification_codes.reserved_at <= excluded.reserved_at - ?6
           AND (verification_codes.reservation_day <> excluded.reservation_day
                OR verification_codes.daily_count < ?7)",
    )
    .bind(&reservation.target)
    .bind(reservation.purpose.as_str())
    .bind(&reservation.id)
    .bind(now)
    .bind(now / SECONDS_PER_DAY)
    .bind(RESEND_INTERVAL)
    .bind(DAILY_LIMIT)
    .execute(&mut *tx)
    .await?;
    if result.rows_affected() == 0 {
        return Err(ApiError::TooManyRequests);
    }
    let eligible = match reservation.purpose {
        Purpose::Register => true,
        Purpose::ResetPassword => {
            sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM accounts WHERE email = ? AND enabled = 1)",
            )
            .bind(&reservation.target)
            .fetch_one(&mut *tx)
            .await?
        }
    };
    tx.commit().await?;
    Ok(eligible)
}

async fn activate(state: AppState, reservation: Reservation) -> Result<(), ApiError> {
    let code = generate_code()?;
    tokio::time::timeout(
        DELIVERY_TIMEOUT,
        state.delivery.send(&reservation.target, &code),
    )
    .await
    .map_err(|_| ApiError::Unavailable)?
    .map_err(|_| ApiError::Unavailable)?;
    let mac = code_mac(
        &state.verification_key,
        &reservation.target,
        reservation.purpose,
        &reservation.id,
        &code,
    )?;
    let result = sqlx::query(
        "UPDATE verification_codes
         SET active_id = ?1, active_mac = ?2, active_expires_at = ?3, attempts = 0
         WHERE target = ?4 AND purpose = ?5 AND reservation_id = ?1 AND ?3 > ?6
           AND (?5 = 'register' OR EXISTS(SELECT 1 FROM accounts WHERE email = ?4 AND enabled = 1))",
    )
    .bind(&reservation.id)
    .bind(mac.finalize().into_bytes().as_slice())
    .bind(reservation.expires_at)
    .bind(&reservation.target)
    .bind(reservation.purpose.as_str())
    .bind(unix_time()?)
    .execute(&state.db)
    .await?;
    if result.rows_affected() == 0 {
        return Err(ApiError::Unavailable);
    }
    Ok(())
}

/// Record an invalid attempt or consume the active code inside the caller's write transaction.
///
/// Call before unrelated writes. Commit `BadRequest` to retain an attempt, and commit success only
/// with the related business write.
pub(crate) async fn consume(
    tx: &mut Transaction<'_, Sqlite>,
    key: &[u8; 32],
    target: &str,
    purpose: Purpose,
    code: &str,
) -> Result<(), ApiError> {
    let active = sqlx::query_as::<_, (String, Vec<u8>)>(
        "SELECT active_id, active_mac FROM verification_codes
         WHERE target = ?1 AND purpose = ?2 AND active_expires_at > ?3 AND attempts < ?4",
    )
    .bind(target)
    .bind(purpose.as_str())
    .bind(unix_time()?)
    .bind(ATTEMPT_LIMIT)
    .fetch_optional(&mut **tx)
    .await?;
    let (id, expected) = active.ok_or(ApiError::BadRequest)?;
    if code.len() != CODE_LENGTH
        || !code.bytes().all(|byte| byte.is_ascii_digit())
        || code_mac(key, target, purpose, &id, code)?
            .verify_slice(&expected)
            .is_err()
    {
        sqlx::query(
            "UPDATE verification_codes SET attempts = attempts + 1
             WHERE target = ? AND purpose = ? AND active_id = ?",
        )
        .bind(target)
        .bind(purpose.as_str())
        .bind(&id)
        .execute(&mut **tx)
        .await?;
        return Err(ApiError::BadRequest);
    }
    let result = sqlx::query(
        "UPDATE verification_codes SET active_id = NULL, active_mac = NULL, active_expires_at = NULL,
         reservation_id = NULL, attempts = 0 WHERE target = ? AND purpose = ? AND active_id = ?",
    )
    .bind(target)
    .bind(purpose.as_str())
    .bind(&id)
    .execute(&mut **tx)
    .await?;
    if result.rows_affected() != 1 {
        return Err(ApiError::BadRequest);
    }
    Ok(())
}

fn code_mac(
    key: &[u8; 32],
    target: &str,
    purpose: Purpose,
    id: &str,
    code: &str,
) -> Result<Hmac<Sha256>, ApiError> {
    let mut mac = Hmac::new_from_slice(key).map_err(|_| ApiError::Internal)?;
    for field in [purpose.as_str(), target, id, code] {
        mac.update(field.as_bytes());
        mac.update(&[0]);
    }
    Ok(mac)
}

fn generate_code() -> Result<String, ApiError> {
    let limit = u32::MAX - u32::MAX % CODE_RANGE;
    loop {
        let sample = getrandom::u32().map_err(|_| ApiError::Internal)?;
        if sample < limit {
            return Ok(format!("{:0CODE_LENGTH$}", sample % CODE_RANGE));
        }
    }
}

fn unix_time() -> Result<i64, ApiError> {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| ApiError::Internal)?
        .as_secs();
    i64::try_from(seconds).map_err(|_| ApiError::Internal)
}

#[cfg(test)]
mod tests {
    use sqlx::{SqlitePool, sqlite::SqlitePoolOptions};

    use super::{ApiError, LIFETIME, Purpose, code_mac, consume, unix_time};
    use hmac::Mac;

    #[tokio::test]
    async fn challenge_attempts_and_consumption_follow_the_callers_transaction() {
        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("connect to isolated SQLite");
        sqlx::raw_sql(include_str!("../migrations/0003_verification.sql"))
            .execute(&db)
            .await
            .expect("install verification schema");
        let key = [17; 32];
        let email = "signup@example.test";
        let code = "091807";
        let purpose = Purpose::Register;
        let now = unix_time().expect("read time for fixture expiry");
        let authentication_code = code_mac(&key, email, purpose, "reservation", code)
            .expect("initialize fixture verification MAC")
            .finalize()
            .into_bytes();
        sqlx::query(
            "INSERT INTO verification_codes
             (target, purpose, reservation_id, reserved_at, reservation_day, daily_count,
              active_id, active_mac, active_expires_at)
             VALUES (?, ?, 'reservation', ?, 0, 1, 'reservation', ?, ?)",
        )
        .bind(email)
        .bind(purpose.as_str())
        .bind(now)
        .bind(authentication_code.as_slice())
        .bind(now + LIFETIME)
        .execute(&db)
        .await
        .expect("store an active code with a leading zero");

        let mut tx = db
            .begin_with("BEGIN IMMEDIATE")
            .await
            .expect("begin invalid attempt");
        assert!(matches!(
            consume(&mut tx, &key, email, purpose, "000000").await,
            Err(ApiError::BadRequest)
        ));
        tx.commit().await.expect("persist rejected attempt");
        assert_eq!(attempts(&db).await, 1);

        let mut tx = db
            .begin_with("BEGIN IMMEDIATE")
            .await
            .expect("begin failed signup");
        consume(&mut tx, &key, email, purpose, code)
            .await
            .expect("consume before failed signup");
        tx.rollback()
            .await
            .expect("restore challenge when signup fails");
        assert_eq!(attempts(&db).await, 1);

        let mut tx = db
            .begin_with("BEGIN IMMEDIATE")
            .await
            .expect("begin successful signup");
        consume(&mut tx, &key, email, purpose, code)
            .await
            .expect("consume restored challenge");
        tx.commit().await.expect("commit successful signup");

        let mut tx = db
            .begin_with("BEGIN IMMEDIATE")
            .await
            .expect("begin duplicate signup");
        assert!(matches!(
            consume(&mut tx, &key, email, purpose, code).await,
            Err(ApiError::BadRequest)
        ));
    }

    async fn attempts(db: &SqlitePool) -> i64 {
        sqlx::query_scalar("SELECT attempts FROM verification_codes")
            .fetch_one(db)
            .await
            .expect("read the only fixture's attempts")
    }
}
