//! HTTP middleware layer (Section 6.4 F): request ID propagation, structured
//! logging context, and the fallback error handler.
//!
//! Authentication, RBAC, scope, and audit middleware arrive in S0.3 and will
//! be layered here without changing handler signatures.

use axum::extract::Request;
use axum::http::{HeaderName, HeaderValue};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use uuid::Uuid;

use crate::error::AppError;

pub const REQUEST_ID_HEADER: &str = "x-request-id";

/// Request identifier carried in request extensions and the `x-request-id`
/// response header, so logs and error responses share one correlation ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestId(pub String);

/// Assigns or propagates `x-request-id` and records it in a tracing span.
///
/// A well-formed client-supplied ID is echoed; a missing or malformed one
/// is replaced with a fresh UUID. The same value is returned as a response
/// header on every response, including error responses.
pub async fn request_id_middleware(mut request: Request, next: Next) -> Response {
    let request_id = request
        .headers()
        .get(REQUEST_ID_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.len() <= 128)
        .map(ToString::to_string)
        .unwrap_or_else(|| Uuid::new_v4().to_string());

    request
        .extensions_mut()
        .insert(RequestId(request_id.clone()));

    let span = tracing::info_span!("http_request", request_id = %request_id);
    let _guard = span.enter();
    tracing::debug!(
        method = %request.method(),
        uri = %request.uri(),
        "Request received"
    );

    let mut response = next.run(request).await;
    if let Ok(value) = HeaderValue::from_str(&request_id) {
        response
            .headers_mut()
            .insert(HeaderName::from_static(REQUEST_ID_HEADER), value);
    }
    response
}

/// Fallback for unmatched routes: returns the Section 9.1 error envelope
/// with `404 NOT_FOUND` instead of Axum's plain-text default.
pub async fn not_found_fallback() -> Response {
    AppError::not_found("Rute tidak ditemukan.").into_response()
}
