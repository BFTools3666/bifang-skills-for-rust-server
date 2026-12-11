use std::{future::Future, io, net::SocketAddr, sync::Arc};

use rocketmq_client_rust::{
    AclClientRPCHook, ClientResult, ClientRuntime, ClientRuntimeConfig, ConsumeConcurrentlyContext,
    ConsumeConcurrentlyStatus, DefaultMQProducer, DefaultMQPushConsumer, MQPushConsumer,
    MessageListenerConcurrently, SendStatus, SessionCredentials,
};
use rocketmq_error::SharedError;
use rocketmq_model::common::{
    consumer::consume_from_where::ConsumeFromWhere,
    message::{MessageTrait, message_ext::MessageExt, message_single::Message as RocketMessage},
};
use rocketmq_observability::TelemetryRuntimeGuard;
use rocketmq_protocol::{
    code::request_code::RequestCode,
    protocol::{remoting_command::RemotingCommand, route::topic_route_data::TopicRouteData},
};
use rocketmq_runtime::{RuntimeConfig, RuntimeOwner};
use rocketmq_transport::api::RPCHook;
use serde_json::Value;
use tokio::{
    runtime::Handle,
    sync::{Mutex, watch},
    time::timeout,
};

use super::{
    BrokerResult, IO_TIMEOUT, Message, invalid, io_request, message, optional, required, stopped,
    tls_enabled,
};
use crate::settings::Settings;

const BROKER_TIMEOUT_MS: u64 = 10_000;

pub(super) struct Client {
    producer: Mutex<DefaultMQProducer>,
    runtime: Arc<ClientRuntime>,
    owner: RuntimeOwner,
    _telemetry: TelemetryRuntimeGuard,
    hook: Arc<LegacyRouteHook>,
    address: String,
    topic: String,
    group: String,
    tls: bool,
    worker: Mutex<()>,
}

impl Client {
    pub(super) async fn connect(
        address: String,
        topic: String,
        settings: &Settings,
    ) -> BrokerResult<Self> {
        let group = required("BIFANG_MQ_GROUP", settings.mq_group.as_deref())?;
        let producer_group = required(
            "BIFANG_MQ_PRODUCER_GROUP",
            settings.mq_producer_group.as_deref(),
        )?;
        let tls = tls_enabled(settings)?;
        let auth = match (
            optional("BIFANG_MQ_USERNAME", settings.mq_username.as_deref())?,
            optional("BIFANG_MQ_PASSWORD", settings.mq_password.as_deref())?,
        ) {
            (Some(key), Some(secret)) => Some(AclClientRPCHook::new(
                SessionCredentials::with_keys(key, secret),
            )),
            (None, None) => None,
            _ => return Err(invalid("RocketMQ requires both access key and secret key").into()),
        };
        let hook = Arc::new(LegacyRouteHook { auth });
        let address = address
            .split(',')
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(";");
        let owner = RuntimeOwner::plan(RuntimeConfig {
            worker_threads: 2,
            ..Default::default()
        })?
        .build()?;
        let telemetry = TelemetryRuntimeGuard::noop();
        let runtime = ClientRuntime::try_new(
            owner.root_context().component("server-message-queue"),
            ClientRuntimeConfig::default(),
            telemetry.handle(),
        )?;
        let mut producer = DefaultMQProducer::builder(runtime.clone())
            .name_server_addr(address.clone())
            .producer_group(producer_group)
            .topics(vec![topic.clone().into()])
            .use_tls(tls)
            .retry_times_when_send_failed(0)
            .retry_times_when_send_async_failed(0)
            .rpc_hook(hook.clone())
            .build();
        let ready = async {
            io_request("RocketMQ producer start failed", producer.start()).await?;
            let queues = io_request(
                "RocketMQ topic is unavailable",
                producer.fetch_publish_message_queues(&topic),
            )
            .await?;
            if queues.is_empty() {
                return Err(io::Error::other("RocketMQ topic has no publish queue"));
            }
            Ok(())
        }
        .await;
        if let Err(error) = ready {
            producer.shutdown().await;
            runtime.shutdown().await;
            owner.shutdown_tasks().await;
            return Err(error.into());
        }
        Ok(Self {
            producer: Mutex::new(producer),
            runtime,
            owner,
            _telemetry: telemetry,
            hook,
            address,
            topic,
            group,
            tls,
            worker: Mutex::new(()),
        })
    }

    pub(super) async fn publish(&self, id: &str, body: &[u8]) -> BrokerResult<()> {
        let mut outbound = RocketMessage::builder()
            .topic(self.topic.as_str())
            .body_slice(body)
            .build()?;
        outbound.set_keys(id.into());
        let result = io_request("RocketMQ publish outcome unknown", async {
            self.producer
                .lock()
                .await
                .send_with_timeout(outbound, BROKER_TIMEOUT_MS)
                .await
        })
        .await?;
        if !result.is_some_and(|result| result.send_status == SendStatus::SendOk) {
            return Err(io::Error::other("RocketMQ did not confirm the publication").into());
        }
        Ok(())
    }

