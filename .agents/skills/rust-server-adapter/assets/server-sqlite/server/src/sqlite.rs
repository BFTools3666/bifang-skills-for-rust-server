use std::error::Error;

use axum::Router;

mod migration;
mod notes;
mod persistence;

pub(crate) async fn routes() -> Result<Router, Box<dyn Error>> {
    std::fs::create_dir_all("data")?;
    let notes = persistence::Notes::open("sqlite://data/notes.sqlite3?mode=rwc").await?;
    Ok(notes::routes(notes))
}
