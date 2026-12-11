//! The reference schema as SeaORM migrations.

use sea_orm::{DatabaseConnection, DbErr};
use sea_orm_migration::prelude::*;

struct SqlMigration {
    name: &'static str,
    sql: &'static str,
}

impl MigrationName for SqlMigration {
    fn name(&self) -> &str {
        self.name
    }
}

#[async_trait::async_trait]
impl MigrationTrait for SqlMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(self.sql)
            .await?;
        Ok(())
    }
}

/// Returns the reference migrations in execution order.
///
/// Append them to the host's `MigratorTrait::migrations()` when the reference
/// tables share the host database.
#[must_use]
pub fn migrations() -> Vec<Box<dyn MigrationTrait>> {
    [
        (
            "account_team_0001_accounts",
            include_str!("../migrations/0001_accounts.sql"),
        ),
        (
            "account_team_0002_teams",
            include_str!("../migrations/0002_teams.sql"),
        ),
        (
            "account_team_0003_verification",
            include_str!("../migrations/0003_verification.sql"),
        ),
    ]
    .into_iter()
    .map(|(name, sql)| Box::new(SqlMigration { name, sql }) as Box<dyn MigrationTrait>)
    .collect()
}

struct Migrator;

impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        migrations()
    }
}

/// Applies the reference schema to an isolated or deliberately selected SQLite database.
///
/// # Errors
/// Returns the migration error if the schema could not be applied or recorded.
pub async fn migrate(db: &DatabaseConnection) -> Result<(), DbErr> {
    Migrator::up(db, None).await
}
