use axum::{
    Json, Router,
    extract::{
        DefaultBodyLimit, Path, State,
        rejection::{JsonRejection, PathRejection},
    },
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};

use super::persistence::{Note, Notes};

#[cfg(test)]
mod tests;

pub(super) fn routes(notes: Notes) -> Router {
    Router::new()
        .route(
            "/api/v1/notes",
            post(create).layer(DefaultBodyLimit::max(8 * 1024)),
        )
        .route("/api/v1/notes/{id}", get(find))
        .with_state(notes)
}

#[derive(Deserialize)]
struct NewNote {
    content: String,
}

#[derive(Serialize)]
struct NoteResponse {
    id: i32,
    content: String,
}

impl From<Note> for NoteResponse {
    fn from(note: Note) -> Self {
        Self {
            id: note.id,
            content: note.content,
        }
    }
}

async fn create(
    State(notes): State<Notes>,
    input: Result<Json<NewNote>, JsonRejection>,
) -> Result<(StatusCode, Json<NoteResponse>), NoteError> {
    let Json(input) = input.map_err(|_| NoteError::InvalidContent)?;
    let content = input.content.trim();
    if content.is_empty() || content.chars().count() > 200 {
        return Err(NoteError::InvalidContent);
    }

    let note = notes.create(content).await.map_err(NoteError::Database)?;
    Ok((StatusCode::CREATED, Json(note.into())))
}

async fn find(
    State(notes): State<Notes>,
    id: Result<Path<i32>, PathRejection>,
) -> Result<Json<NoteResponse>, NoteError> {
    let Path(id) = id.map_err(|_| NoteError::InvalidId)?;
    if id <= 0 {
        return Err(NoteError::InvalidId);
    }

    let note = notes
        .find(id)
        .await
        .map_err(NoteError::Database)?
        .ok_or(NoteError::NotFound)?;
    Ok(Json(note.into()))
}

enum NoteError {
    InvalidContent,
    InvalidId,
    NotFound,
    Database(sea_orm::DbErr),
}

#[derive(Serialize)]
struct ErrorResponse {
    error: &'static str,
}

impl IntoResponse for NoteError {
    fn into_response(self) -> Response {
        let (status, error) = match self {
            Self::InvalidContent => (StatusCode::BAD_REQUEST, "invalid_content"),
            Self::InvalidId => (StatusCode::BAD_REQUEST, "invalid_id"),
            Self::NotFound => (StatusCode::NOT_FOUND, "note_not_found"),
            Self::Database(error) => {
                eprintln!("note database request failed: {error}");
                (StatusCode::INTERNAL_SERVER_ERROR, "database_error")
            }
        };
        (status, Json(ErrorResponse { error })).into_response()
    }
}
