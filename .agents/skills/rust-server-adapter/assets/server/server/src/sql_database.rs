use std::io;

use sea_orm::{ConnectOptions, Database, DatabaseConnection};
use sea_orm_migration::prelude::*;

use crate::settings::Settings;

/// Connect to the configured PostgreSQL or MySQL database and apply project migrations.
///
/// # Errors
///
/// Returns an error when the connection URL, database connection, or migration fails.
pub async fn connect(settings: &Settings) -> anyhow::Result<DatabaseConnection> {
    let url = settings.database_url.clone().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "set BIFANG_DATABASE_URL to the server database connection URL",
        )
    })?;
    let (scheme, _) = url.split_once("://").unwrap_or_default();
    let supported = (cfg!(feature = "postgres") && matches!(scheme, "postgres" | "postgresql"))
        || (cfg!(feature = "mysql") && scheme == "mysql");
    if !supported {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "BIFANG_DATABASE_URL must match an enabled PostgreSQL or MySQL driver",
        )
        .into());
    }

    let mut options = ConnectOptions::new(url);
    options.sqlx_logging(false);
    let database = Database::connect(options)
        .await
        .map_err(|_| io::Error::other("could not connect using BIFANG_DATABASE_URL"))?;
    Migrator::up(&database, None)
        .await
        .map_err(|_| io::Error::other("could not apply server database migrations"))?;
    Ok(database)
}

struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        Vec::new()
    }
}
