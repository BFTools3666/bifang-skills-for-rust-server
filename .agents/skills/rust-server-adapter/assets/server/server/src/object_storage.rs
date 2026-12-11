//! Scoped object storage for application services.

use std::io;

use axum::body::Bytes;
#[cfg(any(
    feature = "storage-s3",
    feature = "storage-aliyun",
    feature = "storage-cos"
))]
use axum::http::Uri;
use futures_util::TryStreamExt;
use opendal::Operator;

use crate::settings::Settings;
#[cfg(feature = "storage-local")]
use std::{
    fs,
    path::{Path, PathBuf},
};

const MAX_OBJECT_BYTES: usize = 16 * 1024 * 1024;
const MAX_OBJECT_PATH_BYTES: usize = 1023;
const ENABLED_PROVIDERS: &[&str] = &[
    #[cfg(feature = "storage-local")]
    "local",
    #[cfg(feature = "storage-s3")]
    "s3",
    #[cfg(feature = "storage-aliyun")]
    "aliyun",
    #[cfg(feature = "storage-cos")]
    "cos",
];

/// Stores objects beneath an explicit scope chosen by the application.
///
/// Callers must authorize the scope before passing it to this service. The
/// component never derives scope from an object key.
#[derive(Clone)]
pub struct ObjectStorage {
    operator: Operator,
    #[cfg(feature = "storage-local")]
    local_root: Option<PathBuf>,
}

