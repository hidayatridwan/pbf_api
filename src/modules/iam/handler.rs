//! HTTP handler layer of the IAM module (Section 6.4 A).
//!
//! Handlers only validate transport concerns, enforce RBAC/scope through
//! `AuthContext`, call the application service, and map results to DTOs.
//! No business rules or SQL live here.

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;
use uuid::Uuid;

use super::application::{
    CreateUserInput, IamError, IamService, LoginOutcome, UpdateUserInput,
    UpsertApprovalMatrixInput, UpsertRoleInput,
};
use super::domain::{
    ApprovalMatrixRecord, PermissionRecord, RoleRecord, UserAggregate, is_high_risk_role,
    sha256_hex,
};
use crate::error::{AppError, ErrorDetail, ErrorEnvelope};
use crate::middleware::{AuthContext, RequestId};
use crate::shared::{ApiResponse, PaginatedResponse, PaginationParams};
use crate::state::AppState;

// ---------------------------------------------------------------------------
// DTOs
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, ToSchema)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct MfaVerifyRequest {
    pub mfa_token: String,
    pub code: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct MfaEnableRequest {
    pub code: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct RefreshRequest {
    pub refresh_token: String,
}

#[derive(Debug, Deserialize, ToSchema, Default)]
pub struct LogoutRequest {
    pub refresh_token: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct UserResponse {
    pub id: Uuid,
    pub username: String,
    pub email: String,
    pub full_name: String,
    pub is_active: bool,
    pub roles: Vec<String>,
    pub permissions: Vec<String>,
    pub branch_scopes: Vec<Uuid>,
    pub warehouse_scopes: Vec<Uuid>,
    pub mfa_enabled: bool,
    pub mfa_required: bool,
}

impl From<&UserAggregate> for UserResponse {
    fn from(user: &UserAggregate) -> Self {
        let profile = user.public_profile();
        Self {
            id: profile.id,
            username: profile.username,
            email: profile.email,
            full_name: profile.full_name,
            is_active: profile.is_active,
            roles: profile.roles,
            permissions: profile.permissions,
            branch_scopes: profile.branch_scopes,
            warehouse_scopes: profile.warehouse_scopes,
            mfa_enabled: profile.mfa_enabled,
            mfa_required: profile.mfa_required,
        }
    }
}

impl From<UserAggregate> for UserResponse {
    fn from(user: UserAggregate) -> Self {
        Self::from(&user)
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AuthTokenResponse {
    pub access_token: String,
    pub refresh_token: String,
    pub token_type: String,
    pub expires_in: i64,
    pub mfa_required: bool,
    pub user: UserResponse,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MfaRequiredResponse {
    pub mfa_required: bool,
    pub mfa_token: String,
    pub user: UserResponse,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MfaSetupResponse {
    pub secret: String,
    pub otpauth_uri: String,
    pub mfa_enabled: bool,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateUserRequest {
    pub username: String,
    pub email: String,
    pub password: String,
    pub full_name: String,
    #[serde(default)]
    pub role_ids: Vec<Uuid>,
    #[serde(default)]
    pub branch_scopes: Vec<Uuid>,
    #[serde(default)]
    pub warehouse_scopes: Vec<Uuid>,
}

#[derive(Debug, Deserialize, ToSchema, Default)]
pub struct UpdateUserRequest {
    pub email: Option<String>,
    pub full_name: Option<String>,
    pub is_active: Option<bool>,
    pub password: Option<String>,
    pub role_ids: Option<Vec<Uuid>>,
    pub branch_scopes: Option<Vec<Uuid>>,
    pub warehouse_scopes: Option<Vec<Uuid>>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RoleResponse {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    pub description: Option<String>,
    pub is_system: bool,
    pub is_active: bool,
    pub permission_codes: Vec<String>,
}

impl From<RoleRecord> for RoleResponse {
    fn from(role: RoleRecord) -> Self {
        Self {
            id: role.id,
            code: role.code,
            name: role.name,
            description: role.description,
            is_system: role.is_system,
            is_active: role.is_active,
            permission_codes: role.permission_codes,
        }
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpsertRoleRequest {
    pub code: String,
    pub name: String,
    pub description: Option<String>,
    #[serde(default = "default_true")]
    pub is_active: bool,
    #[serde(default)]
    pub permission_ids: Vec<Uuid>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PermissionResponse {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    pub description: Option<String>,
    pub resource: String,
    pub action: String,
}

impl From<PermissionRecord> for PermissionResponse {
    fn from(permission: PermissionRecord) -> Self {
        Self {
            id: permission.id,
            code: permission.code,
            name: permission.name,
            description: permission.description,
            resource: permission.resource,
            action: permission.action,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ApprovalMatrixResponse {
    pub id: Uuid,
    pub document_type: String,
    pub maker_role_codes: Vec<String>,
    pub checker_role_codes: Vec<String>,
    pub requires_apj: bool,
    pub requires_mfa: bool,
    pub description: Option<String>,
    pub is_active: bool,
}

impl From<ApprovalMatrixRecord> for ApprovalMatrixResponse {
    fn from(matrix: ApprovalMatrixRecord) -> Self {
        Self {
            id: matrix.id,
            document_type: matrix.document_type,
            maker_role_codes: matrix.maker_role_codes,
            checker_role_codes: matrix.checker_role_codes,
            requires_apj: matrix.requires_apj,
            requires_mfa: matrix.requires_mfa,
            description: matrix.description,
            is_active: matrix.is_active,
        }
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpsertApprovalMatrixRequest {
    pub document_type: String,
    #[serde(default)]
    pub maker_role_codes: Vec<String>,
    #[serde(default)]
    pub checker_role_codes: Vec<String>,
    #[serde(default)]
    pub requires_apj: bool,
    #[serde(default)]
    pub requires_mfa: bool,
    pub description: Option<String>,
    #[serde(default = "default_true")]
    pub is_active: bool,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ApprovalCheckRequest {
    pub document_type: String,
    pub maker_user_id: Uuid,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ApprovalCheckResponse {
    pub allowed: bool,
    pub reason: String,
    pub document_type: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AuditLogResponse {
    pub sequence_no: i64,
    pub request_id: Option<String>,
    pub actor_user_id: Option<Uuid>,
    pub actor_username: Option<String>,
    pub actor_roles: Vec<String>,
    pub action: String,
    pub entity_type: Option<String>,
    pub entity_id: Option<String>,
    pub before_value: Option<Value>,
    pub after_value: Option<Value>,
    pub reason: Option<String>,
    pub prev_hash: String,
    pub entry_hash: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct VerifyChainResponse {
    pub valid: bool,
    pub checked_entries: u64,
    pub first_invalid_sequence: Option<i64>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct PaginationQuery {
    pub page: Option<u64>,
    pub per_page: Option<u64>,
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn service(state: &AppState) -> Result<Arc<IamService>, AppError> {
    state.iam_service.clone().ok_or_else(|| {
        AppError::ServiceUnavailable("Layanan autentikasi sedang tidak tersedia.".to_string())
    })
}

fn map_iam_error(error: IamError) -> AppError {
    match error {
        IamError::InvalidCredentials | IamError::UserInactive => {
            AppError::Unauthorized("Username atau kata sandi tidak valid.".to_string())
        }
        IamError::MfaInvalid => AppError::Unauthorized("Kode MFA tidak valid.".to_string()),
        IamError::TokenInvalid => {
            AppError::Unauthorized("Token tidak valid atau kedaluwarsa.".to_string())
        }
        IamError::TokenReuseDetected => AppError::Unauthorized(
            "Sesi telah dicabut karena token lama digunakan kembali. Silakan masuk kembali."
                .to_string(),
        ),
        IamError::RateLimited(retry_after_seconds) => AppError::RateLimited {
            retry_after_seconds,
        },
        IamError::NotFound(message) => AppError::not_found(translate_not_found(&message)),
        IamError::Duplicate(_) => AppError::conflict("Data dengan identitas yang sama sudah ada."),
        IamError::Conflict(message) => AppError::conflict(message),
        IamError::Validation(message) => AppError::validation(
            "Data yang dikirim tidak valid.",
            vec![ErrorDetail::new(None, message)],
        ),
        IamError::Forbidden(message) => AppError::Forbidden(message),
        IamError::Database(message) | IamError::Internal(message) => AppError::Internal(message),
    }
}

fn translate_not_found(message: &str) -> String {
    match message {
        "user not found" => "Pengguna tidak ditemukan.".to_string(),
        "role not found" => "Peran tidak ditemukan.".to_string(),
        "approval matrix not found" => "Matriks persetujuan tidak ditemukan.".to_string(),
        other => other.to_string(),
    }
}

#[allow(dead_code)]
fn request_id(extension: Option<&RequestId>) -> Option<String> {
    extension.map(|value| value.0.clone())
}

async fn actor(state: &AppState, auth: &AuthContext) -> Result<UserAggregate, AppError> {
    service(state)?
        .get_user(auth.user_id)
        .await
        .map_err(map_iam_error)
}

/// Enforces branch scope for a target user: a non-super-admin may only see
/// users in their own branches, or themselves.
fn require_user_scope(auth: &AuthContext, target: &UserAggregate) -> Result<(), AppError> {
    if auth.is_super_admin() || auth.user_id == target.id {
        return Ok(());
    }
    let shares_branch = target
        .branch_scopes
        .iter()
        .any(|branch| auth.branch_scopes.contains(branch));
    if shares_branch {
        Ok(())
    } else {
        Err(AppError::Forbidden(
            "Data pengguna ini berada di luar cakupan akses Anda.".to_string(),
        ))
    }
}

enum IdempotencyStart {
    Proceed(Option<Uuid>),
    Replay(StatusCode, Value),
}

async fn begin_idempotency(
    state: &AppState,
    auth: &AuthContext,
    headers: &HeaderMap,
    operation: &str,
    raw_body: &[u8],
) -> Result<IdempotencyStart, AppError> {
    let Some(key) = headers
        .get("Idempotency-Key")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Ok(IdempotencyStart::Proceed(None));
    };
    let payload_text = String::from_utf8_lossy(raw_body).to_string();
    match service(state)?
        .begin_idempotency(auth.user_id, operation, key, &sha256_hex(&payload_text))
        .await
        .map_err(map_iam_error)?
    {
        super::application::IdempotencyBegin::Started(id) => {
            Ok(IdempotencyStart::Proceed(Some(id)))
        }
        super::application::IdempotencyBegin::Replay(record) => Ok(IdempotencyStart::Replay(
            StatusCode::from_u16(record.response_status.unwrap_or(200) as u16)
                .unwrap_or(StatusCode::OK),
            record.response_body.unwrap_or_else(|| json!({})),
        )),
        super::application::IdempotencyBegin::Conflict => Err(AppError::conflict(
            "Idempotency-Key sudah digunakan untuk permintaan lain atau masih diproses.",
        )),
    }
}

async fn complete_idempotency(
    state: &AppState,
    record_id: Option<Uuid>,
    status: StatusCode,
    body: &Value,
) {
    if let (Some(id), Ok(svc)) = (record_id, service(state)) {
        let _ = svc
            .complete_idempotency(id, i32::from(status.as_u16()), body.clone())
            .await;
    }
}

/// Releases a reserved idempotency key after a failed attempt so the request
/// can be retried with the same key instead of staying stuck in progress.
async fn fail_idempotency(state: &AppState, record_id: Option<Uuid>) {
    if let (Some(id), Ok(svc)) = (record_id, service(state)) {
        let _ = svc.abort_idempotency(id).await;
    }
}

/// Non-super-admins may not grant or revoke high-risk roles (super admin,
/// APJ, finance), even inside their own branch, to prevent privilege
/// escalation (Sections 6.4 D, 7.1).
async fn authorize_role_assignment(
    state: &AppState,
    auth: &AuthContext,
    target: Option<&UserAggregate>,
    role_ids: &[Uuid],
) -> Result<(), AppError> {
    if auth.is_super_admin() {
        return Ok(());
    }
    if target.is_some_and(|user| user.roles.iter().any(|role| is_high_risk_role(role))) {
        return Err(AppError::Forbidden(
            "Peran pengguna ini hanya dapat diubah oleh Super Admin.".to_string(),
        ));
    }
    let repository = service(state)?;
    for role_id in role_ids {
        let role = repository
            .find_role_by_id(*role_id)
            .await
            .map_err(map_iam_error)?
            .ok_or_else(|| {
                AppError::validation(
                    "Data yang dikirim tidak valid.",
                    vec![ErrorDetail::new(
                        Some("role_ids".to_string()),
                        "role not found".to_string(),
                    )],
                )
            })?;
        if is_high_risk_role(&role.code) {
            return Err(AppError::Forbidden(
                "Hanya Super Admin yang dapat memberikan peran berisiko tinggi.".to_string(),
            ));
        }
    }
    Ok(())
}

fn parse_body<T: serde::de::DeserializeOwned>(raw: &[u8]) -> Result<T, AppError> {
    serde_json::from_slice(raw).map_err(|error| {
        AppError::validation(
            "Data yang dikirim tidak valid.",
            vec![ErrorDetail::new(None, error.to_string())],
        )
    })
}

// ---------------------------------------------------------------------------
// Auth handlers
// ---------------------------------------------------------------------------

#[utoipa::path(post, path = "/api/v1/auth/login", tag = "Auth",
    request_body = LoginRequest,
    responses(
        (status = 200, description = "Authenticated, or MFA verification required", body = AuthTokenResponse),
        (status = 401, description = "Invalid credentials", body = ErrorEnvelope),
    ))]
pub async fn login_handler(
    State(state): State<AppState>,
    Extension(request_id_ext): Extension<RequestId>,
    Json(payload): Json<LoginRequest>,
) -> Result<Response, AppError> {
    let svc = service(&state)?;
    svc.check_auth_rate_limit("login", &payload.username.trim().to_ascii_lowercase())
        .map_err(map_iam_error)?;
    match svc
        .login(
            &payload.username,
            &payload.password,
            Some(&request_id_ext.0),
        )
        .await
        .map_err(map_iam_error)?
    {
        LoginOutcome::Authenticated(pair) => Ok((
            StatusCode::OK,
            Json(ApiResponse::new(AuthTokenResponse {
                access_token: pair.access_token,
                refresh_token: pair.refresh_token,
                token_type: "Bearer".to_string(),
                expires_in: pair.expires_in,
                mfa_required: false,
                user: UserResponse::from(&pair.user),
            })),
        )
            .into_response()),
        LoginOutcome::MfaRequired { mfa_token, user } => Ok((
            StatusCode::OK,
            Json(ApiResponse::new(MfaRequiredResponse {
                mfa_required: true,
                mfa_token,
                user: UserResponse::from(&user),
            })),
        )
            .into_response()),
    }
}

#[utoipa::path(post, path = "/api/v1/auth/mfa/verify", tag = "Auth",
    request_body = MfaVerifyRequest,
    responses(
        (status = 200, description = "MFA verified; token pair issued", body = AuthTokenResponse),
        (status = 401, description = "Invalid MFA code or challenge token", body = ErrorEnvelope),
    ))]
pub async fn mfa_verify_handler(
    State(state): State<AppState>,
    Extension(request_id_ext): Extension<RequestId>,
    Json(payload): Json<MfaVerifyRequest>,
) -> Result<Json<ApiResponse<AuthTokenResponse>>, AppError> {
    let svc = service(&state)?;
    svc.check_auth_rate_limit("mfa_verify", &sha256_hex(&payload.mfa_token))
        .map_err(map_iam_error)?;
    let pair = svc
        .verify_mfa(&payload.mfa_token, &payload.code, Some(&request_id_ext.0))
        .await
        .map_err(map_iam_error)?;
    Ok(Json(ApiResponse::new(AuthTokenResponse {
        access_token: pair.access_token,
        refresh_token: pair.refresh_token,
        token_type: "Bearer".to_string(),
        expires_in: pair.expires_in,
        mfa_required: false,
        user: UserResponse::from(&pair.user),
    })))
}

#[utoipa::path(post, path = "/api/v1/auth/mfa/setup", tag = "Auth",
    responses(
        (status = 200, description = "Pending MFA secret generated", body = MfaSetupResponse),
        (status = 401, description = "Missing or invalid access token", body = ErrorEnvelope),
    ), security(("bearer_auth" = [])))]
pub async fn mfa_setup_handler(
    State(state): State<AppState>,
    auth: AuthContext,
    Extension(request_id_ext): Extension<RequestId>,
) -> Result<Json<ApiResponse<MfaSetupResponse>>, AppError> {
    let svc = service(&state)?;
    svc.check_auth_rate_limit("mfa_setup", &auth.user_id.to_string())
        .map_err(map_iam_error)?;
    let (secret, otpauth_uri) = svc
        .setup_mfa(auth.user_id, Some(&request_id_ext.0))
        .await
        .map_err(map_iam_error)?;
    Ok(Json(ApiResponse::new(MfaSetupResponse {
        secret,
        otpauth_uri,
        mfa_enabled: false,
    })))
}

#[utoipa::path(post, path = "/api/v1/auth/mfa/enable", tag = "Auth",
    request_body = MfaEnableRequest,
    responses(
        (status = 200, description = "MFA enabled", body = MfaSetupResponse),
        (status = 401, description = "Invalid MFA code", body = ErrorEnvelope),
    ), security(("bearer_auth" = [])))]
pub async fn mfa_enable_handler(
    State(state): State<AppState>,
    auth: AuthContext,
    Extension(request_id_ext): Extension<RequestId>,
    Json(payload): Json<MfaEnableRequest>,
) -> Result<Json<ApiResponse<serde_json::Value>>, AppError> {
    let svc = service(&state)?;
    svc.check_auth_rate_limit("mfa_enable", &auth.user_id.to_string())
        .map_err(map_iam_error)?;
    svc.enable_mfa(auth.user_id, &payload.code, Some(&request_id_ext.0))
        .await
        .map_err(map_iam_error)?;
    Ok(Json(ApiResponse::new(json!({ "mfa_enabled": true }))))
}

#[utoipa::path(post, path = "/api/v1/auth/refresh", tag = "Auth",
    request_body = RefreshRequest,
    responses(
        (status = 200, description = "Rotated token pair", body = AuthTokenResponse),
        (status = 401, description = "Invalid, expired, or reused refresh token", body = ErrorEnvelope),
    ))]
pub async fn refresh_handler(
    State(state): State<AppState>,
    Extension(request_id_ext): Extension<RequestId>,
    Json(payload): Json<RefreshRequest>,
) -> Result<Json<ApiResponse<AuthTokenResponse>>, AppError> {
    let svc = service(&state)?;
    svc.check_auth_rate_limit("refresh", &sha256_hex(&payload.refresh_token))
        .map_err(map_iam_error)?;
    let pair = svc
        .refresh(&payload.refresh_token, Some(&request_id_ext.0))
        .await
        .map_err(map_iam_error)?;
    Ok(Json(ApiResponse::new(AuthTokenResponse {
        access_token: pair.access_token,
        refresh_token: pair.refresh_token,
        token_type: "Bearer".to_string(),
        expires_in: pair.expires_in,
        mfa_required: false,
        user: UserResponse::from(&pair.user),
    })))
}

#[utoipa::path(post, path = "/api/v1/auth/logout", tag = "Auth",
    responses(
        (status = 200, description = "Refresh token family revoked"),
        (status = 401, description = "Missing or invalid access token", body = ErrorEnvelope),
    ), security(("bearer_auth" = [])))]
pub async fn logout_handler(
    State(state): State<AppState>,
    auth: AuthContext,
    Extension(request_id_ext): Extension<RequestId>,
    payload: Option<Json<LogoutRequest>>,
) -> Result<Json<ApiResponse<serde_json::Value>>, AppError> {
    let refresh_token = payload.and_then(|Json(body)| body.refresh_token);
    service(&state)?
        .logout(
            auth.user_id,
            refresh_token.as_deref(),
            Some(&request_id_ext.0),
        )
        .await
        .map_err(map_iam_error)?;
    Ok(Json(ApiResponse::new(json!({ "logged_out": true }))))
}

#[utoipa::path(get, path = "/api/v1/auth/me", tag = "Auth",
    responses(
        (status = 200, description = "Current user profile", body = UserResponse),
        (status = 401, description = "Missing or invalid access token", body = ErrorEnvelope),
    ), security(("bearer_auth" = [])))]
pub async fn me_handler(
    State(state): State<AppState>,
    auth: AuthContext,
) -> Result<Json<ApiResponse<UserResponse>>, AppError> {
    let user = actor(&state, &auth).await?;
    Ok(Json(ApiResponse::new(UserResponse::from(&user))))
}

// ---------------------------------------------------------------------------
// User / role / permission handlers
// ---------------------------------------------------------------------------

#[utoipa::path(get, path = "/api/v1/users", tag = "IAM",
    params(("page" = Option<u64>, Query), ("per_page" = Option<u64>, Query)),
    responses(
        (status = 200, description = "User list", body = PaginatedResponse<UserResponse>),
        (status = 403, description = "Missing users.read permission", body = ErrorEnvelope),
    ), security(("bearer_auth" = [])))]
pub async fn list_users_handler(
    State(state): State<AppState>,
    auth: AuthContext,
    Query(query): Query<PaginationQuery>,
) -> Result<Json<PaginatedResponse<UserResponse>>, AppError> {
    auth.require_permission("users.read")?;
    let pagination = PaginationParams::from_query(query.page, query.per_page)?;
    let branch_filter = if auth.is_super_admin() {
        None
    } else if auth.branch_scopes.is_empty() {
        // No branch scope and not super admin: only the caller themselves.
        let me = actor(&state, &auth).await?;
        return Ok(Json(PaginatedResponse::new(
            vec![UserResponse::from(&me)],
            1,
            pagination.per_page,
            1,
        )));
    } else {
        Some(auth.branch_scopes.clone())
    };
    let (users, total) = service(&state)?
        .list_users(pagination.page, pagination.per_page, branch_filter)
        .await
        .map_err(map_iam_error)?;
    Ok(Json(PaginatedResponse::new(
        users.iter().map(UserResponse::from).collect(),
        pagination.page,
        pagination.per_page,
        total,
    )))
}

#[utoipa::path(post, path = "/api/v1/users", tag = "IAM",
    request_body = CreateUserRequest,
    responses(
        (status = 201, description = "User created", body = UserResponse),
        (status = 403, description = "Missing users.create permission", body = ErrorEnvelope),
        (status = 409, description = "Duplicate identity or idempotency payload conflict", body = ErrorEnvelope),
    ), security(("bearer_auth" = [])))]
pub async fn create_user_handler(
    State(state): State<AppState>,
    auth: AuthContext,
    Extension(request_id_ext): Extension<RequestId>,
    headers: HeaderMap,
    raw_body: Bytes,
) -> Result<Response, AppError> {
    auth.require_permission("users.create")?;
    let operation = "users.create";
    let record_id = match begin_idempotency(&state, &auth, &headers, operation, &raw_body).await? {
        IdempotencyStart::Proceed(id) => id,
        IdempotencyStart::Replay(status, body) => {
            return Ok((status, Json(body)).into_response());
        }
    };
    let result = create_user_inner(&state, &auth, &request_id_ext.0, &raw_body).await;
    match result {
        Ok((status, body)) => {
            complete_idempotency(&state, record_id, status, &body).await;
            Ok((status, Json(body)).into_response())
        }
        Err(error) => {
            fail_idempotency(&state, record_id).await;
            Err(error)
        }
    }
}

async fn create_user_inner(
    state: &AppState,
    auth: &AuthContext,
    request_id: &str,
    raw_body: &[u8],
) -> Result<(StatusCode, Value), AppError> {
    let payload: CreateUserRequest = parse_body(raw_body)?;
    // A scoped branch admin may only create users inside their own branches
    // and may not grant high-risk roles.
    if !auth.is_super_admin() {
        for branch_id in &payload.branch_scopes {
            auth.require_branch_scope(*branch_id)?;
        }
    }
    authorize_role_assignment(state, auth, None, &payload.role_ids).await?;
    let actor_user = actor(state, auth).await?;
    let created = service(state)?
        .create_user(
            &actor_user,
            &CreateUserInput {
                username: payload.username,
                email: payload.email,
                password: payload.password,
                full_name: payload.full_name,
                role_ids: payload.role_ids,
                branch_scopes: payload.branch_scopes,
                warehouse_scopes: payload.warehouse_scopes,
            },
            Some(request_id),
        )
        .await
        .map_err(map_iam_error)?;
    let body = serde_json::to_value(ApiResponse::new(UserResponse::from(&created)))
        .map_err(|error| AppError::Internal(error.to_string()))?;
    Ok((StatusCode::CREATED, body))
}

#[utoipa::path(get, path = "/api/v1/users/{id}", tag = "IAM",
    params(("id" = Uuid, Path)),
    responses(
        (status = 200, description = "User detail", body = UserResponse),
        (status = 403, description = "Outside branch scope", body = ErrorEnvelope),
        (status = 404, description = "User not found", body = ErrorEnvelope),
    ), security(("bearer_auth" = [])))]
pub async fn get_user_handler(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Result<Json<ApiResponse<UserResponse>>, AppError> {
    auth.require_permission("users.read")?;
    let user = service(&state)?.get_user(id).await.map_err(map_iam_error)?;
    require_user_scope(&auth, &user)?;
    Ok(Json(ApiResponse::new(UserResponse::from(&user))))
}

#[utoipa::path(put, path = "/api/v1/users/{id}", tag = "IAM",
    params(("id" = Uuid, Path)), request_body = UpdateUserRequest,
    responses(
        (status = 200, description = "User updated", body = UserResponse),
        (status = 403, description = "Missing permission or outside scope", body = ErrorEnvelope),
        (status = 404, description = "User not found", body = ErrorEnvelope),
    ), security(("bearer_auth" = [])))]
pub async fn update_user_handler(
    State(state): State<AppState>,
    auth: AuthContext,
    Extension(request_id_ext): Extension<RequestId>,
    Path(id): Path<Uuid>,
    Json(payload): Json<UpdateUserRequest>,
) -> Result<Json<ApiResponse<UserResponse>>, AppError> {
    auth.require_permission("users.update")?;
    let svc = service(&state)?;
    let existing = svc.get_user(id).await.map_err(map_iam_error)?;
    require_user_scope(&auth, &existing)?;
    if let Some(role_ids) = &payload.role_ids {
        authorize_role_assignment(&state, &auth, Some(&existing), role_ids).await?;
    } else {
        authorize_role_assignment(&state, &auth, Some(&existing), &[]).await?;
    }
    let actor_user = actor(&state, &auth).await?;
    let updated = svc
        .update_user(
            &actor_user,
            id,
            &UpdateUserInput {
                email: payload.email,
                full_name: payload.full_name,
                is_active: payload.is_active,
                password: payload.password,
                role_ids: payload.role_ids,
                branch_scopes: payload.branch_scopes,
                warehouse_scopes: payload.warehouse_scopes,
            },
            Some(&request_id_ext.0),
        )
        .await
        .map_err(map_iam_error)?;
    Ok(Json(ApiResponse::new(UserResponse::from(&updated))))
}

#[utoipa::path(delete, path = "/api/v1/users/{id}", tag = "IAM",
    params(("id" = Uuid, Path)),
    responses(
        (status = 200, description = "User deactivated"),
        (status = 403, description = "Missing permission or outside scope", body = ErrorEnvelope),
        (status = 404, description = "User not found", body = ErrorEnvelope),
    ), security(("bearer_auth" = [])))]
