//! Bounded process-local or Redis cache. Values are ephemeral and scoped by the caller.

#[cfg(feature = "cache-memory")]
use std::{collections::VecDeque, sync::Mutex, time::Instant};
use std::{error::Error, io, time::Duration};

const MAX_VALUE_BYTES: usize = 64 * 1024;
const MAX_TTL: Duration = Duration::from_secs(24 * 60 * 60);
#[cfg(feature = "cache-memory")]
const MEMORY_CAPACITY: usize = 1024;

pub struct Cache {
    backend: Backend,
}

enum Backend {
    #[cfg(feature = "cache-memory")]
    Memory(Mutex<VecDeque<Entry>>),
    #[cfg(feature = "cache-redis")]
    Redis {
        connection: redis::aio::ConnectionManager,
        prefix: String,
    },
}

#[cfg(feature = "cache-memory")]
struct Entry {
    key: String,
    value: Vec<u8>,
    expires: Instant,
}

impl std::fmt::Debug for Cache {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let provider = match &self.backend {
            #[cfg(feature = "cache-memory")]
            Backend::Memory(_) => "memory",
            #[cfg(feature = "cache-redis")]
            Backend::Redis { .. } => "redis",
        };
        formatter
            .debug_struct("Cache")
            .field("provider", &provider)
            .finish()
    }
}

impl Cache {
    /// Use Redis when selected, otherwise create the bounded in-process cache.
    pub async fn connect() -> Result<Self, Box<dyn Error>> {
        #[cfg(feature = "cache-redis")]
        {
            let url = std::env::var("BIFANG_REDIS_URL")
                .map_err(|_| io::Error::other("BIFANG_REDIS_URL is required"))?;
            let prefix = match std::env::var("BIFANG_REDIS_KEY_PREFIX") {
                Ok(value) => value,
                Err(std::env::VarError::NotPresent) => env!("CARGO_PKG_NAME").to_owned(),
                Err(error) => return Err(error.into()),
            };
            validate_key(&prefix)?;
            let client = redis::Client::open(url)
                .map_err(|_| io::Error::other("invalid BIFANG_REDIS_URL"))?;
            let options = redis::aio::ConnectionManagerConfig::new()
                .set_connection_timeout(Some(Duration::from_secs(5)))
                .set_response_timeout(Some(Duration::from_secs(5)))
                .set_number_of_retries(2);
            let mut connection = tokio::time::timeout(
                Duration::from_secs(10),
                redis::aio::ConnectionManager::new_with_config(client, options),
            )
            .await
            .map_err(|_| io::Error::other("Redis connection timed out"))?
            .map_err(|_| io::Error::other("Redis connection failed"))?;
            redis::cmd("PING")
                .query_async::<String>(&mut connection)
                .await
                .map_err(|_| io::Error::other("Redis health check failed"))?;
            Ok(Self {
                backend: Backend::Redis { connection, prefix },
            })
        }
        #[cfg(all(feature = "cache-memory", not(feature = "cache-redis")))]
        {
            Ok(Self::memory())
        }
    }

    #[cfg(feature = "cache-memory")]
    pub fn memory() -> Self {
        Self {
            backend: Backend::Memory(Mutex::new(VecDeque::new())),
        }
    }

    pub async fn get(&self, key: &str) -> Result<Option<Vec<u8>>, Box<dyn Error>> {
        validate_key(key)?;
        match &self.backend {
            #[cfg(feature = "cache-memory")]
            Backend::Memory(entries) => {
                let mut entries = entries
                    .lock()
                    .map_err(|_| io::Error::other("cache lock poisoned"))?;
                let now = Instant::now();
                entries.retain(|entry| entry.expires > now);
                let entry = entries
                    .iter()
                    .position(|entry| entry.key == key)
                    .and_then(|index| entries.remove(index));
                Ok(entry.map(|entry| {
                    let value = entry.value.clone();
                    entries.push_back(entry);
                    value
                }))
            }
            #[cfg(feature = "cache-redis")]
            Backend::Redis { connection, prefix } => {
                let value: Option<Vec<u8>> = redis::cmd("GET")
                    .arg(format!("{prefix}:{key}"))
                    .query_async(&mut connection.clone())
                    .await?;
                if value
                    .as_ref()
                    .is_some_and(|bytes| bytes.len() > MAX_VALUE_BYTES)
                {
                    return Err(io::Error::other("cached value exceeds the size limit").into());
                }
                Ok(value)
            }
        }
    }

