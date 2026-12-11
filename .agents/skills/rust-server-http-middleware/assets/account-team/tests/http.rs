use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use bifang_reference_account_team::entity::verification_codes;
use bifang_reference_account_team::{Delivery, DeliveryFuture, JwtSettings, migrate, router};
use sea_orm::{
    ColumnTrait, ConnectOptions, Database, DatabaseConnection, EntityTrait, QueryFilter,
};
use serde_json::{Value, json};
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

async fn fixture() -> (Router, DatabaseConnection, Arc<TestDelivery>) {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(1).sqlx_logging(false);
    let db = Database::connect(options)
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
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .map(|value| value.to_str().expect("ASCII content type").to_owned())
        .unwrap_or_default();
    let bytes = to_bytes(response.into_body(), 64 * 1024)
        .await
        .expect("collect response");
    assert_eq!(
        actual,
        status,
        "{path}: {}",
        String::from_utf8_lossy(&bytes)
    );
    if status == StatusCode::NO_CONTENT {
        assert!(bytes.is_empty(), "{path}: 204 must not carry a body");
        return Value::Null;
    }
    let body: Value = serde_json::from_slice(&bytes).expect("response is JSON");
    if status.is_client_error() || status.is_server_error() {
        assert_eq!(content_type, "application/problem+json", "{path}");
        assert_eq!(body["status"], status.as_u16(), "{path}");
        assert!(body["code"].is_string(), "{path}: problem code");
    }
    body
}

async fn send_code(app: &Router, email: &str, scene: &str) -> Value {
    let receipt = call(
        app,
        Method::POST,
        &format!("{AUTH}/verification-code"),
        None,
        json!({"target": email, "targetType": "email", "scene": scene}),
        StatusCode::OK,
    )
    .await;
    assert!(receipt.get("code").is_none());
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
        StatusCode::CREATED,
    )
    .await;
    assert_eq!(account["email"], email);
    account["id"].as_str().expect("account id").to_owned()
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
    .await["token"]
        .clone()
}

fn access(token: &Value) -> &str {
    token["accessToken"].as_str().expect("access token string")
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
    assert_eq!(profile["account"]["id"], account_id);
    assert!(profile["org"]["id"].is_string());
    let refresh_path = format!("{AUTH}/refresh");
    let refresh = json!({"refreshToken": first["refreshToken"]});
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
    let refreshed = &refreshed["token"];
    call(
        &app,
        Method::POST,
        &format!("{AUTH}/logout"),
        Some(access(refreshed)),
        Value::Null,
        StatusCode::NO_CONTENT,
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
    for field in ["target", "mock", "scene", "expiresIn", "resendAfter"] {
        assert_eq!(ready[field], unknown[field]);
    }
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let active = verification_codes::Entity::find()
                .filter(verification_codes::Column::Target.eq(email))
                .filter(verification_codes::Column::Purpose.eq("reset_password"))
                .one(&db)
                .await
                .expect("read code activation")
                .is_some_and(|code| code.active_id.is_some());
            if active {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("reset delivery activates the code");
    let reset_path = format!("{AUTH}/password/reset");
    let reset = json!({"target":email,"targetType":"email","code":delivery.code(email),"newPassword":"changed-password"});
    call(
        &app,
        Method::POST,
        &reset_path,
        None,
        reset.clone(),
        StatusCode::NO_CONTENT,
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
    let org = context["current"].as_str().expect("default team id");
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
    let invite = &invite;
    call(
        &app,
        Method::POST,
        &format!("{TEAMS}/invitations/accept"),
        member_token,
        json!({"invitationId":invite["id"],"version":invite["version"]}),
        StatusCode::NO_CONTENT,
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
    let membership = membership_list["items"]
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
        StatusCode::NO_CONTENT,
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
    let role = role_list["items"]
        .as_array()
        .expect("roles list")
        .iter()
        .find(|item| item["code"] == "reader")
        .expect("created role");
    call(&app, Method::PUT, &format!("{TEAMS}/members/roles"), owner_token,
        json!({"organizationId":org,"memberId":membership["id"],"version":membership["version"],"roleIds":[role["id"]]}), StatusCode::NO_CONTENT).await;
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
        StatusCode::NO_CONTENT,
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

    // A removed member can be invited again and rejoins with the same membership.
    let find_member = |list: &Value| {
        list["items"]
            .as_array()
            .expect("members list")
            .iter()
            .find(|item| item["accountId"] == member_id)
            .cloned()
    };
    let before = call(
        &app,
        Method::GET,
        &members,
        owner_token,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let before = find_member(&before).expect("member before removal");
    call(
        &app,
        Method::POST,
        &format!("{TEAMS}/members/remove"),
        owner_token,
        json!({"organizationId":org,"memberId":before["id"],"version":before["version"]}),
        StatusCode::NO_CONTENT,
    )
    .await;
    let removed = call(
        &app,
        Method::GET,
        &members,
        owner_token,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert!(find_member(&removed).is_none());
    let reopened = call(
        &app,
        Method::POST,
        &format!("{TEAMS}/invitations"),
        owner_token,
        json!({"organizationId":org,"email":member}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(reopened["id"], invite["id"]);
    assert_eq!(reopened["status"], "pending");
    assert_eq!(
        reopened["version"],
        invite["version"].as_i64().expect("version") + 2
    );
    call(
        &app,
        Method::POST,
        &format!("{TEAMS}/invitations/accept"),
        member_token,
        json!({"invitationId":reopened["id"],"version":reopened["version"]}),
        StatusCode::NO_CONTENT,
    )
    .await;
    let rejoined = call(
        &app,
        Method::GET,
        &members,
        owner_token,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let rejoined = find_member(&rejoined).expect("member after rejoining");
    assert_eq!(rejoined["id"], before["id"]);
    assert_eq!(
        rejoined["version"],
        before["version"].as_i64().expect("version") + 2
    );
}