pub async fn delete_user_handler(
    State(state): State<AppState>,
    auth: AuthContext,
    Extension(request_id_ext): Extension<RequestId>,
    Path(id): Path<Uuid>,
) -> Result<Json<ApiResponse<serde_json::Value>>, AppError> {
    auth.require_permission("users.delete")?;
    let svc = service(&state)?;
    let existing = svc.get_user(id).await.map_err(map_iam_error)?;
    require_user_scope(&auth, &existing)?;
    authorize_role_assignment(&state, &auth, Some(&existing), &[]).await?;
    let actor_user = actor(&state, &auth).await?;
    svc.delete_user(&actor_user, id, Some(&request_id_ext.0))
        .await
        .map_err(map_iam_error)?;
    Ok(Json(ApiResponse::new(json!({ "deleted": true, "id": id }))))
}

#[utoipa::path(get, path = "/api/v1/roles", tag = "IAM",
    responses((status = 200, description = "Role list", body = Vec<RoleResponse>)), security(("bearer_auth" = [])))]
pub async fn list_roles_handler(
    State(state): State<AppState>,
    auth: AuthContext,
) -> Result<Json<ApiResponse<Vec<RoleResponse>>>, AppError> {
    auth.require_permission("roles.read")?;
    let roles = service(&state)?.list_roles().await.map_err(map_iam_error)?;
    Ok(Json(ApiResponse::new(
        roles.into_iter().map(RoleResponse::from).collect(),
    )))
}

