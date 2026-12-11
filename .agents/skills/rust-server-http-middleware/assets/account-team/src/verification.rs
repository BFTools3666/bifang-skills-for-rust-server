//! Email challenge delivery, rate limits, and transactional consumption.

use std::{
    future::Future,
    pin::Pin,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    Router,
    extract::{DefaultBodyLimit, State},
    response::Response,
    routing::post,
};
use hmac::{Hmac, KeyInit, Mac};
use sea_orm::sea_query::{Alias, Expr, ExprTrait, OnConflict, Query};
use sea_orm::{
    ActiveValue::Set, ColumnTrait, Condition, DatabaseTransaction, EntityTrait, PaginatorTrait,
    QueryFilter, QuerySelect,
};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use uuid::Uuid;

use crate::entity::{accounts, verification_codes};
use crate::{ApiError, ApiJson, AppState, begin_immediate, ok};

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
#[serde(rename_all = "camelCase")]
struct SendRequest {
    target: String,
    target_type: String,
    scene: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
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
    ApiJson(request): ApiJson<SendRequest>,
) -> Result<Response, ApiError> {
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
    Ok(ok(receipt))
}

async fn reserve(state: &AppState, reservation: &Reservation, now: i64) -> Result<bool, ApiError> {
    use verification_codes::Column;

    let tx = begin_immediate(&state.db).await?;
    let stored = |column: Column| Expr::col((verification_codes::Entity, column));
    let excluded = |column: Column| Expr::col((Alias::new("excluded"), column));
    // Reserve a new challenge only after the resend interval and within the daily quota.
    let reserve_again = OnConflict::columns([Column::Target, Column::Purpose])
        .update_columns([
            Column::ReservationId,
            Column::ReservedAt,
            Column::ReservationDay,
        ])
        .value(
            Column::DailyCount,
            Expr::case(
                stored(Column::ReservationDay)
                    .equals((Alias::new("excluded"), Column::ReservationDay)),
                stored(Column::DailyCount).add(1),
            )
            .finally(1),
        )
        .action_and_where(
            stored(Column::ReservedAt)
                .lte(excluded(Column::ReservedAt).sub(RESEND_INTERVAL))
                .and(
                    stored(Column::ReservationDay)
                        .ne(excluded(Column::ReservationDay))
                        .or(stored(Column::DailyCount).lt(DAILY_LIMIT)),
                ),
        )
        .to_owned();
    let reserved = verification_codes::Entity::insert(verification_codes::ActiveModel {
        target: Set(reservation.target.clone()),
        purpose: Set(reservation.purpose.as_str().to_owned()),
        reservation_id: Set(Some(reservation.id.clone())),
        reserved_at: Set(now),
        reservation_day: Set(now / SECONDS_PER_DAY),
        daily_count: Set(1),
        ..Default::default()
    })
    .on_conflict(reserve_again)
    .exec_without_returning(&tx)
    .await?;
    if reserved == 0 {
        return Err(ApiError::TooManyRequests);
    }
    let eligible = match reservation.purpose {
        Purpose::Register => true,
        Purpose::ResetPassword => {
            accounts::Entity::find()
                .filter(accounts::Column::Email.eq(reservation.target.as_str()))
                .filter(accounts::Column::Enabled.eq(true))
                .count(&tx)
                .await?
                > 0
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
    if reservation.expires_at <= unix_time()? {
        return Err(ApiError::Unavailable);
    }
    let mut activation = verification_codes::Entity::update_many()
        .col_expr(
            verification_codes::Column::ActiveId,
            Expr::value(reservation.id.clone()),
        )
        .col_expr(
            verification_codes::Column::ActiveMac,
            Expr::value(mac.finalize().into_bytes().to_vec()),
        )
        .col_expr(
            verification_codes::Column::ActiveExpiresAt,
            Expr::value(reservation.expires_at),
        )
        .col_expr(verification_codes::Column::Attempts, Expr::value(0))
        .filter(verification_codes::Column::Target.eq(reservation.target.as_str()))
        .filter(verification_codes::Column::Purpose.eq(reservation.purpose.as_str()))
        .filter(verification_codes::Column::ReservationId.eq(reservation.id.as_str()));
    if reservation.purpose == Purpose::ResetPassword {
        // The account may have been disabled while the code was being delivered.
        activation = activation.filter(Expr::exists(
            Query::select()
                .expr(Expr::val(1))
                .from(accounts::Entity)
                .and_where(accounts::Column::Email.eq(reservation.target.as_str()))
                .and_where(accounts::Column::Enabled.eq(true))
                .to_owned(),
        ));
    }
    if activation.exec(&state.db).await?.rows_affected == 0 {
        return Err(ApiError::Unavailable);
    }
    Ok(())
}

/// Record an invalid attempt or consume the active code inside the caller's write transaction.
///
/// Call before unrelated writes. Commit `BadRequest` to retain an attempt, and commit success only
/// with the related business write.
pub(crate) async fn consume(
    tx: &DatabaseTransaction,
    key: &[u8; 32],
    target: &str,
    purpose: Purpose,
    code: &str,
) -> Result<(), ApiError> {
    use verification_codes::Column;

    let active = verification_codes::Entity::find()
        .select_only()
        .columns([Column::ActiveId, Column::ActiveMac])
        .filter(Column::Target.eq(target))
        .filter(Column::Purpose.eq(purpose.as_str()))
        .filter(Column::ActiveExpiresAt.gt(unix_time()?))
        .filter(Column::Attempts.lt(ATTEMPT_LIMIT))
        .into_tuple::<(Option<String>, Option<Vec<u8>>)>()
        .one(tx)
        .await?;
    let (Some(id), Some(expected)) = active.ok_or(ApiError::BadRequest)? else {
        return Err(ApiError::BadRequest);
    };
    let this_code = || {
        Condition::all()
            .add(Column::Target.eq(target))
            .add(Column::Purpose.eq(purpose.as_str()))
            .add(Column::ActiveId.eq(id.as_str()))
    };
    if code.len() != CODE_LENGTH
        || !code.bytes().all(|byte| byte.is_ascii_digit())
        || code_mac(key, target, purpose, &id, code)?
            .verify_slice(&expected)
            .is_err()
    {
        verification_codes::Entity::update_many()
            .col_expr(Column::Attempts, Expr::col(Column::Attempts).add(1))
            .filter(this_code())
            .exec(tx)
            .await?;
        return Err(ApiError::BadRequest);
    }
    let result = verification_codes::Entity::update_many()
        .col_expr(Column::ActiveId, Expr::value(Option::<String>::None))
        .col_expr(Column::ActiveMac, Expr::value(Option::<Vec<u8>>::None))
        .col_expr(Column::ActiveExpiresAt, Expr::value(Option::<i64>::None))
        .col_expr(Column::ReservationId, Expr::value(Option::<String>::None))
        .col_expr(Column::Attempts, Expr::value(0))
        .filter(this_code())
        .exec(tx)
        .await?;
    if result.rows_affected != 1 {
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
    use std::sync::Arc;

    use sea_orm::{
        ActiveValue::Set, ConnectOptions, ConnectionTrait, Database, DatabaseConnection,
        EntityTrait, QuerySelect,
    };

    use super::{
        ApiError, DAILY_LIMIT, Delivery, DeliveryFuture, LIFETIME, Purpose, RESEND_INTERVAL,
        Reservation, SECONDS_PER_DAY, code_mac, consume, reserve, unix_time, verification_codes,
    };
    use crate::{AppState, JwtSettings, begin_immediate};
    use hmac::Mac;

    struct AcceptingDelivery;

    impl Delivery for AcceptingDelivery {
        fn send<'a>(&'a self, _: &'a str, _: &'a str) -> DeliveryFuture<'a> {
            Box::pin(async { Ok(()) })
        }
    }

    async fn verification_database() -> DatabaseConnection {
        let mut options = ConnectOptions::new("sqlite::memory:");
        options.max_connections(1).sqlx_logging(false);
        let db = Database::connect(options)
            .await
            .expect("connect to isolated SQLite");
        db.execute_unprepared(include_str!("../migrations/0003_verification.sql"))
            .await
            .expect("install verification schema");
        db
    }

    #[tokio::test]
    async fn reservations_respect_the_resend_interval_and_daily_quota() {
        let state = AppState {
            db: verification_database().await,
            jwt: JwtSettings::new([29; 32], "reference-account", 60, 600).expect("test JWT"),
            verification_key: [7; 32],
            delivery: Arc::new(AcceptingDelivery),
        };
        let reserve_at = |now: i64| {
            let reservation = Reservation {
                target: "quota@example.test".to_owned(),
                purpose: Purpose::Register,
                id: format!("reservation-{now}"),
                expires_at: now + LIFETIME,
            };
            let state = state.clone();
            async move { reserve(&state, &reservation, now).await }
        };
        let day = 20_000 * SECONDS_PER_DAY;
        assert_eq!(reserve_at(day).await, Ok(true));
        assert_eq!(
            reserve_at(day + RESEND_INTERVAL - 1).await,
            Err(ApiError::TooManyRequests),
            "a resend inside the interval is rejected"
        );
        let mut now = day;
        for _ in 1..DAILY_LIMIT {
            now += RESEND_INTERVAL;
            assert_eq!(reserve_at(now).await, Ok(true));
        }
        assert_eq!(
            reserve_at(now + RESEND_INTERVAL).await,
            Err(ApiError::TooManyRequests),
            "the daily quota is exhausted"
        );
        assert_eq!(reserve_at(day + SECONDS_PER_DAY).await, Ok(true));
        let daily_count: i64 = verification_codes::Entity::find()
            .select_only()
            .column(verification_codes::Column::DailyCount)
            .into_tuple()
            .one(&state.db)
            .await
            .expect("read the reservation")
            .expect("the reservation exists");
        assert_eq!(daily_count, 1, "the quota restarts on the next day");
    }

    #[tokio::test]
    async fn challenge_attempts_and_consumption_follow_the_callers_transaction() {
        let db = verification_database().await;
        let key = [17; 32];
        let email = "signup@example.test";
        let code = "091807";
        let purpose = Purpose::Register;
        let now = unix_time().expect("read time for fixture expiry");
        let authentication_code = code_mac(&key, email, purpose, "reservation", code)
            .expect("initialize fixture verification MAC")
            .finalize()
            .into_bytes();
        verification_codes::Entity::insert(verification_codes::ActiveModel {
            target: Set(email.to_owned()),
            purpose: Set(purpose.as_str().to_owned()),
            reservation_id: Set(Some("reservation".to_owned())),
            reserved_at: Set(now),
            reservation_day: Set(0),
            daily_count: Set(1),
            active_id: Set(Some("reservation".to_owned())),
            active_mac: Set(Some(authentication_code.to_vec())),
            active_expires_at: Set(Some(now + LIFETIME)),
            ..Default::default()
        })
        .exec_without_returning(&db)
        .await
        .expect("store an active code with a leading zero");

        let tx = begin_immediate(&db).await.expect("begin invalid attempt");
        assert!(matches!(
            consume(&tx, &key, email, purpose, "000000").await,
            Err(ApiError::BadRequest)
        ));
        tx.commit().await.expect("persist rejected attempt");
        assert_eq!(attempts(&db).await, 1);

        let tx = begin_immediate(&db).await.expect("begin failed signup");
        consume(&tx, &key, email, purpose, code)
            .await
            .expect("consume before failed signup");
        tx.rollback()
            .await
            .expect("restore challenge when signup fails");
        assert_eq!(attempts(&db).await, 1);

        let tx = begin_immediate(&db).await.expect("begin successful signup");
        consume(&tx, &key, email, purpose, code)
            .await
            .expect("consume restored challenge");
        tx.commit().await.expect("commit successful signup");

        let tx = begin_immediate(&db).await.expect("begin duplicate signup");
        assert!(matches!(
            consume(&tx, &key, email, purpose, code).await,
            Err(ApiError::BadRequest)
        ));
    }

    async fn attempts(db: &DatabaseConnection) -> i64 {
        verification_codes::Entity::find()
            .select_only()
            .column(verification_codes::Column::Attempts)
            .into_tuple()
            .one(db)
            .await
            .expect("read the only fixture's attempts")
            .expect("the fixture row exists")
    }
}
