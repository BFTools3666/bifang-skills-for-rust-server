use async_graphql::{EmptyMutation, EmptySubscription, Request, Schema, SimpleObject};
use async_graphql_axum::GraphQLResponse;
use axum::{Json, Router, extract::State, routing::post};

pub(super) const PATH: &str = "/graphql";

type ServerSchema = Schema<Query, EmptyMutation, EmptySubscription>;

#[derive(SimpleObject)]
struct Health {
    status: &'static str,
    version: &'static str,
}

struct Query;

#[async_graphql::Object]
impl Query {
    async fn health(&self) -> Health {
        Health {
            status: "ok",
            version: env!("CARGO_PKG_VERSION"),
        }
    }
}

pub(super) fn router() -> Router {
    let schema = Schema::build(Query, EmptyMutation, EmptySubscription)
        .limit_depth(16)
        .limit_complexity(256)
        .finish();

    Router::new()
        .route(
            PATH,
            post(
                |State(schema): State<ServerSchema>, Json(request): Json<Request>| async move {
                    GraphQLResponse::from(schema.execute(request).await)
                },
            ),
        )
        .with_state(schema)
}
