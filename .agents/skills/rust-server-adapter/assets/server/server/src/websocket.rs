use axum::{
    Extension,
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    response::Response,
};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::ProtocolShutdown;

pub(super) const PATH: &str = "/ws";
const MAX_MESSAGE_SIZE: usize = 8 * 1024;

pub(super) fn router() -> OpenApiRouter {
    OpenApiRouter::new().routes(routes!(upgrade))
}

#[utoipa::path(
    get,
    path = PATH,
    summary = "Open a WebSocket connection",
    description = "After connecting, send a text ping to receive a text pong.",
    responses((status = 101, description = "Switching protocols"))
)]
async fn upgrade(
    websocket: WebSocketUpgrade,
    Extension(mut shutdown): Extension<ProtocolShutdown>,
) -> Response {
    websocket
        .max_frame_size(MAX_MESSAGE_SIZE)
        .max_message_size(MAX_MESSAGE_SIZE)
        .on_upgrade(move |socket| async move {
            tokio::select! {
                () = handle_socket(socket) => {}
                _ = shutdown.0.wait_for(|requested| *requested) => {}
            }
        })
}

async fn handle_socket(mut socket: WebSocket) {
    while let Some(Ok(message)) = socket.recv().await {
        // Keep polling so the WebSocket implementation can flush control replies.
        let Message::Text(text) = message else {
            continue;
        };
        if text == "ping" && socket.send(Message::Text("pong".into())).await.is_err() {
            break;
        }
    }
}
