//! OpenAPI contract (D9, Section 9.1), generated from code with `utoipa`.
//!
//! The JSON document is served at `/api-docs/openapi.json` and Swagger UI at
//! `/swagger-ui` in non-production only; both routes are absent in
//! production (see `AppConfig::openapi_enabled`, Sections 6.4 D and 9.1).
//! Business endpoints themselves always require a Bearer access token.

use utoipa::OpenApi;
use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};

use crate::error::{ErrorBody, ErrorDetail, ErrorEnvelope};
use crate::modules::iam::handler::{
    ApprovalCheckRequest, ApprovalCheckResponse, ApprovalMatrixResponse, AuditLogResponse,
    AuthTokenResponse, CreateUserRequest, LoginRequest, MfaDisableRequest, MfaEnableRequest,
    MfaRequiredResponse, MfaSetupResponse, MfaVerifyRequest, PermissionResponse, RefreshRequest,
    RoleResponse, UpdateUserRequest, UpsertApprovalMatrixRequest, UpsertRoleRequest, UserResponse,
    VerifyChainResponse,
};
use crate::modules::system::handler::HealthStatus;
use crate::shared::{ApiResponse, PageMeta, PaginatedResponse};

struct SecurityAddon;

impl utoipa::Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        if let Some(components) = openapi.components.as_mut() {
            components.add_security_scheme(
                "bearer_auth",
                SecurityScheme::Http(
                    HttpBuilder::new()
                        .scheme(HttpAuthScheme::Bearer)
                        .bearer_format("JWT")
                        .build(),
                ),
            );
        }
    }
}

#[derive(OpenApi)]
#[openapi(
    info(
        title = "PBF ERP API",
        version = "0.1.0",
        description = "Backend API for the Pharmaceutical Wholesaler (PBF) Distributor ERP. Base path: /api/v1. Error responses follow the Section 9.1 envelope."
    ),
    modifiers(&SecurityAddon),
    paths(
        crate::modules::system::handler::health_check_handler,
        crate::modules::system::handler::api_v1_health_check_handler,
        crate::modules::iam::handler::login_handler,
        crate::modules::iam::handler::mfa_verify_handler,
        crate::modules::iam::handler::mfa_setup_handler,
        crate::modules::iam::handler::mfa_enable_handler,
        crate::modules::iam::handler::mfa_disable_handler,
        crate::modules::iam::handler::refresh_handler,
        crate::modules::iam::handler::logout_handler,
        crate::modules::iam::handler::me_handler,
        crate::modules::iam::handler::list_users_handler,
        crate::modules::iam::handler::create_user_handler,
        crate::modules::iam::handler::get_user_handler,
        crate::modules::iam::handler::update_user_handler,
        crate::modules::iam::handler::delete_user_handler,
        crate::modules::iam::handler::list_roles_handler,
        crate::modules::iam::handler::create_role_handler,
        crate::modules::iam::handler::get_role_handler,
        crate::modules::iam::handler::update_role_handler,
        crate::modules::iam::handler::delete_role_handler,
        crate::modules::iam::handler::list_permissions_handler,
        crate::modules::iam::handler::list_approval_matrices_handler,
        crate::modules::iam::handler::create_approval_matrix_handler,
        crate::modules::iam::handler::get_approval_matrix_handler,
        crate::modules::iam::handler::update_approval_matrix_handler,
        crate::modules::iam::handler::delete_approval_matrix_handler,
        crate::modules::iam::handler::approval_check_handler,
        crate::modules::iam::handler::list_audit_logs_handler,
        crate::modules::iam::handler::verify_chain_handler,
    ),
    components(schemas(
        HealthStatus,
        ApiResponse<HealthStatus>,
        PaginatedResponse<HealthStatus>,
        PageMeta,
        ErrorEnvelope,
        ErrorBody,
        ErrorDetail,
        LoginRequest,
        MfaVerifyRequest,
        MfaEnableRequest,
        MfaDisableRequest,
        RefreshRequest,
        AuthTokenResponse,
        MfaRequiredResponse,
        MfaSetupResponse,
        UserResponse,
        CreateUserRequest,
        UpdateUserRequest,
        RoleResponse,
        UpsertRoleRequest,
        PermissionResponse,
        ApprovalMatrixResponse,
        UpsertApprovalMatrixRequest,
        ApprovalCheckRequest,
        ApprovalCheckResponse,
        AuditLogResponse,
        VerifyChainResponse,
        ApiResponse<UserResponse>,
        ApiResponse<AuthTokenResponse>,
        PaginatedResponse<UserResponse>,
        PaginatedResponse<AuditLogResponse>,
    )),
    tags(
        (name = "Health", description = "Liveness and database readiness probes"),
        (name = "Auth", description = "Login, MFA, refresh-token rotation, and logout"),
        (name = "IAM", description = "Users, roles, permissions, approval matrices, and audit logs"),
    )
)]
pub struct ApiDoc;