impl ObjectStorage {
    /// Builds the selected provider client from the deployment settings.
    ///
    /// # Errors
    ///
    /// Returns an error if the provider is disabled or the required deployment
    /// settings are missing or invalid. This does not probe the remote bucket.
    pub fn from_settings(settings: &Settings) -> anyhow::Result<Self> {
        let requested = optional_setting(
            "BIFANG_STORAGE_PROVIDER",
            settings.storage_provider.as_deref(),
        )?;
        let provider = select_provider(requested.as_deref())?;
        #[cfg(feature = "storage-local")]
        if provider == "local" {
            let directory = optional_setting(
                "BIFANG_STORAGE_LOCAL_DIR",
                settings.storage_local_dir.as_deref(),
            )?;
            return Self::from_local_directory(directory.as_deref().unwrap_or("data/storage"));
        }
        #[cfg(any(
            feature = "storage-s3",
            feature = "storage-aliyun",
            feature = "storage-cos"
        ))]
        {
            Self::from_cloud_settings(provider, settings)
        }
        #[cfg(not(any(
            feature = "storage-s3",
            feature = "storage-aliyun",
            feature = "storage-cos"
        )))]
        {
            Err(io::Error::other("object storage provider is not enabled").into())
        }
    }

    #[cfg(feature = "storage-local")]
    fn from_local_directory(directory: &str) -> anyhow::Result<Self> {
        fs::create_dir_all(directory)?;
        let root = fs::canonicalize(directory)?;
        // Keep staged writes on the same filesystem as their destination.
        let scratch = root.join(".bifang-tmp");
        fs::create_dir_all(&scratch)?;
        if !fs::symlink_metadata(&scratch)?.is_dir() {
            return Err(io::Error::other("local storage staging path must be a directory").into());
        }
        let utf8 = || io::Error::other("local storage directory must be UTF-8");
        let operator = Operator::new(
            opendal::services::Fs::default()
                .root(root.to_str().ok_or_else(utf8)?)
                .atomic_write_dir(scratch.to_str().ok_or_else(utf8)?),
        )?;
        Ok(Self {
            operator,
            local_root: Some(root),
        })
    }

    #[cfg(any(
        feature = "storage-s3",
        feature = "storage-aliyun",
        feature = "storage-cos"
    ))]
    fn from_cloud_settings(provider: &str, settings: &Settings) -> anyhow::Result<Self> {
        let endpoint = required_setting(
            "BIFANG_STORAGE_ENDPOINT",
            settings.storage_endpoint.as_deref(),
        )?;
        validate_endpoint(provider, &endpoint)?;
        let bucket = required_setting("BIFANG_STORAGE_BUCKET", settings.storage_bucket.as_deref())?;
        let key_id = required_setting(
            "BIFANG_STORAGE_ACCESS_KEY_ID",
            settings.storage_access_key_id.as_deref(),
        )?;
        let key_secret = required_setting(
            "BIFANG_STORAGE_ACCESS_KEY_SECRET",
            settings.storage_access_key_secret.as_deref(),
        )?;
        let token = optional_setting(
            "BIFANG_STORAGE_SECURITY_TOKEN",
            settings.storage_security_token.as_deref(),
        )?;

        // The facade's automatic registration feature is off. Install its HTTP
        // transport before any provider attempts a request.
        opendal::install_default();
        let operator = match provider {
            #[cfg(feature = "storage-s3")]
            "s3" => {
                let region =
                    optional_setting("BIFANG_STORAGE_REGION", settings.storage_region.as_deref())?;
                let mut builder = opendal::services::S3::default()
                    .endpoint(&endpoint)
                    .bucket(&bucket)
                    .region(region.as_deref().unwrap_or("us-east-1"))
                    .access_key_id(&key_id)
                    .secret_access_key(&key_secret)
                    .disable_config_load()
                    .disable_ec2_metadata();
                if let Some(token) = &token {
                    builder = builder.session_token(token);
                }
                Operator::new(builder)?
            }
            #[cfg(feature = "storage-aliyun")]
            "aliyun" => {
                let mut builder = opendal::services::Oss::default()
                    .endpoint(&endpoint)
                    .bucket(&bucket)
                    .access_key_id(&key_id)
                    .access_key_secret(&key_secret);
                if let Some(token) = &token {
                    builder = builder.security_token(token);
                }
                Operator::new(builder)?
            }
            #[cfg(feature = "storage-cos")]
            "cos" => {
                let mut builder = opendal::services::Cos::default()
                    .endpoint(&endpoint)
                    .bucket(&bucket)
                    .secret_id(&key_id)
                    .secret_key(&key_secret)
                    .disable_config_load();
                if let Some(token) = &token {
                    builder = builder.security_token(token);
                }
                Operator::new(builder)?
            }
            _ => return Err(io::Error::other("object storage provider is not enabled").into()),
        };
        Ok(Self {
            operator,
            #[cfg(feature = "storage-local")]
            local_root: None,
        })
    }

    async fn scoped_path(&self, scope: &str, key: &str) -> io::Result<String> {
        let path = object_path(scope, key)?;
        #[cfg(feature = "storage-local")]
        if let Some(root) = &self.local_root {
            return local_path(root, &path).await;
        }
        Ok(path)
    }

    /// Writes or replaces an object up to 16 MiB.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid scope or key, an oversized object, or a
    /// provider failure.
    pub async fn put(&self, scope: &str, key: &str, bytes: Bytes) -> io::Result<()> {
        let path = self.scoped_path(scope, key).await?;
        check_size(bytes.len())?;
        self.operator.write(&path, bytes).await?;
        Ok(())
    }

    /// Fetches an object up to 16 MiB, including an empty object.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid scope or key, an oversized object, or a
    /// provider failure. A missing object gives `io::ErrorKind::NotFound`.
    pub async fn get(&self, scope: &str, key: &str) -> io::Result<opendal::Buffer> {
        let path = self.scoped_path(scope, key).await?;
        let mut stream = self.operator.reader(&path).await?.into_stream(..).await?;
        let mut length = 0;
        let mut contents = Vec::new();
        while let Some(chunk) = stream.try_next().await? {
            length += chunk.len();
            check_size(length)?;
            contents.extend(chunk);
        }
        Ok(opendal::Buffer::from(contents))
    }

    /// Removes the current object at the key. A missing object counts as removed.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid scope or key, or a provider failure.
    pub async fn delete(&self, scope: &str, key: &str) -> io::Result<()> {
        let path = self.scoped_path(scope, key).await?;
        match self.operator.delete(&path).await {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == opendal::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}

fn select_provider(requested: Option<&str>) -> io::Result<&str> {
    match requested {
        Some(provider) if ENABLED_PROVIDERS.contains(&provider) => Ok(provider),
        Some(_) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "BIFANG_STORAGE_PROVIDER must name an enabled provider (local, s3, aliyun, or cos)",
        )),
        None if let [provider] = ENABLED_PROVIDERS => Ok(provider),
        None => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "BIFANG_STORAGE_PROVIDER is required when several providers are enabled",
        )),
    }
}

