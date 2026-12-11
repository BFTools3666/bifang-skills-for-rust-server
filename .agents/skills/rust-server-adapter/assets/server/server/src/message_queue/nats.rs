use std::{future::Future, io};

use async_nats::{
    ConnectOptions, HeaderMap, header,
    jetstream::{
        self, Context,
        consumer::{AckPolicy, PullConsumer},
    },
};
use futures_util::StreamExt;
use tokio::sync::{Mutex, watch};

use super::{BrokerResult, IO_TIMEOUT, Message, io_request, message, required, stopped};
use crate::settings::Settings;

pub(super) struct Client {
    connection: async_nats::Client,
    context: Context,
    consumer: PullConsumer,
    stream: String,
    subject: String,
    worker: Mutex<()>,
}

impl Client {
    pub(super) async fn connect(
        address: String,
        subject: String,
        settings: &Settings,
    ) -> BrokerResult<Self> {
        let stream = required("BIFANG_MQ_STREAM", settings.mq_stream.as_deref())?;
        let durable = required("BIFANG_MQ_GROUP", settings.mq_group.as_deref())?;
        let connection = io_request(
            "NATS connection failed",
            ConnectOptions::new()
                .connection_timeout(IO_TIMEOUT)
                .connect(address),
        )
        .await?;
        let context = jetstream::new(connection.clone());
        let current = io_request("NATS stream unavailable", context.get_stream(&stream)).await?;
        let consumer: PullConsumer = io_request(
            "NATS requires a pre-provisioned durable pull consumer",
            current.get_consumer(&durable),
        )
        .await?;
        let config = &consumer.cached_info().config;
        if config.ack_policy != AckPolicy::Explicit || config.filter_subject != subject {
            return Err(io::Error::other(
                "NATS durable must use explicit acknowledgement and filter the configured subject",
            )
            .into());
        }
        Ok(Self {
            connection,
            context,
            consumer,
            stream,
            subject,
            worker: Mutex::new(()),
        })
    }

    pub(super) async fn publish(&self, id: &str, body: &[u8]) -> BrokerResult<()> {
        let mut headers = HeaderMap::new();
        headers.insert(header::NATS_MESSAGE_ID, id);
        headers.insert(header::NATS_EXPECTED_STREAM, self.stream.as_str());
        io_request("NATS publish outcome unknown", async {
            let pending = self
                .context
                .publish_with_headers(self.subject.clone(), headers, body.to_vec().into())
                .await?;
            pending.await
        })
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
            .map_err(|_| io::Error::other("NATS consumer already active"))?;
        let mut deliveries = io_request(
            "NATS open consumer stream failed",
            self.consumer.stream().max_messages_per_batch(1).messages(),
        )
        .await?;
        let shutdown = stopped(stop);
        tokio::pin!(shutdown);
        loop {
            let delivery = tokio::select! {
                biased;
                () = &mut shutdown => return Ok(()),
                delivery = deliveries.next() => delivery,
            };
            let delivery = delivery
                .ok_or_else(|| io::Error::other("NATS consumer ended"))?
                .map_err(|_| io::Error::other("NATS delivery failed"))?;
            let id = delivery
                .headers
                .as_ref()
                .and_then(|headers| headers.get(header::NATS_MESSAGE_ID))
                .map_or("", |id| id.as_str());
            handler(message(id, &delivery.payload)?).await?;
            io_request(
                "NATS acknowledgement outcome unknown",
                delivery.double_ack(),
            )
            .await?;
        }
    }

    pub(super) async fn close(&self) -> BrokerResult<()> {
        io_request("NATS drain failed", self.connection.drain()).await?;
        Ok(())
    }
}
