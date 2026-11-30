pub mod config;
pub mod error;
pub mod middleware;
pub mod modules;
pub mod openapi;
pub mod shared;
pub mod state;

use axum::Router;
use axum::middleware as axum_middleware;
use axum::routing::get;
use tower_http::trace::TraceLayer;
use utoipa::OpenApi;
use utoipa_swagger_ui::SwaggerUi;

use crate::middleware::{not_found_fallback, request_id_middleware};
use crate::modules::iam;
use crate::modules::system::{api_v1_health_check_handler, health_check_handler};
use crate::openapi::ApiDoc;
use crate::state::AppState;

/// Builds the main Axum application router with all mounted routes and middleware layers.
///
/// Routing contract (Sections 9.1 and 9.2): business resources live under
/// `/api/v1`; `/health` stays at the root for infrastructure probes. OpenAPI
/// JSON (`/api-docs/openapi.json`) and Swagger UI (`/swagger-ui`) are mounted
/// only when `openapi_enabled` is true, which is never the case in production.
pub fn build_app_router(state: AppState) -> Router {
    let openapi_enabled = state.config.openapi_enabled;

    let api_v1_router = Router::new()
        .route("/health", get(api_v1_health_check_handler))
        .merge(iam::routes());

    let mut app = Router::new()
        .route("/health", get(health_check_handler))
        .nest("/api/v1", api_v1_router);

    if openapi_enabled {
        app = app
            .merge(SwaggerUi::new("/swagger-ui").url("/api-docs/openapi.json", ApiDoc::openapi()));
    }

    app.fallback(not_found_fallback)
        .layer(TraceLayer::new_for_http())
        .layer(axum_middleware::from_fn(request_id_middleware))
        .with_state(state)
}
