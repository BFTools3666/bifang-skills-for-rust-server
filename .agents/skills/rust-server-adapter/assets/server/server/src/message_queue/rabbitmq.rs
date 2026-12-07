use std::{future::Future, io};

use futures_util::StreamExt;
use lapin::{
    BasicProperties, Channel, Confirmation, Connection, ConnectionProperties,
    options::{
        BasicAckOptions, BasicConsumeOptions, BasicNackOptions, BasicPublishOptions,
        BasicQosOptions, ConfirmSelectOptions, QueueDeclareOptions,
    },
    types::FieldTable,
};
use tokio::sync::{Mutex, watch};

use super::{BrokerResult, Message, io_request, message, stopped};

pub(super) struct Client {
    connection: Connection,
    publisher: Channel,
    queue: String,
    worker: Mutex<()>,
}

impl Client {
    pub(super) async fn connect(address: String, queue: String) -> BrokerResult<Self> {
        let connection = io_request(
            "RabbitMQ connection failed",
            Connection::connect(&address, ConnectionProperties::default()),
        )
        .await?;
        let publisher = io_request("RabbitMQ channel failed", connection.create_channel()).await?;
        io_request(
            "RabbitMQ requires a pre-provisioned queue",
            publisher.queue_declare(
                queue.as_str().into(),
                QueueDeclareOptions {
                    passive: true,
                    ..Default::default()
                },
                FieldTable::default(),
            ),
        )
        .await?;
        io_request(
            "RabbitMQ publisher confirms unavailable",
            publisher.confirm_select(ConfirmSelectOptions::default()),
        )
        .await?;
        Ok(Self {
            connection,
            publisher,
            queue,
            worker: Mutex::new(()),
        })
    }

    pub(super) async fn publish(&self, id: &str, body: &[u8]) -> BrokerResult<()> {
        let properties = BasicProperties::default()
            .with_message_id(id.into())
            .with_delivery_mode(2);
        let broker_ack = io_request("RabbitMQ publish outcome unknown", async {
            self.publisher
                .basic_publish(
                    "".into(),
                    self.queue.as_str().into(),
                    BasicPublishOptions {
                        mandatory: true,
                        ..Default::default()
                    },
                    body,
                    properties,
                )
                .await?
                .await
        })
        .await?;
        if !matches!(broker_ack, Confirmation::Ack(None)) {
            return Err(
                io::Error::other("RabbitMQ rejected or did not route the publication").into(),
            );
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
            .map_err(|_| io::Error::other("RabbitMQ consumer already active"))?;
        let channel = io_request(
            "RabbitMQ consumer channel failed",
            self.connection.create_channel(),
        )
        .await?;
        let result = async {
            io_request(
                "RabbitMQ prefetch setup failed",
                channel.basic_qos(1, BasicQosOptions::default()),
            )
            .await?;
            let mut deliveries = io_request(
                "RabbitMQ consume failed",
                channel.basic_consume(
                    self.queue.as_str().into(),
                    "".into(),
                    BasicConsumeOptions::default(),
                    FieldTable::default(),
                ),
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
                    .ok_or_else(|| io::Error::other("RabbitMQ consumer ended"))?
                    .map_err(|_| io::Error::other("RabbitMQ delivery failed"))?;
                let id = delivery
                    .properties
                    .message_id()
                    .as_ref()
                    .map_or("", |id| id.as_str());
                let outcome = match message(id, &delivery.data) {
                    Ok(message) => handler(message).await,
                    Err(error) => Err(error.into()),
                };
                if let Err(error) = outcome {
                    io_request(
                        "RabbitMQ requeue outcome unknown",
                        delivery.nack(BasicNackOptions {
                            requeue: true,
                            ..Default::default()
                        }),
                    )
                    .await?;
                    return Err(error);
                }
                io_request(
                    "RabbitMQ acknowledgement outcome unknown",
                    delivery.ack(BasicAckOptions::default()),
                )
                .await?;
            }
        }
        .await;
        let closed = io_request(
            "RabbitMQ consumer channel close failed",
            channel.close(200, "consumer stopped".into()),
        )
        .await;
        result?;
        closed?;
        Ok(())
    }

    pub(super) async fn close(&self) -> BrokerResult<()> {
        io_request(
            "RabbitMQ close failed",
            self.connection.close(200, "service stopped".into()),
        )
        .await?;
        Ok(())
    }
}
