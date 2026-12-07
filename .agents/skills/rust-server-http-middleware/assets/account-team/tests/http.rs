use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use bifang_reference_account_team::{Delivery, DeliveryFuture, JwtSettings, migrate, router};
use serde_json::{Value, json};
use sqlx::SqlitePool;
use sqlx::sqlite::SqlitePoolOptions;
use tower::ServiceExt;

const AUTH: &str = "/api/v1/auth";
const TEAMS: &str = "/api/v1/auth/teams";
const PASSWORD: &str = "fixture-password";

#[derive(Default)]
struct TestDelivery(Mutex<HashMap<String, String>>);

impl TestDelivery {
    fn code(&self, target: &str) -> String {
        self.0.lock().expect("test delivery lock")[target].clone()
    }
}

impl Delivery for TestDelivery {
    fn send<'a>(&'a self, target: &'a str, code: &'a str) -> DeliveryFuture<'a> {
        Box::pin(async move {
            self.0
                .lock()
                .expect("test delivery lock")
                .insert(target.into(), code.into());
            Ok(())
        })
    }
}

async fn fixture() -> (Router, SqlitePool, Arc<TestDelivery>) {
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("open isolated SQLite");
    migrate(&db)
        .await
        .expect("migrate twice-safe domain schema");
    migrate(&db)
        .await
        .expect("repeat migrations without writes");
    let delivery = Arc::new(TestDelivery::default());
    let jwt = JwtSettings::new([7; 32], "test-auth", 60, 600).expect("test jwt configuration");
    let app = router(db.clone(), jwt, [11; 32], delivery.clone()).expect("build test routes");
    (app, db, delivery)
}

async fn call(
    app: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    body: Value,
    status: StatusCode,
) -> Value {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("x-request-id", "test-request");
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let input = if body.is_null() {
        Body::empty()
    } else {
        request = request.header(header::CONTENT_TYPE, "application/json");
        Body::from(body.to_string())
    };
    let response = app
        .clone()
        .oneshot(request.body(input).expect("valid HTTP request"))
        .await
        .expect("run Axum request");
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let actual = response.status();
    let bytes = to_bytes(response.into_body(), 64 * 1024)
        .await
        .expect("collect response");
    assert_eq!(
        actual,
        status,
        "{path}: {}",
        String::from_utf8_lossy(&bytes)
    );
    if bytes.is_empty() {
        return Value::Null;
    }
    serde_json::from_slice(&bytes).expect("response is JSON")
}