#[utoipa::path(post, path = "/api/v1/roles", tag = "IAM", request_body = UpsertRoleRequest,
    responses((status = 201, description = "Role created", body = RoleResponse)), security(("bearer_auth" = [])))]
pub async fn create_role_handler(
    State(state): State<AppState>,
    auth: AuthContext,
    Extension(request_id_ext): Extension<RequestId>,
    headers: HeaderMap,
    raw_body: Bytes,
) -> Result<Response, AppError> {
    auth.require_permission("roles.create")?;
    let record_id = match begin_idempotency(&state, &auth, &headers, "roles.create", &raw_body)
        .await?
    {
        IdempotencyStart::Proceed(id) => id,
        IdempotencyStart::Replay(status, body) => return Ok((status, Json(body)).into_response()),
    };
    let result = create_role_inner(&state, &auth, &request_id_ext.0, &raw_body).await;
    match result {
        Ok((status, body)) => {
            complete_idempotency(&state, record_id, status, &body).await;
            Ok((status, Json(body)).into_response())
        }
        Err(error) => {
            fail_idempotency(&state, record_id).await;
            Err(error)
        }
    }
}

async fn create_role_inner(
    state: &AppState,
    auth: &AuthContext,
    request_id: &str,
    raw_body: &[u8],
) -> Result<(StatusCode, Value), AppError> {
    let payload: UpsertRoleRequest = parse_body(raw_body)?;
    let actor_user = actor(state, auth).await?;
    let created = service(state)?
        .create_role(
            &actor_user,
            &UpsertRoleInput {
                code: payload.code,
                name: payload.name,
                description: payload.description,
                is_active: payload.is_active,
                permission_ids: payload.permission_ids,
            },
            Some(request_id),
        )
        .await
        .map_err(map_iam_error)?;
    let body = serde_json::to_value(ApiResponse::new(RoleResponse::from(created)))
        .map_err(|error| AppError::Internal(error.to_string()))?;
    Ok((StatusCode::CREATED, body))
}

