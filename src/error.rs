use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use thiserror::Error;
use utoipa::ToSchema;

/// Field-level or rule-level error detail returned in API error payloads.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, ToSchema)]
pub struct ErrorDetail {
    /// Name of the offending field, when the issue is field-specific.
    #[schema(nullable = true)]
    pub field: Option<String>,
    pub issue: String,
}

impl ErrorDetail {
    pub fn new(field: Option<String>, issue: impl Into<String>) -> Self {
        Self {
            field,
            issue: issue.into(),
        }
    }
}

/// Standardized error envelope defined in Section 9.1 of PLAN.md.
///
/// Every non-2xx API response uses exactly this shape:
/// `{ "error": { "code": "...", "message": "...", "details": [...] } }`.
/// The `code` is a stable English machine-readable identifier; the
/// `message` is user-facing and may be in Indonesian (Section 6.5).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ErrorEnvelope {
    pub error: ErrorBody,
}

/// Inner body of the standardized API error envelope.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ErrorBody {
    /// Stable error code: `VALIDATION_ERROR`, `UNAUTHORIZED`, `FORBIDDEN`,
    /// `NOT_FOUND`, `CONFLICT`, `SERVICE_UNAVAILABLE`, or `INTERNAL_ERROR`.
    pub code: &'static str,
    pub message: String,
    pub details: Vec<ErrorDetail>,
}

/// Centralized application error type across transport, application, and infrastructure layers.
#[derive(Debug, Error)]
pub enum AppError {
    #[error("validation error: {message}")]
    Validation {
        message: String,
        details: Vec<ErrorDetail>,
    },

    #[error("unauthorized: {0}")]
    Unauthorized(String),

    #[error("forbidden: {0}")]
    Forbidden(String),

    #[error("resource not found: {0}")]
    NotFound(String),

    #[error("conflict: {0}")]
    Conflict(String),

    #[error("rate limited: retry after {retry_after_seconds}s")]
    RateLimited { retry_after_seconds: u64 },

    #[error("service unavailable: {0}")]
    ServiceUnavailable(String),

    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),

    #[error("internal server error: {0}")]
    Internal(String),
}

impl AppError {
    /// Builds a `400 VALIDATION_ERROR` with field-level details.
    pub fn validation(message: impl Into<String>, details: Vec<ErrorDetail>) -> Self {
        Self::Validation {
            message: message.into(),
            details,
        }
    }

    /// Builds a `404 NOT_FOUND` error.
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::NotFound(message.into())
    }

    /// Builds a `409 CONFLICT` error.
    pub fn conflict(message: impl Into<String>) -> Self {
        Self::Conflict(message.into())
    }

    /// Returns the HTTP status code and stable machine-readable error code.
    pub fn status_and_code(&self) -> (StatusCode, &'static str) {
        match self {
            Self::Validation { .. } => (StatusCode::BAD_REQUEST, "VALIDATION_ERROR"),
            Self::Unauthorized(_) => (StatusCode::UNAUTHORIZED, "UNAUTHORIZED"),
            Self::Forbidden(_) => (StatusCode::FORBIDDEN, "FORBIDDEN"),
            Self::NotFound(_) => (StatusCode::NOT_FOUND, "NOT_FOUND"),
            Self::Conflict(_) => (StatusCode::CONFLICT, "CONFLICT"),
            Self::RateLimited { .. } => (StatusCode::TOO_MANY_REQUESTS, "RATE_LIMITED"),
            Self::ServiceUnavailable(_) => (StatusCode::SERVICE_UNAVAILABLE, "SERVICE_UNAVAILABLE"),
            Self::Database(_) | Self::Internal(_) => {
                (StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL_ERROR")
            }
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, code) = self.status_and_code();

        let (message, details) = match &self {
            Self::Validation { message, details } => (message.clone(), details.clone()),
            Self::Unauthorized(msg)
            | Self::Forbidden(msg)
            | Self::NotFound(msg)
            | Self::Conflict(msg)
            | Self::ServiceUnavailable(msg) => (msg.clone(), Vec::new()),
            Self::RateLimited { .. } => (
                "Terlalu banyak percobaan autentikasi. Silakan coba lagi nanti.".to_string(),
                Vec::new(),
            ),
            Self::Database(err) => {
                tracing::error!(error = %err, code, "Database operation failed");
                (
                    "Terjadi kesalahan pada basis data internal.".to_string(),
                    Vec::new(),
                )
            }
            Self::Internal(err) => {
                tracing::error!(error = %err, code, "Unhandled internal error");
                (
                    "Terjadi kesalahan internal pada server.".to_string(),
                    Vec::new(),
                )
            }
        };

        let payload = ErrorEnvelope {
            error: ErrorBody {
                code,
                message,
                details,
            },
        };

        let mut response = (status, Json(payload)).into_response();
        if let Self::RateLimited {
            retry_after_seconds,
        } = &self
        {
            response.headers_mut().insert(
                axum::http::header::RETRY_AFTER,
                axum::http::HeaderValue::from_str(&retry_after_seconds.to_string())
                    .unwrap_or_else(|_| axum::http::HeaderValue::from_static("60")),
            );
        }
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_status_and_code_mapping_is_stable() {
        assert_eq!(
            AppError::validation("invalid", Vec::new()).status_and_code(),
            (StatusCode::BAD_REQUEST, "VALIDATION_ERROR")
        );
        assert_eq!(
            AppError::Unauthorized("x".to_string()).status_and_code(),
            (StatusCode::UNAUTHORIZED, "UNAUTHORIZED")
        );
        assert_eq!(
            AppError::Forbidden("x".to_string()).status_and_code(),
            (StatusCode::FORBIDDEN, "FORBIDDEN")
        );
        assert_eq!(
            AppError::not_found("x").status_and_code(),
            (StatusCode::NOT_FOUND, "NOT_FOUND")
        );
        assert_eq!(
            AppError::conflict("x").status_and_code(),
            (StatusCode::CONFLICT, "CONFLICT")
        );
        assert_eq!(
            AppError::ServiceUnavailable("x".to_string()).status_and_code(),
            (StatusCode::SERVICE_UNAVAILABLE, "SERVICE_UNAVAILABLE")
        );
        assert_eq!(
            AppError::Internal("x".to_string()).status_and_code(),
            (StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL_ERROR")
        );
    }
}
