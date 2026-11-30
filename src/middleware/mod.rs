//! HTTP middleware layer (Sections 6.4 D/F, 9.1): request ID propagation,
//! structured logging context, authentication context, RBAC and branch /
//! warehouse scope checks, and the fallback error handler.
//!
//! Authentication is an extractor (`AuthContext`), not a global layer, so
//! public routes (`/health`, login, refresh) stay reachable while every
//! protected handler declares the authenticated context it needs.

use axum::extract::{FromRequestParts, Request};
use axum::http::request::Parts;
use axum::http::{HeaderName, HeaderValue};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use jsonwebtoken::{DecodingKey, Validation, decode};
use uuid::Uuid;

use crate::error::AppError;
use crate::modules::iam::domain::{AccessTokenClaims, permission_granted};
use crate::state::AppState;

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

/// Authenticated caller context extracted from a Bearer access token.
///
/// Rejection is `401 UNAUTHORIZED` when the token is missing, malformed,
/// expired, or not an access token (Sections 9.1, 10).
#[derive(Debug, Clone, PartialEq)]
pub struct AuthContext {
    pub user_id: Uuid,
    pub username: String,
    pub roles: Vec<String>,
    pub permissions: Vec<String>,
    pub branch_scopes: Vec<Uuid>,
    pub warehouse_scopes: Vec<Uuid>,
    /// True only when this session completed MFA verification.
    pub mfa_verified: bool,
}

impl AuthContext {
    pub fn has_role(&self, role_code: &str) -> bool {
        self.roles.iter().any(|role| role == role_code)
    }

    pub fn is_super_admin(&self) -> bool {
        self.has_role("super_admin")
    }

    /// Permission check with super-admin bypass and wildcard support.
    pub fn has_permission(&self, permission_code: &str) -> bool {
        self.is_super_admin() || permission_granted(&self.permissions, permission_code)
    }

    pub fn require_permission(&self, permission_code: &str) -> Result<(), AppError> {
        if self.has_permission(permission_code) {
            Ok(())
        } else {
            Err(AppError::Forbidden(
                "Anda tidak memiliki izin untuk melakukan tindakan ini.".to_string(),
            ))
        }
    }

    /// Branch scope check: super admins are unscoped; everyone else must
    /// hold an explicit branch scope (Section 7.1, scenario 18).
    pub fn has_branch_scope(&self, branch_id: Uuid) -> bool {
        self.is_super_admin() || self.branch_scopes.contains(&branch_id)
    }

    pub fn require_branch_scope(&self, branch_id: Uuid) -> Result<(), AppError> {
        if self.has_branch_scope(branch_id) {
            Ok(())
        } else {
            Err(AppError::Forbidden(
                "Data cabang ini berada di luar cakupan akses Anda.".to_string(),
            ))
        }
    }

    pub fn has_warehouse_scope(&self, warehouse_id: Uuid) -> bool {
        self.is_super_admin() || self.warehouse_scopes.contains(&warehouse_id)
    }

    pub fn require_warehouse_scope(&self, warehouse_id: Uuid) -> Result<(), AppError> {
        if self.has_warehouse_scope(warehouse_id) {
            Ok(())
        } else {
            Err(AppError::Forbidden(
                "Data gudang ini berada di luar cakupan akses Anda.".to_string(),
            ))
        }
    }
}

impl FromRequestParts<AppState> for AuthContext {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let token = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| {
                value
                    .strip_prefix("Bearer ")
                    .or_else(|| value.strip_prefix("bearer "))
            })
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                AppError::Unauthorized("Token autentikasi tidak ditemukan.".to_string())
            })?;

        let mut validation = Validation::default();
        validation.set_issuer(&[state.auth_config.jwt_issuer.as_str()]);
        validation.set_audience(&[state.auth_config.jwt_audience.as_str()]);
        validation.required_spec_claims = ["exp", "iss", "aud"]
            .into_iter()
            .map(str::to_string)
            .collect();
        let claims = decode::<AccessTokenClaims>(
            token,
            &DecodingKey::from_secret(state.auth_config.jwt_secret.as_bytes()),
            &validation,
        )
        .map_err(|_| {
            AppError::Unauthorized("Token autentikasi tidak valid atau kedaluwarsa.".to_string())
        })?
        .claims;

        if claims.token_type != "access" {
            return Err(AppError::Unauthorized(
                "Token autentikasi tidak valid atau kedaluwarsa.".to_string(),
            ));
        }
        let user_id = claims
            .sub
            .parse::<Uuid>()
            .map_err(|_| AppError::Unauthorized("Token autentikasi tidak valid.".to_string()))?;
        let service = state.iam_service.as_ref().ok_or_else(|| {
            AppError::Unauthorized("Sesi autentikasi tidak dapat diverifikasi.".to_string())
        })?;
        match service
            .validate_session(user_id, claims.session_version)
            .await
        {
            Ok(true) => {}
            Ok(false) => {
                return Err(AppError::Unauthorized(
                    "Sesi telah berakhir. Silakan masuk kembali.".to_string(),
                ));
            }
            Err(crate::modules::iam::application::IamError::Database(_)) => {
                return Err(AppError::ServiceUnavailable(
                    "Layanan autentikasi sedang tidak tersedia.".to_string(),
                ));
            }
            Err(_) => {
                return Err(AppError::Unauthorized(
                    "Sesi autentikasi tidak dapat diverifikasi.".to_string(),
                ));
            }
        }

        Ok(Self {
            user_id,
            username: claims.username,
            roles: claims.roles,
            permissions: claims.permissions,
            branch_scopes: claims.branch_scopes,
            warehouse_scopes: claims.warehouse_scopes,
            mfa_verified: claims.mfa_verified,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(roles: Vec<String>, permissions: Vec<String>, branches: Vec<Uuid>) -> AuthContext {
        AuthContext {
            user_id: Uuid::new_v4(),
            username: "tester".to_string(),
            roles,
            permissions,
            branch_scopes: branches,
            warehouse_scopes: Vec::new(),
            mfa_verified: false,
        }
    }

    #[test]
    fn test_super_admin_bypasses_permission_and_scope_checks() {
        let auth = context(vec!["super_admin".to_string()], Vec::new(), Vec::new());
        assert!(auth.has_permission("users.delete"));
        assert!(auth.has_branch_scope(Uuid::new_v4()));
    }

    #[test]
    fn test_scope_check_rejects_branch_outside_scope() {
        let allowed = Uuid::new_v4();
        let auth = context(
            vec!["admin_cabang".to_string()],
            vec!["users.read".to_string()],
            vec![allowed],
        );
        assert!(auth.require_branch_scope(allowed).is_ok());
        assert_eq!(
            auth.require_branch_scope(Uuid::new_v4())
                .expect_err("other branch must be rejected")
                .status_and_code()
                .1,
            "FORBIDDEN"
        );
        assert!(auth.require_permission("users.read").is_ok());
        assert!(auth.require_permission("users.delete").is_err());
    }
}
