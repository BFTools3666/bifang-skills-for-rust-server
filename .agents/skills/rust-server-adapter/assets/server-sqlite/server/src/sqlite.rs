use std::error::Error;

use sea_orm::{ConnectOptions, Database, DatabaseConnection};
use sea_orm_migration::MigratorTrait;

mod migration;

pub(crate) async fn connect() -> Result<DatabaseConnection, Box<dyn Error>> {
    std::fs::create_dir_all("data")?;
    let mut options = ConnectOptions::new("sqlite://data/app.sqlite3?mode=rwc");
    options.max_connections(1).sqlx_logging(false);
    let database = Database::connect(options).await?;
    migration::Migrator::up(&database, None).await?;
    Ok(database)
}
