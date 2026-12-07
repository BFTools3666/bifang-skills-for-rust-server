//! Scoped object storage for application services.

use std::{env, error::Error, io};

use axum::{body::Bytes, http::Uri};
use futures_util::TryStreamExt;
use opendal::Operator;

const MAX_OBJECT_BYTES: usize = 16 * 1024 * 1024;
const MAX_OBJECT_PATH_BYTES: usize = 1023;
const ENABLED_PROVIDERS: &[&str] = &[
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
}

impl ObjectStorage {
    /// Builds the selected provider client using explicit environment configuration.
    ///
    /// # Errors
    ///
    /// Returns an error if the provider is disabled or the required deployment
    /// settings are missing or invalid. This does not probe the remote bucket.
    pub fn from_env() -> Result<Self, Box<dyn Error>> {
        let requested = optional_setting("BIFANG_STORAGE_PROVIDER")?;
        let provider = select_provider(requested.as_deref())?;
        let endpoint = required_setting("BIFANG_STORAGE_ENDPOINT")?;
        validate_endpoint(provider, &endpoint)?;
        let bucket = required_setting("BIFANG_STORAGE_BUCKET")?;
        let key_id = required_setting("BIFANG_STORAGE_ACCESS_KEY_ID")?;
        let key_secret = required_setting("BIFANG_STORAGE_ACCESS_KEY_SECRET")?;
        let token = optional_setting("BIFANG_STORAGE_SECURITY_TOKEN")?;

        // The facade's automatic registration feature is off. Install its HTTP
        // transport before any provider attempts a request.
        opendal::install_default();
        let operator = match provider {
            #[cfg(feature = "storage-s3")]
            "s3" => {
                let region = optional_setting("BIFANG_STORAGE_REGION")?;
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
        Ok(Self { operator })
    }

    /// Writes or replaces an object up to 16 MiB.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid scope or key, an oversized object, or a
    /// provider failure.
    pub async fn put(&self, scope: &str, key: &str, bytes: Bytes) -> io::Result<()> {
        let path = object_path(scope, key)?;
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
        let path = object_path(scope, key)?;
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
        let path = object_path(scope, key)?;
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
            "BIFANG_STORAGE_PROVIDER must name an enabled provider (s3, aliyun, or cos)",
        )),
        None if let [provider] = ENABLED_PROVIDERS => Ok(provider),
        None => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "BIFANG_STORAGE_PROVIDER is required when several providers are enabled",
        )),
    }
}

fn optional_setting(name: &str) -> io::Result<Option<String>> {
    match env::var(name) {
        Ok(value) if !value.trim().is_empty() => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(None),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{name} must be nonempty UTF-8"),
        )),
    }
}

fn required_setting(name: &str) -> io::Result<String> {
    optional_setting(name)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, format!("{name} is required")))
}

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

    #[tokio::test]
    async fn stores_scoped_objects_and_bounds_reads_and_writes() {
        let operator = Operator::new(opendal::services::Memory::default()).unwrap();
        let storage = ObjectStorage { operator };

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
