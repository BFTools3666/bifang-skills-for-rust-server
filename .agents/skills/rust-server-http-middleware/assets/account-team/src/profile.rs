//! Register and read an account together with its personal team.

use axum::{
    Router,
    extract::State,
    response::Response,
    routing::{get, post},
};
use sea_orm::{ActiveValue::Set, EntityTrait};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::account::{Session, hash_password, load_account, verify_code};
use crate::{
    ApiError, ApiJson, AppState, begin_immediate, created,
    entity::accounts,
    ok, team,
    verification::{Purpose, normalize_email},
};

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/auth/register", post(register))
        .route("/api/v1/auth/profile", get(profile))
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

async fn profile(State(state): State<AppState>, session: Session) -> Result<Response, ApiError> {
    let account = load_account(&state.db, session.account_id()).await?;
    let org = team::personal_team(&state.db, session.account_id()).await?;
    Ok(ok(json!({"account": account, "org": org})))
}