#[utoipa::path(get, path = "/api/v1/roles/{id}", tag = "IAM", params(("id" = Uuid, Path)),
    responses((status = 200, description = "Role detail", body = RoleResponse)), security(("bearer_auth" = [])))]
pub async fn get_role_handler(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Result<Json<ApiResponse<RoleResponse>>, AppError> {
    auth.require_permission("roles.read")?;
    let role = service(&state)?.get_role(id).await.map_err(map_iam_error)?;
    Ok(Json(ApiResponse::new(RoleResponse::from(role))))
}

#[utoipa::path(put, path = "/api/v1/roles/{id}", tag = "IAM", params(("id" = Uuid, Path)), request_body = UpsertRoleRequest,
    responses((status = 200, description = "Role updated", body = RoleResponse)), security(("bearer_auth" = [])))]
pub async fn update_role_handler(
    State(state): State<AppState>,
    auth: AuthContext,
    Extension(request_id_ext): Extension<RequestId>,
    Path(id): Path<Uuid>,
    Json(payload): Json<UpsertRoleRequest>,
) -> Result<Json<ApiResponse<RoleResponse>>, AppError> {
    auth.require_permission("roles.update")?;
    let actor_user = actor(&state, &auth).await?;
    let updated = service(&state)?
        .update_role(
            &actor_user,
            id,
            &UpsertRoleInput {
                code: payload.code,
                name: payload.name,
                description: payload.description,
                is_active: payload.is_active,
                permission_ids: payload.permission_ids,
            },
            Some(&request_id_ext.0),
        )
        .await
        .map_err(map_iam_error)?;
    Ok(Json(ApiResponse::new(RoleResponse::from(updated))))
}