    pub async fn set(&self, key: &str, value: &[u8], ttl: Duration) -> Result<(), Box<dyn Error>> {
        validate_key(key)?;
        if value.len() > MAX_VALUE_BYTES || !(Duration::from_millis(1)..=MAX_TTL).contains(&ttl) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid cache value size or TTL",
            )
            .into());
        }
        match &self.backend {
            #[cfg(feature = "cache-memory")]
            Backend::Memory(entries) => {
                let mut entries = entries
                    .lock()
                    .map_err(|_| io::Error::other("cache lock poisoned"))?;
                let now = Instant::now();
                entries.retain(|entry| entry.expires > now && entry.key != key);
                if entries.len() == MEMORY_CAPACITY {
                    entries.pop_front();
                }
                entries.push_back(Entry {
                    key: key.to_owned(),
                    value: value.to_vec(),
                    expires: now + ttl,
                });
            }
            #[cfg(feature = "cache-redis")]
            Backend::Redis { connection, prefix } => {
                redis::cmd("SET")
                    .arg(format!("{prefix}:{key}"))
                    .arg(value)
                    .arg("PX")
                    .arg(ttl.as_millis() as u64)
                    .query_async::<()>(&mut connection.clone())
                    .await?;
            }
        }
        Ok(())
    }

    pub async fn delete(&self, key: &str) -> Result<(), Box<dyn Error>> {
        validate_key(key)?;
        match &self.backend {
            #[cfg(feature = "cache-memory")]
            Backend::Memory(entries) => entries
                .lock()
                .map_err(|_| io::Error::other("cache lock poisoned"))?
                .retain(|entry| entry.key != key),
            #[cfg(feature = "cache-redis")]
            Backend::Redis { connection, prefix } => {
                redis::cmd("DEL")
                    .arg(format!("{prefix}:{key}"))
                    .query_async::<u64>(&mut connection.clone())
                    .await?;
            }
        }
        Ok(())
    }
}

fn validate_key(key: &str) -> io::Result<()> {
    if key.is_empty()
        || key.len() > 128
        || key
            .bytes()
            .any(|byte| !byte.is_ascii_alphanumeric() && !matches!(byte, b'-' | b'_' | b'.'))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid cache key",
        ));
    }
    Ok(())
}

#[cfg(all(test, feature = "cache-memory"))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn bounded_memory_cache_keeps_recent_entries_and_honors_expiration() {
        let cache = Cache::memory();
        let ttl = Duration::from_secs(60);
        for index in 0..MEMORY_CAPACITY {
            cache.set(&index.to_string(), b"value", ttl).await.unwrap();
        }
        assert_eq!(cache.get("0").await.unwrap(), Some(b"value".to_vec()));
        cache.set("new", b"new", ttl).await.unwrap();
        assert_eq!(cache.get("1").await.unwrap(), None);
        cache.delete("0").await.unwrap();
        assert_eq!(cache.get("0").await.unwrap(), None);

        #[cfg(not(feature = "cache-redis"))]
        let Backend::Memory(entries) = &cache.backend;
        #[cfg(feature = "cache-redis")]
        let Backend::Memory(entries) = &cache.backend else {
            unreachable!("test uses the memory backend");
        };
        entries.lock().unwrap().push_back(Entry {
            key: "expired".to_owned(),
            value: b"old".to_vec(),
            expires: Instant::now(),
        });
        assert_eq!(cache.get("expired").await.unwrap(), None);
    }
}
