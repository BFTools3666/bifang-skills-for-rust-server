use std::io;

use mongodb::{
    Client, Collection, Database,
    bson::{Document, doc, oid::ObjectId},
    options::Collation,
};

use crate::settings::Settings;

/// Connect to the configured MongoDB database and verify the connection with a ping.
///
/// # Errors
///
/// Returns an error when the connection settings are invalid or the ping fails.
pub async fn connect(settings: &Settings) -> anyhow::Result<Database> {
    let url = settings
        .database_url
        .clone()
        .filter(|url| url.starts_with("mongodb://") || url.starts_with("mongodb+srv://"))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "set BIFANG_DATABASE_URL to a mongodb:// or mongodb+srv:// connection URL",
            )
        })?;
    let name = settings
        .mongodb_database
        .clone()
        .filter(|name| {
            !name.is_empty()
                && name.len() < 64
                && !name.contains([
                    '\0', '/', '\\', '.', ' ', '"', '$', '*', '<', '>', ':', '|', '?',
                ])
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "set BIFANG_MONGODB_DATABASE to a valid MongoDB database name",
            )
        })?;

    let client = Client::with_uri_str(url).await.map_err(|_| {
        io::Error::other("could not create a MongoDB client from BIFANG_DATABASE_URL")
    })?;
    let database = client.database(&name);
    database
        .run_command(doc! { "ping": 1 })
        .await
        .map_err(|_| io::Error::other("could not ping the configured MongoDB database"))?;
    Ok(database)
}

/// CRUD operations for documents in a single authenticated tenant scope.
pub struct ScopedDocuments {
    collection: Collection<Document>,
    tenant_id: String,
    collation: Collation,
}

impl ScopedDocuments {
    /// Open a project-defined collection for a tenant identified by the application.
    ///
    /// # Errors
    ///
    /// Returns an error if the tenant ID is empty.
    pub fn new(database: &Database, collection: &str, tenant_id: &str) -> io::Result<Self> {
        if tenant_id.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "MongoDB document scope requires a tenant ID",
            ));
        }
        Ok(Self {
            collection: database.collection(collection),
            tenant_id: tenant_id.to_owned(),
            // Keep tenant IDs case-sensitive regardless of collection collation.
            collation: Collation::builder().locale("simple".to_owned()).build(),
        })
    }

    /// Store the payload under a generated ID at version 1 in this tenant's scope.
    pub async fn insert(&self, data: Document) -> mongodb::error::Result<ObjectId> {
        let id = ObjectId::new();
        self.collection
            .insert_one(doc! {
                "_id": id,
                "tenant_id": &self.tenant_id,
                "version": 1_i64,
                "data": data,
            })
            .await?;
        Ok(id)
    }

    /// Find a stored document and its current version in this tenant's scope.
    pub async fn find(&self, id: ObjectId) -> mongodb::error::Result<Option<Document>> {
        self.collection
            .find_one(self.filter(id))
            .collation(self.collation.clone())
            .await
    }

    /// Replace the payload and increment the version if the expected version matches.
    pub async fn update(
        &self,
        id: ObjectId,
        expected_version: i64,
        data: Document,
    ) -> mongodb::error::Result<bool> {
        let mut filter = self.filter(id);
        filter.insert("version", expected_version);
        let result = self
            .collection
            .update_one(
                filter,
                doc! {
                    "$set": { "data": data },
                    "$inc": { "version": 1_i64 },
                },
            )
            .collation(self.collation.clone())
            .await?;
        Ok(result.matched_count == 1)
    }

    /// Delete a document if its current version matches the expected version.
    pub async fn delete(
        &self,
        id: ObjectId,
        expected_version: i64,
    ) -> mongodb::error::Result<bool> {
        let mut filter = self.filter(id);
        filter.insert("version", expected_version);
        let result = self
            .collection
            .delete_one(filter)
            .collation(self.collation.clone())
            .await?;
        Ok(result.deleted_count == 1)
    }

    fn filter(&self, id: ObjectId) -> Document {
        doc! { "_id": id, "tenant_id": &self.tenant_id }
    }
}
