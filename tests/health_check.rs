use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use pbf_api::build_app_router;
use pbf_api::config::{AppConfig, AppEnvironment};
use pbf_api::modules::system::application::{BoxFuture, DatabaseHealthPort, HealthCheckError};
use pbf_api::state::AppState;
use serde_json::Value;
use tower::ServiceExt;

struct HealthyDatabaseMock;

impl DatabaseHealthPort for HealthyDatabaseMock {
    fn check_database(&self) -> BoxFuture<'_, Result<(), HealthCheckError>> {
        Box::pin(async { Ok(()) })
    }
}

struct UnhealthyDatabaseMock;

impl DatabaseHealthPort for UnhealthyDatabaseMock {
    fn check_database(&self) -> BoxFuture<'_, Result<(), HealthCheckError>> {
        Box::pin(async { Err(HealthCheckError::DatabaseUnavailable) })
    }
}

fn test_config() -> AppConfig {
    AppConfig {
        env: AppEnvironment::Development,
        host: "127.0.0.1".to_string(),
        port: 8080,
        database_url: "postgres://pbf_user:password@localhost:5432/pbf_erp".to_string(),
        migrator_database_url: None,
        database_max_connections: 10,
        database_min_connections: 1,
        database_acquire_timeout: Duration::from_secs(5),
        openapi_enabled: true,
    }
}

#[tokio::test]
async fn test_root_health_check_returns_healthy_when_database_is_connected() {
    let state = AppState::with_health_port(test_config(), Arc::new(HealthyDatabaseMock));
    let app = build_app_router(state);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/health")
                .body(Body::empty())
                .expect("failed to build request"),
        )
        .await
        .expect("failed to execute request");

    assert_eq!(response.status(), StatusCode::OK);

    let body_bytes = response
        .into_body()
        .collect()
        .await
        .expect("failed to read response body")
        .to_bytes();

    let payload: Value =
        serde_json::from_slice(&body_bytes).expect("failed to deserialize JSON response");

    assert_eq!(payload["data"]["status"], "healthy");
    assert_eq!(payload["data"]["service"], "pbf_api");
    assert_eq!(payload["data"]["database"], "connected");
    assert_eq!(payload["data"]["environment"], "development");
}

#[tokio::test]
async fn test_api_v1_health_check_returns_healthy() {
    let state = AppState::with_health_port(test_config(), Arc::new(HealthyDatabaseMock));
    let app = build_app_router(state);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .body(Body::empty())
                .expect("failed to build request"),
        )
        .await
        .expect("failed to execute request");

    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_health_check_returns_service_unavailable_when_database_fails() {
    let state = AppState::with_health_port(test_config(), Arc::new(UnhealthyDatabaseMock));
    let app = build_app_router(state);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/health")
                .body(Body::empty())
                .expect("failed to build request"),
        )
        .await
        .expect("failed to execute request");

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);

    let body_bytes = response
        .into_body()
        .collect()
        .await
        .expect("failed to read response body")
        .to_bytes();

    let payload: Value =
        serde_json::from_slice(&body_bytes).expect("failed to deserialize JSON response");

    assert_eq!(payload["error"]["code"], "SERVICE_UNAVAILABLE");
    assert_eq!(
        payload["error"]["message"],
        "Koneksi basis data sedang tidak tersedia."
    );
    assert_eq!(payload["error"]["details"], serde_json::json!([]));
}
