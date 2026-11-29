//! System module: health checks, private file uploads, PostgreSQL job queue, idempotency records, and internal notifications.

use axum::Json;
use axum::extract::State;
use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::error::AppError;
use crate::shared::ApiResponse;
use crate::state::AppState;

/// Health status payload returned by `GET /health` and `GET /api/v1/health`.
#[derive(Debug, Clone, Serialize)]
pub struct HealthStatus {
    pub status: &'static str,
    pub service: &'static str,
    pub version: &'static str,
    pub environment: &'static str,
    pub database: &'static str,
    pub timestamp: DateTime<Utc>,
}

/// HTTP handler for liveness and database readiness probe.
pub async fn health_check_handler(
    State(state): State<AppState>,
) -> Result<Json<ApiResponse<HealthStatus>>, AppError> {
    state.db_health.check_database().await?;

    let status = HealthStatus {
        status: "healthy",
        service: env!("CARGO_PKG_NAME"),
        version: env!("CARGO_PKG_VERSION"),
        environment: state.config.env.as_str(),
        database: "connected",
        timestamp: Utc::now(),
    };

    Ok(Json(ApiResponse::new(status)))
}