#[utoipa::path(delete, path = "/api/v1/roles/{id}", tag = "IAM", params(("id" = Uuid, Path)),
    responses((status = 200, description = "Role deactivated")), security(("bearer_auth" = [])))]
pub async fn delete_role_handler(
    State(state): State<AppState>,
    auth: AuthContext,
    Extension(request_id_ext): Extension<RequestId>,
    Path(id): Path<Uuid>,
) -> Result<Json<ApiResponse<serde_json::Value>>, AppError> {
    auth.require_permission("roles.delete")?;
    let actor_user = actor(&state, &auth).await?;
    service(&state)?
        .delete_role(&actor_user, id, Some(&request_id_ext.0))
        .await
        .map_err(map_iam_error)?;
    Ok(Json(ApiResponse::new(json!({ "deleted": true, "id": id }))))
}

#[utoipa::path(get, path = "/api/v1/permissions", tag = "IAM",
    responses((status = 200, description = "Permission list", body = Vec<PermissionResponse>)), security(("bearer_auth" = [])))]
pub async fn list_permissions_handler(
    State(state): State<AppState>,
    auth: AuthContext,
) -> Result<Json<ApiResponse<Vec<PermissionResponse>>>, AppError> {
    auth.require_permission("permissions.read")?;
    let permissions = service(&state)?
        .list_permissions()
        .await
        .map_err(map_iam_error)?;
    Ok(Json(ApiResponse::new(
        permissions
            .into_iter()
            .map(PermissionResponse::from)
            .collect(),
    )))
}

