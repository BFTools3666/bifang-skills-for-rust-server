//! Application-owned messaging over the selected broker.

use std::{env, error::Error, future::Future, io, sync::Arc, time::Duration};

use tokio::{sync::watch, time::timeout};

#[cfg(feature = "mq-kafka")]
mod kafka;
#[cfg(feature = "mq-nats")]
mod nats;
#[cfg(feature = "mq-rabbitmq")]
mod rabbitmq;
#[cfg(feature = "mq-rocketmq")]
mod rocketmq;

/// The result of a broker operation or an application message handler.
pub type BrokerResult<T> = Result<T, Box<dyn Error + Send + Sync>>;
const MAX_MESSAGE_BYTES: usize = 1 << 20;
const IO_TIMEOUT: Duration = Duration::from_secs(10);

/// A shared connection to the configured broker.
#[derive(Clone)]
pub struct MessageQueue(Provider);

/// A delivery with the producer's stable application ID.
pub struct Message {
    /// The ID used by the application to deduplicate effects.
    pub id: String,
    /// The message payload.
    pub body: Vec<u8>,
}

#[derive(Clone)]
enum Provider {
    #[cfg(feature = "mq-kafka")]
    Kafka(Arc<kafka::Client>),
    #[cfg(feature = "mq-nats")]
    Nats(Arc<nats::Client>),
    #[cfg(feature = "mq-rabbitmq")]
    Rabbitmq(Arc<rabbitmq::Client>),
    #[cfg(feature = "mq-rocketmq")]
    Rocketmq(Arc<rocketmq::Client>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    #[cfg(feature = "mq-kafka")]
    Kafka,
    #[cfg(feature = "mq-nats")]
    Nats,
    #[cfg(feature = "mq-rabbitmq")]
    Rabbitmq,
    #[cfg(feature = "mq-rocketmq")]
    Rocketmq,
}

const PROVIDERS: &[(&str, Kind)] = &[
    #[cfg(feature = "mq-kafka")]
    ("kafka", Kind::Kafka),
    #[cfg(feature = "mq-nats")]
    ("nats", Kind::Nats),
    #[cfg(feature = "mq-rabbitmq")]
    ("rabbitmq", Kind::Rabbitmq),
    #[cfg(feature = "mq-rocketmq")]
    ("rocketmq", Kind::Rocketmq),
];

fn provider(name: Option<&str>) -> io::Result<Kind> {
    match (name, PROVIDERS) {
        (None, [(_, kind)]) => Ok(*kind),
        (Some(name), providers) => providers
            .iter()
            .find_map(|(label, kind)| (*label == name).then_some(*kind))
            .ok_or_else(|| invalid("BIFANG_MQ_PROVIDER must name a compiled broker")),
        _ => Err(invalid(
            "set BIFANG_MQ_PROVIDER when more than one broker is compiled",
        )),
    }
}

/// Open the provisioned broker configured through BIFANG_MQ_*.
pub async fn connect() -> Result<MessageQueue, Box<dyn Error>> {
    let kind = provider(optional("BIFANG_MQ_PROVIDER")?.as_deref())?;
    let address = required("BIFANG_MQ_ADDRESS")?;
    let topic = required("BIFANG_MQ_TOPIC")?;
    let broker = match kind {
        #[cfg(feature = "mq-kafka")]
        Kind::Kafka => kafka::Client::connect(address, topic)
            .await
            .map(Arc::new)
            .map(Provider::Kafka),
        #[cfg(feature = "mq-nats")]
        Kind::Nats => nats::Client::connect(address, topic)
            .await
            .map(Arc::new)
            .map(Provider::Nats),
        #[cfg(feature = "mq-rabbitmq")]
        Kind::Rabbitmq => rabbitmq::Client::connect(address, topic)
            .await
            .map(Arc::new)
            .map(Provider::Rabbitmq),
        #[cfg(feature = "mq-rocketmq")]
        Kind::Rocketmq => rocketmq::Client::connect(address, topic)
            .await
            .map(Arc::new)
            .map(Provider::Rocketmq),
    }
    .map_err(|error| -> Box<dyn Error> { error })?;
    Ok(MessageQueue(broker))
}

impl MessageQueue {
    /// Publish a bounded message and wait for the selected broker to confirm.
    ///
    /// A timeout can occur after the broker has stored the message.
    pub async fn publish(&self, id: &str, body: &[u8]) -> BrokerResult<()> {
        validate_message(id, body)?;
        match &self.0 {
            #[cfg(feature = "mq-kafka")]
            Provider::Kafka(client) => client.publish(id, body).await,
            #[cfg(feature = "mq-nats")]
            Provider::Nats(client) => client.publish(id, body).await,
            #[cfg(feature = "mq-rabbitmq")]
            Provider::Rabbitmq(client) => client.publish(id, body).await,
            #[cfg(feature = "mq-rocketmq")]
            Provider::Rocketmq(client) => client.publish(id, body).await,
        }
    }