fn optional_setting(name: &str, value: Option<&str>) -> io::Result<Option<String>> {
    match value {
        Some(value) if !value.trim().is_empty() => Ok(Some(value.to_owned())),
        None => Ok(None),
        Some(_) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{name} must be nonempty"),
        )),
    }
}

#[cfg(any(
    feature = "storage-s3",
    feature = "storage-aliyun",
    feature = "storage-cos"
))]
fn required_setting(name: &str, value: Option<&str>) -> io::Result<String> {
    optional_setting(name, value)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, format!("{name} is required")))
}

#[cfg(any(
    feature = "storage-s3",
    feature = "storage-aliyun",
    feature = "storage-cos"
))]
fn validate_endpoint(provider: &str, endpoint: &str) -> io::Result<()> {
    if let Ok(uri) = endpoint.parse::<Uri>()
        && (uri.scheme_str() == Some("https")
            || (provider == "s3" && uri.scheme_str() == Some("http")))
        && uri
            .authority()
            .is_some_and(|host| !host.as_str().contains('@'))
        && matches!(uri.path(), "" | "/")
        && uri.query().is_none()
        && !endpoint.contains('#')
    {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "BIFANG_STORAGE_ENDPOINT must be an HTTPS origin (HTTP is also supported for S3)",
    ))
}

fn object_path(scope: &str, key: &str) -> io::Result<String> {
    let valid_segment = |segment: &str| {
        !matches!(segment, "" | "." | "..")
            && segment
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    };
    if scope.len() > 128 || !valid_segment(scope) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "object scope must be one ASCII identifier of at most 128 bytes",
        ));
    }
    if scope.len().saturating_add(1).saturating_add(key.len()) > MAX_OBJECT_PATH_BYTES
        || !key.split('/').all(valid_segment)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "object key must be a relative path of ASCII identifiers",
        ));
    }
    Ok(format!("{scope}/{key}"))
}

#[cfg(feature = "storage-local")]
async fn local_path(root: &Path, path: &str) -> io::Result<String> {
    let mut parts = Vec::new();
    for segment in path.split('/') {
        // Keep filesystem components small. Distinguish the last chunk of
        // each key segment and escape characters with filesystem aliases.
        let mut chunks = segment.as_bytes().chunks(64).peekable();
        while let Some(chunk) = chunks.next() {
            let mut encoded = String::with_capacity(chunk.len() + 1);
            encoded.push(if chunks.peek().is_some() { '+' } else { '_' });
            let hex = b"0123456789abcdef";
            for &byte in chunk {
                if byte.is_ascii_uppercase() || byte == b'.' {
                    encoded.push('~');
                    encoded.push(hex[(byte >> 4) as usize].into());
                    encoded.push(hex[(byte & 0x0f) as usize].into());
                } else {
                    encoded.push(byte.into());
                }
            }
            parts.push(encoded);
        }
    }
    // A key can be both an object and the prefix of another key.
    parts.push("object".into());
    let mut destination = root.to_path_buf();
    for part in &parts {
        destination.push(part);
        match tokio::fs::symlink_metadata(&destination).await {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "local storage cannot follow symbolic links",
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => break,
            Err(error) => return Err(error),
        }
    }
    Ok(parts.join("/"))
}

