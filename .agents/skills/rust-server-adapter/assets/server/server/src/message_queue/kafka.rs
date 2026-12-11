use std::{future::Future, io};

use rdkafka::{
    ClientConfig, Message as KafkaMessage,
    consumer::{CommitMode, Consumer, StreamConsumer},
    producer::{FutureProducer, FutureRecord, Producer},
};
use tokio::sync::{Mutex, watch};

use super::{
    BrokerResult, IO_TIMEOUT, Message, invalid, io_request, message, optional, required, stopped,
    tls_enabled,
};
use crate::settings::Settings;

pub(super) struct Client {
    config: ClientConfig,
    producer: FutureProducer,
    topic: String,
    worker: Mutex<()>,
}

impl Client {
    pub(super) async fn connect(
        address: String,
        topic: String,
        settings: &Settings,
    ) -> BrokerResult<Self> {
        let group = required("BIFANG_MQ_GROUP", settings.mq_group.as_deref())?;
        let username = optional("BIFANG_MQ_USERNAME", settings.mq_username.as_deref())?;
        let password = optional("BIFANG_MQ_PASSWORD", settings.mq_password.as_deref())?;
        let tls = tls_enabled(settings)?;
        let mut config = ClientConfig::new();
        config
            .set("bootstrap.servers", address)
            .set("group.id", group)
            .set("allow.auto.create.topics", "false");
        match (tls, username, password) {
            (true, Some(username), Some(password)) => {
                config
                    .set("security.protocol", "SASL_SSL")
                    .set("sasl.mechanism", "PLAIN")
                    .set("sasl.username", username)
                    .set("sasl.password", password);
            }
            (true, None, None) => {
                config.set("security.protocol", "SSL");
            }
            (false, None, None) => {}
            _ => {
                return Err(invalid(
                    "Kafka credentials require BIFANG_MQ_TLS=true and both username and password",
                )
                .into());
            }
        }
        let mut producer_config = config.clone();
        producer_config
            .set("acks", "all")
            .set("message.timeout.ms", "10000")
            .set("message.send.max.retries", "0");
        let producer: FutureProducer = producer_config
            .create()
            .map_err(|_| io::Error::other("Kafka producer configuration rejected"))?;
        let metadata_producer = producer.clone();
        let metadata_topic = topic.clone();
        io_request("Kafka topic unavailable", async move {
            tokio::task::spawn_blocking(move || {
                metadata_producer
                    .client()
                    .fetch_metadata(Some(&metadata_topic), IO_TIMEOUT)
                    .ok()
                    .is_some_and(|metadata| {
                        metadata.topics().iter().any(|topic| {
                            topic.name() == metadata_topic
                                && topic.error().is_none()
                                && !topic.partitions().is_empty()
                        })
                    })
            })
            .await
            .ok()
            .filter(|available| *available)
            .ok_or(())
        })
        .await?;
        config
            .set("enable.auto.commit", "false")
            .set("enable.auto.offset.store", "false")
            .set("auto.offset.reset", "earliest");
        Ok(Self {
            config,
            producer,
            topic,
            worker: Mutex::new(()),
        })
    }

    pub(super) async fn publish(&self, id: &str, body: &[u8]) -> BrokerResult<()> {
        io_request(
            "Kafka publish outcome unknown",
            self.producer.send(
                FutureRecord::to(&self.topic).key(id).payload(body),
                IO_TIMEOUT,
            ),
        )
        .await?;
        Ok(())
    }

    pub(super) async fn consume<F, Fut>(
        &self,
        handler: F,
        stop: watch::Receiver<bool>,
    ) -> BrokerResult<()>
    where
        F: Fn(Message) -> Fut,
        Fut: Future<Output = BrokerResult<()>>,
    {
        let _worker = self
            .worker
            .try_lock()
            .map_err(|_| io::Error::other("Kafka consumer already active"))?;
        let consumer: StreamConsumer = self
            .config
            .create()
            .map_err(|_| io::Error::other("Kafka consumer configuration rejected"))?;
        consumer
            .subscribe(&[&self.topic])
            .map_err(|_| io::Error::other("Kafka subscription failed"))?;
        let shutdown = stopped(stop);
        tokio::pin!(shutdown);
        loop {
            let delivery = tokio::select! {
                biased;
                () = &mut shutdown => return Ok(()),
                delivery = consumer.recv() => delivery,
            }
            .map_err(|_| io::Error::other("Kafka delivery failed"))?;
            let id = delivery
                .key()
                .and_then(|key| std::str::from_utf8(key).ok())
                .unwrap_or("");
            handler(message(id, delivery.payload().unwrap_or_default())?).await?;
            tokio::task::block_in_place(|| consumer.commit_message(&delivery, CommitMode::Sync))
                .map_err(|_| io::Error::other("Kafka offset commit outcome unknown"))?;
        }
    }

    pub(super) async fn close(&self) -> BrokerResult<()> {
        tokio::task::block_in_place(|| self.producer.flush(IO_TIMEOUT))
            .map_err(|_| io::Error::other("Kafka close could not flush pending messages"))?;
        Ok(())
    }
}