    /// Consume until the application signals shutdown and acknowledge successful handlers.
    ///
    /// The application owns the worker and must make business effects idempotent.
    pub async fn consume<F, Fut>(&self, handler: F, stop: watch::Receiver<bool>) -> BrokerResult<()>
    where
        F: Fn(Message) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = BrokerResult<()>> + Send + 'static,
    {
        match &self.0 {
            #[cfg(feature = "mq-kafka")]
            Provider::Kafka(client) => client.consume(handler, stop).await,
            #[cfg(feature = "mq-nats")]
            Provider::Nats(client) => client.consume(handler, stop).await,
            #[cfg(feature = "mq-rabbitmq")]
            Provider::Rabbitmq(client) => client.consume(handler, stop).await,
            #[cfg(feature = "mq-rocketmq")]
            Provider::Rocketmq(client) => client.consume(handler, stop).await,
        }
    }

    /// Call after the service has signaled and joined its owned consumers.
    pub async fn close(&self) -> BrokerResult<()> {
        match &self.0 {
            #[cfg(feature = "mq-kafka")]
            Provider::Kafka(client) => client.close().await,
            #[cfg(feature = "mq-nats")]
            Provider::Nats(client) => client.close().await,
            #[cfg(feature = "mq-rabbitmq")]
            Provider::Rabbitmq(client) => client.close().await,
            #[cfg(feature = "mq-rocketmq")]
            Provider::Rocketmq(client) => client.close().await,
        }
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn optional(key: &str) -> io::Result<Option<String>> {
    match env::var(key) {
        Ok(value) if !value.trim().is_empty() => Ok(Some(value)),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{key} is empty"),
        )),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(_) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{key} is not valid UTF-8"),
        )),
    }
}

fn required(key: &str) -> io::Result<String> {
    optional(key)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("configure {key}")))
}

#[cfg(any(feature = "mq-kafka", feature = "mq-rocketmq"))]
fn tls_enabled() -> io::Result<bool> {
    match optional("BIFANG_MQ_TLS")?.as_deref() {
        None | Some("false") => Ok(false),
        Some("true") => Ok(true),
        _ => Err(invalid("BIFANG_MQ_TLS must be true or false")),
    }
}

async fn io_request<T, E>(
    operation: &'static str,
    request: impl Future<Output = Result<T, E>>,
) -> io::Result<T> {
    match timeout(IO_TIMEOUT, request).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(_)) => Err(io::Error::other(operation)),
        Err(_) => Err(io::Error::new(io::ErrorKind::TimedOut, operation)),
    }
}

fn validate_message(id: &str, body: &[u8]) -> io::Result<()> {
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|value| value.is_ascii_alphanumeric() || b"-_.:".contains(&value))
    {
        return Err(invalid(
            "MQ message ID must use 1–128 letters, numbers, or -_.:",
        ));
    }
    if body.is_empty() || body.len() > MAX_MESSAGE_BYTES {
        return Err(invalid("MQ message body must be between 1 byte and 1 MiB"));
    }
    Ok(())
}

fn message(id: &str, body: &[u8]) -> io::Result<Message> {
    validate_message(id, body)?;
    Ok(Message {
        id: id.to_owned(),
        body: body.to_vec(),
    })
}

async fn stopped(mut stop: watch::Receiver<bool>) {
    let _ = stop.wait_for(|stop| *stop).await;
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tokio::sync::oneshot;

    use super::*;

    #[test]
    fn message_limits_protect_every_broker() {
        assert!(validate_message("invoice:1", &[1]).is_ok());
        assert!(validate_message("", &[1]).is_err());
        assert!(validate_message("two keys", &[1]).is_err());
        assert!(validate_message("valid", &[]).is_err());
        assert!(validate_message("valid", &vec![0; MAX_MESSAGE_BYTES + 1]).is_err());
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "requires a dedicated test broker and a pre-provisioned queue or topic"]
    async fn broker_round_trip() -> Result<(), Box<dyn Error>> {
        let broker = connect().await?;
        let id = format!("bifang-test:{}", std::process::id());
        let expected_id = id.clone();
        let (stop, watch) = watch::channel(false);
        let (received, delivery) = oneshot::channel();
        let received = Arc::new(std::sync::Mutex::new(Some(received)));
        let worker = tokio::spawn({
            let broker = broker.clone();
            async move {
                broker
                    .consume(
                        move |message| {
                            let matches = message.id == expected_id && message.body == b"ready";
                            let signal = received.lock().unwrap().take_if(|_| matches);
                            async move {
                                if let Some(signal) = signal {
                                    let _ = signal.send(());
                                }
                                Ok(())
                            }
                        },
                        watch,
                    )
                    .await
            }
        });
        let published = broker.publish(&id, b"ready").await;
        let outcome = timeout(Duration::from_secs(45), delivery).await;
        stop.send_replace(true);
        worker.await?.map_err(|error| -> Box<dyn Error> { error })?;
        published.map_err(|error| -> Box<dyn Error> { error })?;
        outcome??;
        broker
            .close()
            .await
            .map_err(|error| -> Box<dyn Error> { error })?;
        Ok(())
    }
}
