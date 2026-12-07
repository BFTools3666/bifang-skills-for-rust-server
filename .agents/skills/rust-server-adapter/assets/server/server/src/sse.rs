use std::{convert::Infallible, time::Duration};

use axum::{
    Extension, Router,
    response::sse::{Event, KeepAlive, Sse},
    routing::get,
};
use tokio::time::{self, MissedTickBehavior};
use tokio_stream::{
    Stream, StreamExt,
    wrappers::{IntervalStream, WatchStream},
};

use crate::ProtocolShutdown;

pub(super) const PATH: &str = "/sse";

pub(super) fn router() -> Router {
    Router::new().route(PATH, get(health_stream))
}

async fn health_stream(
    Extension(shutdown): Extension<ProtocolShutdown>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let mut interval = time::interval(Duration::from_secs(5));
    interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let health_event = Event::default().event("health").data(crate::HEALTH_BODY);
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