    pub(super) async fn consume<F, Fut>(
        &self,
        handler: F,
        stop: watch::Receiver<bool>,
    ) -> BrokerResult<()>
    where
        F: Fn(Message) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = BrokerResult<()>> + Send + 'static,
    {
        let _worker = self
            .worker
            .try_lock()
            .map_err(|_| io::Error::other("RocketMQ consumer already active"))?;
        let mut consumer = DefaultMQPushConsumer::builder(self.runtime.clone())
            .consumer_group(self.group.clone())
            .name_server_addr(self.address.clone())
            .consume_from_where(ConsumeFromWhere::ConsumeFromFirstOffset)
            .consume_thread_min(1)
            .consume_thread_max(1)
            .consume_message_batch_max_size(1)
            .rpc_hook(Some(self.hook.clone()))
            .build();
        consumer.set_use_tls(self.tls);
        consumer.register_message_listener_concurrently(Listener {
            application: Handle::current(),
            handler,
            stop: stop.clone(),
        });
        let result = async {
            io_request(
                "RocketMQ subscription failed",
                consumer.subscribe(self.topic.as_str(), "*"),
            )
            .await?;
            io_request("RocketMQ consumer start failed", consumer.start()).await?;
            stopped(stop).await;
            Ok(())
        }
        .await;
        consumer.shutdown().await;
        result
    }

    pub(super) async fn close(&self) -> BrokerResult<()> {
        self.producer.lock().await.shutdown().await;
        let client_report = self.runtime.shutdown().await;
        let task_report = self.owner.shutdown_tasks().await;
        if !client_report.is_healthy() || !task_report.is_healthy() {
            return Err(io::Error::other("RocketMQ shutdown did not complete cleanly").into());
        }
        Ok(())
    }
}

struct LegacyRouteHook {
    auth: Option<AclClientRPCHook>,
}

impl RPCHook for LegacyRouteHook {
    fn do_before_request(
        &self,
        remote: SocketAddr,
        request: &mut RemotingCommand,
    ) -> Result<(), SharedError> {
        if let Some(auth) = &self.auth {
            auth.do_before_request(remote, request)?;
        }
        Ok(())
    }

    fn do_after_response(
        &self,
        _remote: SocketAddr,
        request: &RemotingCommand,
        response: &mut RemotingCommand,
    ) -> Result<(), SharedError> {
        if request.code() == RequestCode::GetRouteinfoByTopic as i32
            && response.code() == 0
            && let Some(route) = response
                .body()
                .and_then(|body| normalize_legacy_route(body))
        {
            response.set_body_mut_ref(route);
        }
        Ok(())
    }
}

fn normalize_legacy_route(body: &[u8]) -> Option<Vec<u8>> {
    // 4.x omits enableActingMaster, which the 1.1 SDK expects on every broker.
    let json = TopicRouteData::observation_json(body)?;
    let mut route: Value = serde_json::from_str(&json).ok()?;
    let mut changed = false;
    for broker in route.get_mut("brokerDatas")?.as_array_mut()? {
        let broker = broker.as_object_mut()?;
        if !broker.contains_key("enableActingMaster") {
            broker.insert("enableActingMaster".into(), Value::Bool(false));
            changed = true;
        }
    }
    changed.then(|| serde_json::to_vec(&route).ok()).flatten()
}

#[cfg(test)]
#[test]
fn accepts_apache_4x_route_without_acting_master_flag() {
    let body = br#"{"brokerDatas":[{"brokerAddrs":{0:"127.0.0.1:39911"},"brokerName":"smoke","cluster":"Smoke"}],"filterServerTable":{},"queueDatas":[]}"#;
    let normalized = normalize_legacy_route(body).expect("legacy broker route");
    let route = TopicRouteData::decode(&normalized).expect("SDK should accept normalized route");
    assert!(!route.broker_datas[0].enable_acting_master());
    assert!(normalize_legacy_route(&normalized).is_none());
}

struct Listener<F> {
    application: Handle,
    handler: F,
    stop: watch::Receiver<bool>,
}

impl<F, Fut> MessageListenerConcurrently for Listener<F>
where
    F: Fn(Message) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = BrokerResult<()>> + Send + 'static,
{
    fn consume_message(
        &self,
        messages: &[&MessageExt],
        _context: &ConsumeConcurrentlyContext,
    ) -> ClientResult<ConsumeConcurrentlyStatus> {
        let [delivery] = messages else {
            return Ok(ConsumeConcurrentlyStatus::ReconsumeLater);
        };
        if *self.stop.borrow() || self.stop.has_changed().is_err() {
            return Ok(ConsumeConcurrentlyStatus::ReconsumeLater);
        }
        let id = delivery.get_keys_ref().map_or("", |id| id.as_str());
        let body = delivery.body().unwrap_or_default();
        let Ok(message) = message(id, &body) else {
            return Ok(ConsumeConcurrentlyStatus::ReconsumeLater);
        };
        // Remoting's listener reports acknowledgement synchronously. The SDK
        // runs this callback on its own multi-thread runtime; application work
        // is polled on the application's runtime with a bounded wait.
        let result = tokio::task::block_in_place(|| {
            self.application
                .block_on(async { timeout(IO_TIMEOUT, (self.handler)(message)).await })
        });
        Ok(if matches!(result, Ok(Ok(()))) {
            ConsumeConcurrentlyStatus::ConsumeSuccess
        } else {
            ConsumeConcurrentlyStatus::ReconsumeLater
        })
    }
}
