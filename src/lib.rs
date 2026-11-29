pub mod config;
pub mod error;
pub mod middleware;
pub mod modules;
pub mod shared;
pub mod state;

use axum::Router;
use axum::routing::get;
use tower_http::trace::TraceLayer;

use crate::modules::system::health_check_handler;
use crate::state::AppState;

/// Builds the main Axum application router with all mounted routes and middleware layers.
pub fn build_app_router(state: AppState) -> Router {
    let api_v1_router = Router::new().route("/health", get(health_check_handler));

    Router::new()
        .route("/health", get(health_check_handler))
        .nest("/api/v1", api_v1_router)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
