use std::{future::Future, io, time::Duration};

use krafka::{
    Kafka, Record,
    auth::{AuthConfig, TlsConfig},
    consumer::{AutoOffsetReset, GroupProtocol},
    producer::{Acks, Producer},
};
use tokio::sync::{Mutex, watch};

use super::{
    BrokerResult, IO_TIMEOUT, Message, invalid, io_request, message, optional, required, stopped,
    tls_enabled,
};
use crate::settings::Settings;

pub(super) struct Client {
    kafka: Kafka,
    producer: Producer,
    group: String,
    topic: String,
    worker: Mutex<()>,
}

fn authentication(settings: &Settings) -> io::Result<AuthConfig> {
    let username = optional("BIFANG_MQ_USERNAME", settings.mq_username.as_deref())?;
    let password = optional("BIFANG_MQ_PASSWORD", settings.mq_password.as_deref())?;
    let tls = TlsConfig::new().with_native_roots();
    match (tls_enabled(settings)?, username, password) {
        (true, Some(user), Some(password)) => {
            Ok(AuthConfig::sasl_plain(user, password).with_tls(tls))
        }
        (true, None, None) => Ok(AuthConfig::ssl(tls)),
        (false, None, None) => Ok(AuthConfig::plaintext()),
        _ => Err(invalid(
            "Kafka credentials require BIFANG_MQ_TLS=true and both username and password",
        )),
    }
}

impl Client {
    pub(super) async fn connect(
        address: String,
        topic: String,
        settings: &Settings,
    ) -> BrokerResult<Self> {
        let group = required("BIFANG_MQ_GROUP", settings.mq_group.as_deref())?;
        let kafka = io_request(
            "Kafka connection failed",
            Kafka::builder(address)
                .security(authentication(settings)?)
                .allow_auto_create_topics(false)
                .request_timeout(IO_TIMEOUT)
                .connect(),
        )
        .await?;
        let producer = io_request(
            "Kafka producer initialization failed",
            kafka
                .producer()
                .acks(Acks::All)
                .linger(Duration::ZERO)
                .delivery_timeout(IO_TIMEOUT)
                .build(),
        )
        .await?;
        let partitions =
            io_request("Kafka topic unavailable", producer.partitions_for(&topic)).await?;
        if partitions.is_empty() {
            return Err(io::Error::other("Kafka topic has no partitions").into());
        }
        Ok(Self {
            kafka,
            producer,
            group,
            topic,
            worker: Mutex::new(()),
        })
    }

    pub(super) async fn publish(&self, id: &str, body: &[u8]) -> BrokerResult<()> {
        let record = Record::new(&self.topic, body.to_vec()).key(id.to_owned());
        let receipt =
            io_request("Kafka publish outcome unknown", self.producer.send(record)).await?;
        if !receipt.is_persisted() {
            return Err(io::Error::other("Kafka publish not acknowledged").into());
        }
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
        let consumer = io_request(
            "Kafka consumer initialization failed",
            self.kafka
                .consumer(&self.group)
                .group_protocol(GroupProtocol::Classic)
                .enable_auto_commit(false)
                .auto_offset_reset(AutoOffsetReset::Earliest)
                .build(),
        )
        .await?;
        let outcome: BrokerResult<()> = async {
            io_request(
                "Kafka subscription failed",
                consumer.subscribe([&self.topic]),
            )
            .await?;
            let shutdown = stopped(stop);
            tokio::pin!(shutdown);
            loop {
                let record = tokio::select! {
                    biased;
                    () = &mut shutdown => return Ok(()),
                    delivery = consumer.recv() => delivery,
                }
                .map_err(|_| io::Error::other("Kafka delivery failed"))?
                .ok_or_else(|| io::Error::other("Kafka consumer closed unexpectedly"))?;
                let id = record
                    .key
                    .as_deref()
                    .and_then(|key| std::str::from_utf8(key).ok())
                    .unwrap_or("");
                handler(message(id, record.value.as_deref().unwrap_or_default())?).await?;
                io_request("Kafka offset commit outcome unknown", consumer.commit()).await?;
            }
        }
        .await;
        let closed = io_request("Kafka consumer close failed", consumer.close()).await;
        outcome?;
        closed?;
        Ok(())
    }

    pub(super) async fn close(&self) -> BrokerResult<()> {
        io_request("Kafka producer close failed", self.producer.close()).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use krafka::auth::SecurityProtocol;

    use super::*;

    #[test]
    fn credentials_require_verified_tls_and_a_complete_pair() {
        let mut settings = Settings::default();
        assert_eq!(
            authentication(&settings).unwrap().security_protocol(),
            &SecurityProtocol::Plaintext
        );
        settings.mq_tls = Some("true".into());
        let tls = authentication(&settings).unwrap();
        assert_eq!(tls.security_protocol(), &SecurityProtocol::Ssl);
        assert!(tls.tls_config().unwrap().verify_server_cert());
        settings.mq_username = Some("user".into());
        assert!(authentication(&settings).is_err());
        settings.mq_password = Some("password".into());
        let sasl = authentication(&settings).unwrap();
        assert_eq!(sasl.security_protocol(), &SecurityProtocol::SaslSsl);
        assert!(sasl.tls_config().unwrap().verify_server_cert());
        settings.mq_tls = Some("false".into());
        assert!(authentication(&settings).is_err());
        settings.mq_username = None;
        assert!(authentication(&settings).is_err());
    }
}