// ---------------------------------------------------------------------------
// Approval matrix handlers
// ---------------------------------------------------------------------------

#[utoipa::path(get, path = "/api/v1/approval-matrices", tag = "IAM",
    responses((status = 200, description = "Approval matrix list", body = Vec<ApprovalMatrixResponse>)), security(("bearer_auth" = [])))]
pub async fn list_approval_matrices_handler(
    State(state): State<AppState>,
    auth: AuthContext,
) -> Result<Json<ApiResponse<Vec<ApprovalMatrixResponse>>>, AppError> {
    auth.require_permission("approval_matrices.read")?;
    let matrices = service(&state)?
        .list_approval_matrices()
        .await
        .map_err(map_iam_error)?;
    Ok(Json(ApiResponse::new(
        matrices
            .into_iter()
            .map(ApprovalMatrixResponse::from)
            .collect(),
    )))
}

#[utoipa::path(post, path = "/api/v1/approval-matrices", tag = "IAM", request_body = UpsertApprovalMatrixRequest,
    responses((status = 201, description = "Approval matrix created", body = ApprovalMatrixResponse)), security(("bearer_auth" = [])))]
pub async fn create_approval_matrix_handler(
    State(state): State<AppState>,
    auth: AuthContext,
    Extension(request_id_ext): Extension<RequestId>,
    headers: HeaderMap,
    raw_body: Bytes,
) -> Result<Response, AppError> {
    auth.require_permission("approval_matrices.create")?;
    let record_id = match begin_idempotency(
        &state,
        &auth,
        &headers,
        "approval_matrices.create",
        &raw_body,
    )
    .await?
    {
        IdempotencyStart::Proceed(id) => id,
        IdempotencyStart::Replay(status, body) => return Ok((status, Json(body)).into_response()),
    };
    let result = create_approval_matrix_inner(&state, &auth, &request_id_ext.0, &raw_body).await;
    match result {
        Ok((status, body)) => {
            complete_idempotency(&state, record_id, status, &body).await;
            Ok((status, Json(body)).into_response())
        }
        Err(error) => {
            fail_idempotency(&state, record_id).await;
            Err(error)
        }
    }
}

