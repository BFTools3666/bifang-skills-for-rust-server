use std::{
    env, fs,
    path::PathBuf,
    process,
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header},
};
use serde_json::{Value, json};
use tower::ServiceExt;

use super::{Notes, routes};

struct TempDatabase(PathBuf);

impl TempDatabase {
    fn new() -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time after epoch")
            .as_nanos();
        let dir = env::temp_dir().join(format!("bifang-notes-{}-{stamp}", process::id()));
        fs::create_dir(&dir).expect("create test directory");
        Self(dir)
    }

    fn url(&self) -> String {
        format!(
            "sqlite://{}?mode=rwc",
            self.0.join("notes.sqlite3").display()
        )
    }
}

impl Drop for TempDatabase {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("could not clean test database directory: {error}");
        }
    }
}

async fn send(app: &Router, method: Method, uri: &str, body: Body) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header(header::CONTENT_TYPE, "application/json")
                .body(body)
                .expect("valid request"),
        )
        .await
        .expect("infallible router");

    let status = response.status();
    let body = to_bytes(response.into_body(), 4096)
        .await
        .expect("read JSON");
    (
        status,
        serde_json::from_slice(&body).expect("JSON response"),
    )
}

#[tokio::test]
async fn notes_are_validated_and_survive_reopening_the_migrated_file() {
    let file = TempDatabase::new();
    let url = file.url();
    let app = routes(Notes::open(&url).await.expect("open and migrate SQLite"));
    let content = "持久化测试".repeat(40);
    let (status, note) = send(
        &app,
        Method::POST,
        "/api/v1/notes",
        Body::from(json!({ "content": format!("  {content}  ") }).to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let id = note["id"].as_i64().filter(|id| *id > 0).expect("saved ID");
    assert_eq!(note, json!({ "id": id, "content": content }));
    let uri = format!("/api/v1/notes/{id}");
    assert_eq!(
        send(&app, Method::GET, &uri, Body::empty()).await,
        (StatusCode::OK, note.clone())
    );

    for body in [
        "{".to_owned(),
        json!({ "content": " \n " }).to_string(),
        json!({ "content": "界".repeat(201) }).to_string(),
    ] {
        assert_eq!(
            send(&app, Method::POST, "/api/v1/notes", Body::from(body)).await,
            (
                StatusCode::BAD_REQUEST,
                json!({ "error": "invalid_content" })
            )
        );
    }
    for bad_id in ["-1", "0", "abc"] {
        assert_eq!(
            send(
                &app,
                Method::GET,
                &format!("/api/v1/notes/{bad_id}"),
                Body::empty()
            )
            .await,
            (StatusCode::BAD_REQUEST, json!({ "error": "invalid_id" }))
        );
    }
    assert_eq!(
        send(&app, Method::GET, "/api/v1/notes/2147483647", Body::empty()).await,
        (StatusCode::NOT_FOUND, json!({ "error": "note_not_found" }))
    );

    drop(app);
    assert!(file.0.join("notes.sqlite3").is_file());
    let reopened = routes(
        Notes::open(&url)
            .await
            .expect("reopen and recheck migrations"),
    );
    assert_eq!(
        send(&reopened, Method::GET, &uri, Body::empty()).await,
        (StatusCode::OK, note)
    );
}
