use async_graphql::{EmptyMutation, Request, Schema, SimpleObject};
use async_graphql_axum::GraphQLResponse;
use axum::{Json, extract::State, http::HeaderMap};
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

#[cfg(not(feature = "graphql-subscription"))]
use async_graphql::EmptySubscription as Subscription;
#[cfg(feature = "graphql-subscription")]
use {
    crate::{ProtocolShutdown, http_baseline::SubscriptionOrigins},
    async_graphql_axum::{GraphQLProtocol, GraphQLWebSocket},
    axum::{
        Extension,
        extract::{FromRequestParts, WebSocketUpgrade},
        http::{StatusCode, header},
        response::{IntoResponse, Response},
    },
    std::time::Duration,
    tokio::time::MissedTickBehavior,
    tokio_stream::{Stream, StreamExt, wrappers::IntervalStream},
};

pub(super) const PATH: &str = "/graphql";
#[cfg(feature = "graphql-subscription")]
pub(super) const SUBSCRIPTION_PATH: &str = "/graphql/ws";

type ServerSchema = Schema<Query, EmptyMutation, Subscription>;

#[derive(SimpleObject)]
struct Health {
    status: &'static str,
    version: &'static str,
}

fn service_health() -> Health {
    Health {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
    }
}

struct Query;

#[async_graphql::Object]
impl Query {
    async fn health(&self) -> Health {
        service_health()
    }
}

#[cfg(feature = "graphql-subscription")]
struct Subscription;

#[cfg(feature = "graphql-subscription")]
#[async_graphql::Subscription]
impl Subscription {
    async fn health(&self) -> impl Stream<Item = Health> {
        let mut interval = tokio::time::interval(Duration::from_secs(5));
        interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
        IntervalStream::new(interval).map(|_| service_health())
    }
}

/// The request body that async-graphql parses, described for the OpenAPI document.
#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
#[allow(
    dead_code,
    reason = "only documents the body parsed as async_graphql::Request"
)]
struct GraphQlRequest {
    #[schema(example = "{ health { status version } }")]
    query: String,
    operation_name: Option<String>,
    #[schema(value_type = Option<Object>)]
    variables: Option<serde_json::Value>,
}

pub(super) fn router() -> OpenApiRouter {
    let schema = Schema::build(Query, EmptyMutation, Subscription)
        .limit_depth(16)
        .limit_complexity(256)
        .finish();

    let router = OpenApiRouter::new().routes(routes!(execute));
    #[cfg(feature = "graphql-subscription")]
    let router = router.routes(routes!(upgrade));
    router.with_state(schema)
}

#[utoipa::path(
    post,
    path = PATH,
    summary = "Execute a GraphQL query",
    request_body = GraphQlRequest,
    responses((status = 200, description = "GraphQL data or errors"))
)]
async fn execute(
    State(schema): State<ServerSchema>,
    headers: HeaderMap,
    Json(request): Json<Request>,
) -> GraphQLResponse {
    let mut response = schema.execute(request).await;
    // Errors carry the same correlation ID as REST Problem Details.
    if let Some(id) = headers
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
    {
        for error in &mut response.errors {
            error
                .extensions
                .get_or_insert_with(Default::default)
                .set("requestId", id);
        }
    }
    GraphQLResponse::from(response)
}

#[cfg(feature = "graphql-subscription")]
#[utoipa::path(
    get,
    path = SUBSCRIPTION_PATH,
    summary = "Open a GraphQL subscription connection",
    description = "Use the graphql-transport-ws WebSocket subprotocol. Example: subscription { health { status version } }.",
    responses((status = 101, description = "Switching protocols"))
)]
async fn upgrade(
    State(schema): State<ServerSchema>,
    Extension(mut shutdown): Extension<ProtocolShutdown>,
    Extension(origins): Extension<SubscriptionOrigins>,
    headers: HeaderMap,
    websocket: WebSocketUpgrade,
) -> Response {
    if !origins.permits(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }

    let websocket = websocket
        .protocols(["graphql-transport-ws"])
        .max_message_size(64 * 1024)
        .max_frame_size(64 * 1024);
    let Some(selected) = websocket.selected_protocol().cloned() else {
        return StatusCode::BAD_REQUEST.into_response();
    };

    // Parse the negotiated protocol, since a client may offer multiple protocols.
    let (mut parts, ()) = axum::http::Request::new(()).into_parts();
    parts
        .headers
        .insert(header::SEC_WEBSOCKET_PROTOCOL, selected);
    let Ok(protocol) = GraphQLProtocol::from_request_parts(&mut parts, &()).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    websocket.on_upgrade(move |socket| async move {
        let serving = GraphQLWebSocket::new(socket, schema, protocol).serve();
        tokio::select! {
            () = serving => {}
            _ = shutdown.0.wait_for(|requested| *requested) => {}
        }
    })
}

#[cfg(all(test, feature = "graphql-subscription"))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn subscription_streams_public_health() {
        let schema = Schema::build(Query, EmptyMutation, Subscription).finish();
        let mut events = schema.execute_stream("subscription { health { status version } }");
        let first = tokio::time::timeout(Duration::from_secs(1), events.next())
            .await
            .expect("subscription should emit its first value immediately")
            .expect("subscription returned a value");
        assert!(first.errors.is_empty(), "{:?}", first.errors);
        assert_eq!(
            first.data.into_json().expect("health event is JSON"),
            serde_json::json!({ "health": { "status": "ok", "version": env!("CARGO_PKG_VERSION") } })
        );
    }
}
