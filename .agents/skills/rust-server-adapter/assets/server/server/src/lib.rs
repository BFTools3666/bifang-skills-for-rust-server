#![cfg_attr(feature = "mq-rocketmq", recursion_limit = "256")]

#[cfg(any(feature = "cache-memory", feature = "cache-redis"))]
pub mod cache;
#[cfg(any(
    feature = "mq-rabbitmq",
    feature = "mq-kafka",
    feature = "mq-nats",
    feature = "mq-rocketmq"
))]
pub mod message_queue;
#[cfg(feature = "mongo")]
pub mod mongo_database;
#[cfg(any(
    feature = "storage-local",
    feature = "storage-s3",
    feature = "storage-aliyun",
    feature = "storage-cos"
))]
pub mod object_storage;
pub mod rest;
pub mod settings;
#[cfg(any(feature = "postgres", feature = "mysql"))]
pub mod sql_database;

/// A generated service may combine SDKs that enable different rustls providers.
#[cfg(feature = "provider-tls")]
pub fn initialize_tls() {
    // A host application can install its own provider before calling this.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

#[cfg(all(test, feature = "provider-tls"))]
#[test]
fn tls_client_builds_when_backends_select_different_crypto_providers() {
    initialize_tls();
    let provider = rustls::crypto::CryptoProvider::get_default()
        .expect("initialize_tls must install a process-wide provider");
    let _config = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .expect("the installed provider must support the default TLS versions")
        .with_root_certificates(rustls::RootCertStore::empty())
        .with_no_client_auth();
}