fn check_size(length: usize) -> io::Result<()> {
    if length > MAX_OBJECT_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            "object exceeds 16 MiB",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_paths_with_ambiguous_segments() {
        assert_eq!(
            object_path("tenant-a", "exports/demo.csv").unwrap(),
            "tenant-a/exports/demo.csv"
        );
        for key in [
            "",
            "/a",
            "a/",
            "a//b",
            "../a",
            "a/./b",
            "a/../b",
            "a\\b",
            "a/%2e%2e/b",
        ] {
            assert_eq!(
                object_path("tenant-a", key).unwrap_err().kind(),
                io::ErrorKind::InvalidInput,
                "{key}"
            );
        }
        for scope in ["", "..", "tenant/a"] {
            assert!(object_path(scope, "file").is_err());
        }
    }

    #[cfg(any(
        feature = "storage-s3",
        feature = "storage-aliyun",
        feature = "storage-cos"
    ))]
    #[test]
    fn rejects_an_endpoint_with_path_query_or_credentials() {
        assert!(validate_endpoint("s3", "http://127.0.0.1:9000").is_ok());
        assert!(validate_endpoint("aliyun", "https://oss-cn-hangzhou.aliyuncs.com").is_ok());
        assert!(validate_endpoint("cos", "http://example.com").is_err());
        for endpoint in [
            "https://example.com/bucket",
            "https://example.com/?key=value",
            "https://user@example.com",
            "https://example.com/#key",
            "example.com",
        ] {
            assert!(validate_endpoint("s3", endpoint).is_err(), "{endpoint}");
        }
    }

    #[cfg(feature = "storage-local")]
    #[tokio::test]
    async fn local_objects_persist_and_keep_scope_and_key_case_distinct() {
        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let fixture =
            Fixture(std::env::temp_dir().join(format!("bifang-storage-{}", uuid::Uuid::new_v4())));
        let directory = fixture.0.join("objects");
        let directory = directory.to_str().expect("UTF-8 test directory");
        let storage = ObjectStorage::from_local_directory(directory).expect("create local storage");
        let long_key = "Z".repeat(255);
        let objects = [
            ("Tenant", "exports/Report.csv", "upper"),
            ("tenant", "exports/Report.csv", "different tenant"),
            ("Tenant", "exports/report.csv", "different key"),
            ("Tenant", "exports", "shared prefix"),
            ("Tenant", long_key.as_str(), "long component"),
        ];
        for (scope, key, contents) in objects {
            storage
                .put(scope, key, Bytes::from_static(contents.as_bytes()))
                .await
                .expect("store object");
        }
        drop(storage);
        let storage = ObjectStorage::from_local_directory(directory).expect("reopen local storage");
        for (scope, key, contents) in objects {
            assert_eq!(
                storage
                    .get(scope, key)
                    .await
                    .expect("read durable object")
                    .to_bytes(),
                contents
            );
        }
        storage
            .delete("Tenant", "exports/Report.csv")
            .await
            .expect("delete object");
        assert_eq!(
            storage
                .get("Tenant", "exports/Report.csv")
                .await
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
        assert_eq!(
            storage
                .get("tenant", "exports/Report.csv")
                .await
                .expect("other tenant's object")
                .to_bytes(),
            "different tenant"
        );
    }

    #[tokio::test]
    async fn stores_scoped_objects_and_bounds_reads_and_writes() {
        let operator = Operator::new(opendal::services::Memory::default()).unwrap();
        let storage = ObjectStorage {
            operator,
            #[cfg(feature = "storage-local")]
            local_root: None,
        };

        storage
            .put("a", "report", Bytes::from_static(b"example"))
            .await
            .unwrap();
        assert_eq!(
            storage.get("a", "report").await.unwrap().to_bytes(),
            "example"
        );
        assert_eq!(
            storage.get("b", "report").await.unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        storage.put("a", "empty", Bytes::new()).await.unwrap();
        assert!(storage.get("a", "empty").await.unwrap().is_empty());

        let oversized = Bytes::from(vec![0; MAX_OBJECT_BYTES + 1]);
        assert_eq!(
            storage
                .put("a", "report", oversized.clone())
                .await
                .unwrap_err()
                .kind(),
            io::ErrorKind::FileTooLarge
        );
        assert_eq!(
            storage.get("a", "report").await.unwrap().to_bytes(),
            "example"
        );
        storage
            .operator
            .write("a/external", oversized)
            .await
            .unwrap();
        assert_eq!(
            storage.get("a", "external").await.unwrap_err().kind(),
            io::ErrorKind::FileTooLarge
        );

        storage.delete("a", "report").await.unwrap();
        storage.delete("a", "report").await.unwrap();
        assert_eq!(
            storage.get("a", "report").await.unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }
}
