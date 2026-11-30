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

fn config(env: AppEnvironment, openapi_enabled: bool) -> AppConfig {
    AppConfig {
        env,
        host: "127.0.0.1".to_string(),
        port: 8080,
        database_url: "postgres://pbf_user:password@localhost:5432/pbf_erp".to_string(),
        migrator_database_url: None,
        database_max_connections: 10,
        database_min_connections: 1,
        database_acquire_timeout: Duration::from_secs(5),
        openapi_enabled,
    }
}

fn app_with(env: AppEnvironment, openapi_enabled: bool) -> axum::Router {
    build_app_router(AppState::with_health_port(
        config(env, openapi_enabled),
        Arc::new(HealthyDatabaseMock),
    ))
}

async fn get(app: axum::Router, uri: &str) -> (StatusCode, Option<String>, Value) {
    let response = app
        .oneshot(
            Request::builder()
                .uri(uri)
                .body(Body::empty())
                .expect("failed to build request"),
        )
        .await
        .expect("failed to execute request");
    let status = response.status();
    let request_id = response
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .map(ToString::to_string);
    let body_bytes = response
        .into_body()
        .collect()
        .await
        .expect("failed to read response body")
        .to_bytes();
    let payload: Value = serde_json::from_slice(&body_bytes).unwrap_or(Value::Null);
    (status, request_id, payload)
}

#[tokio::test]
async fn test_unknown_route_returns_not_found_error_envelope_with_request_id() {
    let (status, request_id, payload) = get(
        app_with(AppEnvironment::Development, true),
        "/no-such-route",
    )
    .await;

    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(payload["error"]["code"], "NOT_FOUND");
    assert!(payload["error"]["message"].is_string());
    assert_eq!(payload["error"]["details"], serde_json::json!([]));
    let request_id = request_id.expect("x-request-id header must be present");
    assert!(!request_id.is_empty());
}

#[tokio::test]
async fn test_request_id_header_echoes_client_supplied_value() {
    let app = app_with(AppEnvironment::Development, true);
    let response = app
        .oneshot(
            Request::builder()
                .uri("/health")
                .header("x-request-id", "test-request-123")
                .body(Body::empty())
                .expect("failed to build request"),
        )
        .await
        .expect("failed to execute request");

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get("x-request-id")
            .and_then(|value| value.to_str().ok()),
        Some("test-request-123")
    );
}

#[tokio::test]
async fn test_openapi_json_and_swagger_ui_are_available_in_non_production() {
    let app = app_with(AppEnvironment::Development, true);

    let (status, _, payload) = get(app.clone(), "/api-docs/openapi.json").await;
    assert_eq!(status, StatusCode::OK);
    assert!(payload["paths"]["/health"].is_object());
    assert!(payload["paths"]["/api/v1/health"].is_object());
    assert!(payload["components"]["schemas"]["ErrorEnvelope"].is_object());
    assert!(payload["components"]["schemas"]["HealthStatus"].is_object());

    let (status, _, _) = get(app, "/swagger-ui/").await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn test_openapi_and_swagger_ui_are_absent_in_production_but_health_stays_public() {
    // In production AppConfig forces openapi_enabled=false; the router is
    // built from that resolved value, exactly as main.rs builds it.
    let app = app_with(AppEnvironment::Production, false);

    let (status, _, payload) = get(app.clone(), "/api-docs/openapi.json").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(payload["error"]["code"], "NOT_FOUND");

    let (status, _, _) = get(app.clone(), "/swagger-ui/").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _, payload) = get(app, "/health").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(payload["data"]["status"], "healthy");
    assert_eq!(payload["data"]["environment"], "production");
}

#[tokio::test]
async fn test_openapi_disabled_by_config_in_non_production() {
    let (status, _, _) = get(
        app_with(AppEnvironment::Development, false),
        "/api-docs/openapi.json",
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
