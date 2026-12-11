use std::{convert::Infallible, time::Duration};

use axum::{
    Extension,
    response::sse::{Event, KeepAlive, Sse},
};
use tokio::time::{self, MissedTickBehavior};
use tokio_stream::{
    Stream, StreamExt,
    wrappers::{IntervalStream, WatchStream},
};

use utoipa_axum::{router::OpenApiRouter, routes};

use crate::ProtocolShutdown;

pub(super) const PATH: &str = "/sse";
const HEALTH_BODY: &str = concat!(
    r#"{"status":"ok","version":""#,
    env!("CARGO_PKG_VERSION"),
    r#""}"#
);

pub(super) fn router() -> OpenApiRouter {
    OpenApiRouter::new().routes(routes!(health_stream))
}

#[utoipa::path(
    get,
    path = PATH,
    summary = "Subscribe to service health events",
    responses((
        status = 200,
        description = "A stream of health events",
        content_type = "text/event-stream",
        body = String
    ))
)]
async fn health_stream(
    Extension(shutdown): Extension<ProtocolShutdown>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let mut interval = time::interval(Duration::from_secs(5));
    interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let health_event = Event::default().event("health").data(HEALTH_BODY);
    let health = IntervalStream::new(interval).map(move |_| Some(Ok(health_event.clone())));
    let shutdown = WatchStream::new(shutdown.0)
        .filter(|requested| *requested)
        .map(|_| None);
    let stream = shutdown
        .merge(health)
        .take_while(Option::is_some)
        .filter_map(std::convert::identity);
    Sse::new(stream).keep_alive(KeepAlive::default())
}
