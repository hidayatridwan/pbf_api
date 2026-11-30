//! HTTP handler layer of the system module (Section 6.4 A).
//!
//! Handlers only validate transport concerns, call the application use case,
//! and map domain results and errors to HTTP DTOs. No business rules or SQL.

use axum::Json;
use axum::extract::State;
use chrono::{DateTime, Utc};
use serde::Serialize;
use utoipa::ToSchema;

use super::application::{CheckHealthUseCase, HealthCheckError};
use super::domain::ServiceHealth;
use crate::error::{AppError, ErrorEnvelope};
use crate::shared::ApiResponse;
use crate::state::AppState;

/// Health status payload returned by `GET /health` and `GET /api/v1/health`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct HealthStatus {
    pub status: &'static str,
    pub service: &'static str,
    pub version: &'static str,
    pub environment: &'static str,
    pub database: &'static str,
    pub timestamp: DateTime<Utc>,
}

impl From<ServiceHealth> for HealthStatus {
    fn from(health: ServiceHealth) -> Self {
        Self {
            status: health.status,
            service: health.service,
            version: health.version,
            environment: health.environment,
            database: health.database.as_str(),
            timestamp: health.checked_at,
        }
    }
}

async fn run_health_check(state: &AppState) -> Result<Json<ApiResponse<HealthStatus>>, AppError> {
    let use_case = CheckHealthUseCase::new(
        state.db_health.as_ref(),
        env!("CARGO_PKG_NAME"),
        env!("CARGO_PKG_VERSION"),
        state.config.env.as_str(),
    );
    let health = use_case.execute().await.map_err(|err| match err {
        HealthCheckError::DatabaseUnavailable => {
            AppError::ServiceUnavailable("Koneksi basis data sedang tidak tersedia.".to_string())
        }
    })?;
    Ok(Json(ApiResponse::new(HealthStatus::from(health))))
}

/// Liveness and database readiness probe at the service root.
#[utoipa::path(
    get,
    path = "/health",
    tag = "Health",
    responses(
        (status = 200, description = "Service and database are healthy", body = ApiResponse<HealthStatus>),
        (status = 503, description = "Database is unavailable", body = ErrorEnvelope),
    )
)]
pub async fn health_check_handler(
    State(state): State<AppState>,
) -> Result<Json<ApiResponse<HealthStatus>>, AppError> {
    run_health_check(&state).await
}

/// Liveness and database readiness probe under the versioned API prefix.
#[utoipa::path(
    get,
    path = "/api/v1/health",
    tag = "Health",
    responses(
        (status = 200, description = "Service and database are healthy", body = ApiResponse<HealthStatus>),
        (status = 503, description = "Database is unavailable", body = ErrorEnvelope),
    )
)]
pub async fn api_v1_health_check_handler(
    State(state): State<AppState>,
) -> Result<Json<ApiResponse<HealthStatus>>, AppError> {
    run_health_check(&state).await
}