async fn create_approval_matrix_inner(
    state: &AppState,
    auth: &AuthContext,
    request_id: &str,
    raw_body: &[u8],
) -> Result<(StatusCode, Value), AppError> {
    let payload: UpsertApprovalMatrixRequest = parse_body(raw_body)?;
    let actor_user = actor(state, auth).await?;
    let created = service(state)?
        .create_approval_matrix(
            &actor_user,
            &UpsertApprovalMatrixInput {
                document_type: payload.document_type,
                maker_role_codes: payload.maker_role_codes,
                checker_role_codes: payload.checker_role_codes,
                requires_apj: payload.requires_apj,
                requires_mfa: payload.requires_mfa,
                description: payload.description,
                is_active: payload.is_active,
            },
            Some(request_id),
        )
        .await
        .map_err(map_iam_error)?;
    let body = serde_json::to_value(ApiResponse::new(ApprovalMatrixResponse::from(created)))
        .map_err(|error| AppError::Internal(error.to_string()))?;
    Ok((StatusCode::CREATED, body))
}

#[utoipa::path(get, path = "/api/v1/approval-matrices/{id}", tag = "IAM", params(("id" = Uuid, Path)),
    responses((status = 200, description = "Approval matrix detail", body = ApprovalMatrixResponse)), security(("bearer_auth" = [])))]
pub async fn get_approval_matrix_handler(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Result<Json<ApiResponse<ApprovalMatrixResponse>>, AppError> {
    auth.require_permission("approval_matrices.read")?;
    let matrix = service(&state)?
        .get_approval_matrix(id)
        .await
        .map_err(map_iam_error)?;
    Ok(Json(ApiResponse::new(ApprovalMatrixResponse::from(matrix))))
}

#[utoipa::path(put, path = "/api/v1/approval-matrices/{id}", tag = "IAM", params(("id" = Uuid, Path)), request_body = UpsertApprovalMatrixRequest,
    responses((status = 200, description = "Approval matrix updated", body = ApprovalMatrixResponse)), security(("bearer_auth" = [])))]
pub async fn update_approval_matrix_handler(
    State(state): State<AppState>,
    auth: AuthContext,
    Extension(request_id_ext): Extension<RequestId>,
    Path(id): Path<Uuid>,
    Json(payload): Json<UpsertApprovalMatrixRequest>,
) -> Result<Json<ApiResponse<ApprovalMatrixResponse>>, AppError> {
    auth.require_permission("approval_matrices.update")?;
    let actor_user = actor(&state, &auth).await?;
    let updated = service(&state)?
        .update_approval_matrix(
            &actor_user,
            id,
            &UpsertApprovalMatrixInput {
                document_type: payload.document_type,
                maker_role_codes: payload.maker_role_codes,
                checker_role_codes: payload.checker_role_codes,
                requires_apj: payload.requires_apj,
                requires_mfa: payload.requires_mfa,
                description: payload.description,
                is_active: payload.is_active,
            },
            Some(&request_id_ext.0),
        )
        .await
        .map_err(map_iam_error)?;
    Ok(Json(ApiResponse::new(ApprovalMatrixResponse::from(
        updated,
    ))))
}

#[utoipa::path(delete, path = "/api/v1/approval-matrices/{id}", tag = "IAM", params(("id" = Uuid, Path)),
    responses((status = 200, description = "Approval matrix deactivated")), security(("bearer_auth" = [])))]