async fn send_code(app: &Router, email: &str, scene: &str) -> Value {
    let receipt = call(
        app,
        Method::POST,
        &format!("{AUTH}/verification-code"),
        None,
        json!({"target": email, "target_type": "email", "scene": scene}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(receipt["model"], "verification.code");
    assert!(receipt["data"].get("code").is_none());
    receipt
}

async fn signup(app: &Router, delivery: &TestDelivery, email: &str) -> String {
    send_code(app, email, "register").await;
    let account = call(
        app,
        Method::POST,
        &format!("{AUTH}/register"),
        None,
        json!({"email":email,"password":PASSWORD,"code":delivery.code(email)}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(account["data"]["email"], email);
    account["data"]["id"]
        .as_str()
        .expect("account id")
        .to_owned()
}

async fn login(app: &Router, email: &str, password: &str) -> Value {
    call(
        app,
        Method::POST,
        &format!("{AUTH}/login"),
        None,
        json!({"account":email,"password":password}),
        StatusCode::OK,
    )
    .await["data"]["token"]
        .clone()
}

fn access(token: &Value) -> &str {
    token["access_token"].as_str().expect("access token string")
}

#[tokio::test]
async fn account_refresh_logout_and_reset_use_current_durable_state() {
    let (app, db, delivery) = fixture().await;
    let email = "member@example.test";
    let account_id = signup(&app, &delivery, email).await;
    let first = login(&app, email, PASSWORD).await;
    let second = login(&app, email, PASSWORD).await;
    let profile_path = format!("{AUTH}/profile");
    let profile = call(
        &app,
        Method::GET,
        &profile_path,
        Some(access(&first)),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(profile["data"]["account"]["id"], account_id);
    assert!(profile["data"]["org"]["id"].is_string());
    let refresh_path = format!("{AUTH}/refresh");
    let refresh = json!({"refresh_token": first["refresh_token"]});
    let refreshed = call(
        &app,
        Method::POST,
        &refresh_path,
        None,
        refresh.clone(),
        StatusCode::OK,
    )
    .await;
    call(
        &app,
        Method::POST,
        &refresh_path,
        None,
        refresh,
        StatusCode::UNAUTHORIZED,
    )
    .await;
    let refreshed = &refreshed["data"]["token"];
    call(
        &app,
        Method::POST,
        &format!("{AUTH}/logout"),
        Some(access(refreshed)),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    for token in [&first, &second, refreshed] {
        call(
            &app,
            Method::GET,
            &profile_path,
            Some(access(token)),
            Value::Null,
            StatusCode::UNAUTHORIZED,
        )
        .await;
    }

    let before_reset = login(&app, email, PASSWORD).await;
    let ready = send_code(&app, email, "reset_password").await;
    let unknown = send_code(&app, "missing@example.test", "reset_password").await;
    for field in ["target", "mock", "scene", "expires_in", "resend_after"] {
        assert_eq!(ready["data"][field], unknown["data"][field]);
    }
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let active: bool = sqlx::query_scalar("SELECT active_id IS NOT NULL FROM verification_codes WHERE target = ? AND purpose = 'reset_password'")
                .bind(email).fetch_one(&db).await.expect("read code activation");
            if active { break; }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("reset delivery activates the code");
    let reset_path = format!("{AUTH}/password/reset");
    let reset = json!({"target":email,"target_type":"email","code":delivery.code(email),"new_password":"changed-password"});
    call(
        &app,
        Method::POST,
        &reset_path,
        None,
        reset.clone(),
        StatusCode::OK,
    )
    .await;
    call(
        &app,
        Method::POST,
        &reset_path,
        None,
        reset,
        StatusCode::BAD_REQUEST,
    )
    .await;
    call(
        &app,
        Method::GET,
        &profile_path,
        Some(access(&before_reset)),
        Value::Null,
        StatusCode::UNAUTHORIZED,
    )
    .await;
    login(&app, email, "changed-password").await;
}

#[tokio::test]
async fn team_membership_does_not_grant_permissions_and_role_revocation_takes_effect() {
    let (app, _, delivery) = fixture().await;
    let owner = "owner@example.test";
    let member = "guest@example.test";
    signup(&app, &delivery, owner).await;
    let member_id = signup(&app, &delivery, member).await;
    let owner_token = login(&app, owner, PASSWORD).await;
    let member_token = login(&app, member, PASSWORD).await;
    let owner_token = Some(access(&owner_token));
    let member_token = Some(access(&member_token));
    let context = call(
        &app,
        Method::GET,
        &format!("{TEAMS}/context"),
        owner_token,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let org = context["data"]["current"]
        .as_str()
        .expect("default team id");
    let members = format!("{TEAMS}/members?organizationId={org}");
    let roles = format!("{TEAMS}/roles?organizationId={org}");
    call(
        &app,
        Method::GET,
        &members,
        member_token,
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    let invite = call(
        &app,
        Method::POST,
        &format!("{TEAMS}/invitations"),
        owner_token,
        json!({"organizationId":org,"email":member}),
        StatusCode::OK,
    )
    .await;
    let invite = &invite["data"];
    call(
        &app,
        Method::POST,
        &format!("{TEAMS}/invitations/accept"),
        member_token,
        json!({"invitationId":invite["id"],"version":invite["version"]}),
        StatusCode::OK,
    )
    .await;
    call(
        &app,
        Method::GET,
        &members,
        member_token,
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    let membership_list = call(
        &app,
        Method::GET,
        &members,
        owner_token,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let membership = membership_list["data"]["items"]
        .as_array()
        .expect("members list")
        .iter()
        .find(|item| item["accountId"] == member_id)
        .expect("invited team member");
    call(
        &app,
        Method::POST,
        &format!("{TEAMS}/roles"),
        owner_token,
        json!({"organizationId":org,"code":"reader","name":"Reader","codes":["team.members.read"]}),
        StatusCode::OK,
    )
    .await;
    let role_list = call(
        &app,
        Method::GET,
        &roles,
        owner_token,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let role = role_list["data"]["items"]
        .as_array()
        .expect("roles list")
        .iter()
        .find(|item| item["code"] == "reader")
        .expect("created role");
    call(&app, Method::PUT, &format!("{TEAMS}/members/roles"), owner_token,
        json!({"organizationId":org,"memberId":membership["id"],"version":membership["version"],"roleIds":[role["id"]]}), StatusCode::OK).await;
    call(
        &app,
        Method::GET,
        &members,
        member_token,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    call(
        &app,
        Method::POST,
        &format!("{TEAMS}/roles/remove"),
        member_token,
        json!({"organizationId":org,"roleId":role["id"],"version":role["version"]}),
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &app,
        Method::POST,
        &format!("{TEAMS}/roles/remove"),
        owner_token,
        json!({"organizationId":org,"roleId":role["id"],"version":role["version"]}),
        StatusCode::OK,
    )
    .await;
    call(
        &app,
        Method::GET,
        &members,
        member_token,
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
}
