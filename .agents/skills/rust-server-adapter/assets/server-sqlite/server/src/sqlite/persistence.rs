use sea_orm::{
    ActiveModelTrait, ConnectOptions, Database, DatabaseConnection, DbErr, EntityTrait, Set,
};
use sea_orm_migration::MigratorTrait;

use super::migration::Migrator;

#[derive(Clone)]
pub(super) struct Notes(DatabaseConnection);

pub(super) struct Note {
    pub(super) id: i32,
    pub(super) content: String,
}

impl Notes {
    pub(super) async fn open(url: &str) -> Result<Self, DbErr> {
        let mut options = ConnectOptions::new(url);
        options.max_connections(1).sqlx_logging(false);
        let db = Database::connect(options).await?;
        Migrator::up(&db, None).await?;
        Ok(Self(db))
    }

    pub(super) async fn create(&self, content: &str) -> Result<Note, DbErr> {
        entity::ActiveModel {
            content: Set(content.to_owned()),
            ..Default::default()
        }
        .insert(&self.0)
        .await
        .map(Note::from)
    }

    pub(super) async fn find(&self, id: i32) -> Result<Option<Note>, DbErr> {
        entity::Entity::find_by_id(id)
            .one(&self.0)
            .await
            .map(|note| note.map(Note::from))
    }
}

impl From<entity::Model> for Note {
    fn from(note: entity::Model) -> Self {
        Self {
            id: note.id,
            content: note.content,
        }
    }
}

mod entity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "notes")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub content: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}