pub async fn delete_approval_matrix_handler(
    State(state): State<AppState>,
    auth: AuthContext,
    Extension(request_id_ext): Extension<RequestId>,
    Path(id): Path<Uuid>,
) -> Result<Json<ApiResponse<serde_json::Value>>, AppError> {
    auth.require_permission("approval_matrices.delete")?;
    let actor_user = actor(&state, &auth).await?;
    service(&state)?
        .delete_approval_matrix(&actor_user, id, Some(&request_id_ext.0))
        .await
        .map_err(map_iam_error)?;
    Ok(Json(ApiResponse::new(json!({ "deleted": true, "id": id }))))
}

/// Maker-checker evaluation endpoint used by future document modules and by
/// the S0.3 proof that a maker can never approve their own document.
#[utoipa::path(post, path = "/api/v1/approvals/check", tag = "IAM", request_body = ApprovalCheckRequest,
    responses((status = 200, description = "Maker-checker decision", body = ApprovalCheckResponse)), security(("bearer_auth" = [])))]
pub async fn approval_check_handler(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(payload): Json<ApprovalCheckRequest>,
) -> Result<Json<ApiResponse<ApprovalCheckResponse>>, AppError> {
    auth.require_permission("approval.approve")?;
    let checker = actor(&state, &auth).await?;
    let decision = service(&state)?
        .check_approval(
            &payload.document_type,
            payload.maker_user_id,
            &checker,
            auth.mfa_verified,
        )
        .await
        .map_err(map_iam_error)?;
    Ok(Json(ApiResponse::new(ApprovalCheckResponse {
        allowed: decision.allowed,
        reason: decision.reason,
        document_type: payload.document_type,
    })))
}

// ---------------------------------------------------------------------------
// Audit handlers
// ---------------------------------------------------------------------------

#[utoipa::path(get, path = "/api/v1/audit-logs", tag = "IAM",
    params(("page" = Option<u64>, Query), ("per_page" = Option<u64>, Query)),
    responses((status = 200, description = "Audit log list", body = PaginatedResponse<AuditLogResponse>)), security(("bearer_auth" = [])))]
pub async fn list_audit_logs_handler(
    State(state): State<AppState>,
    auth: AuthContext,
    Query(query): Query<PaginationQuery>,
) -> Result<Json<PaginatedResponse<AuditLogResponse>>, AppError> {
    auth.require_permission("audit_logs.read")?;
    let pagination = PaginationParams::from_query(query.page, query.per_page)?;
    let (entries, total) = service(&state)?
        .list_audit(pagination.page, pagination.per_page)
        .await
        .map_err(map_iam_error)?;
    Ok(Json(PaginatedResponse::new(
        entries
            .into_iter()
            .map(|entry| AuditLogResponse {
                sequence_no: entry.sequence_no,
                request_id: entry.request_id,
                actor_user_id: entry.actor_user_id,
                actor_username: entry.actor_username,
                actor_roles: entry.actor_roles,
                action: entry.action,
                entity_type: entry.entity_type,
                entity_id: entry.entity_id,
                before_value: entry.before_value,
                after_value: entry.after_value,
                reason: entry.reason,
                prev_hash: entry.prev_hash,
                entry_hash: entry.entry_hash,
                created_at: entry.created_at,
            })
            .collect(),
        pagination.page,
        pagination.per_page,
        total,
    )))
}

#[utoipa::path(post, path = "/api/v1/audit-logs/verify-chain", tag = "IAM",
    responses((status = 200, description = "Hash-chain verification result", body = VerifyChainResponse)), security(("bearer_auth" = [])))]
pub async fn verify_chain_handler(
    State(state): State<AppState>,
    auth: AuthContext,
    Extension(request_id_ext): Extension<RequestId>,
) -> Result<Json<ApiResponse<VerifyChainResponse>>, AppError> {
    auth.require_permission("audit_logs.verify")?;
    let actor_user = actor(&state, &auth).await?;
    let verification = service(&state)?
        .verify_audit_chain(&actor_user, Some(&request_id_ext.0))
        .await
        .map_err(map_iam_error)?;
    Ok(Json(ApiResponse::new(VerifyChainResponse {
        valid: verification.valid,
        checked_entries: verification.checked_entries,
        first_invalid_sequence: verification.first_invalid_sequence,
    })))
}

/// Builds the IAM sub-router mounted under `/api/v1`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/auth/login", post(login_handler))
        .route("/auth/mfa/verify", post(mfa_verify_handler))
        .route("/auth/mfa/setup", post(mfa_setup_handler))
        .route("/auth/mfa/enable", post(mfa_enable_handler))
        .route("/auth/refresh", post(refresh_handler))
        .route("/auth/logout", post(logout_handler))
        .route("/auth/me", get(me_handler))
        .route("/users", get(list_users_handler).post(create_user_handler))
        .route(
            "/users/{id}",
            get(get_user_handler)
                .put(update_user_handler)
                .delete(delete_user_handler),
        )
        .route("/roles", get(list_roles_handler).post(create_role_handler))
        .route(
            "/roles/{id}",
            get(get_role_handler)
                .put(update_role_handler)
                .delete(delete_role_handler),
        )
        .route("/permissions", get(list_permissions_handler))
        .route(
            "/approval-matrices",
            get(list_approval_matrices_handler).post(create_approval_matrix_handler),
        )
        .route(
            "/approval-matrices/{id}",
            get(get_approval_matrix_handler)
                .put(update_approval_matrix_handler)
                .delete(delete_approval_matrix_handler),
        )
        .route("/approvals/check", post(approval_check_handler))
        .route("/audit-logs", get(list_audit_logs_handler))
        .route("/audit-logs/verify-chain", post(verify_chain_handler))
}
