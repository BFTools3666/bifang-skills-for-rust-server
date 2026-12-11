//! Deployment settings read once at startup from `BIFANG_*` environment variables.
//!
//! Each component validates the values it uses, so a missing or empty value is
//! reported by the component that needs it.

use serde::Deserialize;

/// Raw `BIFANG_*` values keyed by the variable name without its prefix.
///
/// The type deliberately has no `Debug` implementation because several fields
/// carry credentials.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub listen_addr: Option<String>,
    pub package_smoke: Option<String>,
    pub grpc_listen_addr: Option<String>,
    pub log_dir: Option<String>,
    pub log_format: Option<String>,
    pub rate_limit_per_second: Option<String>,
    pub cors_origins: Option<String>,
    pub database_url: Option<String>,
    pub mongodb_database: Option<String>,
    pub redis_url: Option<String>,
    pub redis_key_prefix: Option<String>,
    pub mq_provider: Option<String>,
    pub mq_address: Option<String>,
    pub mq_topic: Option<String>,
    pub mq_group: Option<String>,
    pub mq_stream: Option<String>,
    pub mq_producer_group: Option<String>,
    pub mq_tls: Option<String>,
    pub mq_username: Option<String>,
    pub mq_password: Option<String>,
    pub storage_provider: Option<String>,
    pub storage_local_dir: Option<String>,
    pub storage_endpoint: Option<String>,
    pub storage_bucket: Option<String>,
    pub storage_access_key_id: Option<String>,
    pub storage_access_key_secret: Option<String>,
    pub storage_security_token: Option<String>,
    pub storage_region: Option<String>,
}

impl Settings {
    /// Reads every `BIFANG_*` variable as a string.
    ///
    /// # Errors
    ///
    /// Returns an error when a `BIFANG_*` value is not valid UTF-8.
    pub fn from_env() -> anyhow::Result<Self> {
        Self::load(None)
    }

    fn load(source: Option<config::Map<String, String>>) -> anyhow::Result<Self> {
        Ok(config::Config::builder()
            .add_source(config::Environment::with_prefix("BIFANG").source(source))
            .build()?
            .try_deserialize()?)
    }
}

#[cfg(test)]
mod tests {
    use super::Settings;

    #[test]
    fn prefixed_values_keep_empty_strings_and_ignore_other_variables() {
        let source = [
            ("BIFANG_LISTEN_ADDR", "127.0.0.1:0"),
            ("BIFANG_CORS_ORIGINS", ""),
            ("BIFANG_UNKNOWN", "ignored"),
            ("LISTEN_ADDR", "not prefixed"),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect();
        let settings = Settings::load(Some(source)).expect("valid settings");
        assert_eq!(settings.listen_addr.as_deref(), Some("127.0.0.1:0"));
        assert_eq!(settings.cors_origins.as_deref(), Some(""));
        assert_eq!(settings.redis_url, None);
    }
}
