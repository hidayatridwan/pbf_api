//! Application layer of the IAM module (Section 6.4 A).
//!
//! Use cases orchestrate domain rules through ports defined here. This layer
//! depends on the domain only; infrastructure adapters (SQLx, Argon2, JWT)
//! implement the ports from the outside. No Axum or SQLx types appear here.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use serde_json::Value;
use uuid::Uuid;

use crate::config::AuthConfig;

use super::domain::{
    AccessTokenClaims, ApprovalMatrixRecord, AuditCheckpointRecord, AuditEntryRecord,
    MakerCheckerDecision, PermissionRecord, RefreshTokenRecord, RoleRecord, UserAggregate,
    evaluate_maker_checker, is_protected_role, permission_granted, role_may_be_granted, sha256_hex,
    validate_password, verify_totp, verify_totp_step,
};
use super::rate_limit::AuthRateLimiter;

/// Boxed future alias for async port methods on dynamic trait objects.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Failures reported by IAM ports and use cases.
#[derive(Debug, Clone, PartialEq)]
pub enum IamError {
    InvalidCredentials,
    UserInactive,
    NotFound(String),
    Duplicate(String),
    Validation(String),
    Forbidden(String),
    MfaInvalid,
    TokenInvalid,
    TokenReuseDetected,
    RateLimited(u64),
    Conflict(String),
    Database(String),
    Internal(String),
}

impl IamError {
    pub fn database(error: impl std::fmt::Display) -> Self {
        Self::Database(error.to_string())
    }
}

/// One audit entry to append to the hash chain.
///
/// Actor data is snapshotted so the event can cross the repository port and
/// be written in the same database transaction as the business mutation.
#[derive(Debug, Clone)]
pub struct AuditEvent {
    pub request_id: Option<String>,
    pub actor_user_id: Option<Uuid>,
    pub actor_username: Option<String>,
    pub actor_roles: Vec<String>,
    pub action: String,
    pub entity_type: Option<String>,
    pub entity_id: Option<String>,
    pub branch_id: Option<Uuid>,
    pub before_value: Option<Value>,
    pub after_value: Option<Value>,
    pub reason: Option<String>,
}

impl AuditEvent {
    pub fn new(actor: Option<&UserAggregate>, action: &str, request_id: Option<&str>) -> Self {
        let (actor_user_id, actor_username, actor_roles) = match actor {
            Some(user) => (
                Some(user.id),
                Some(user.username.clone()),
                user.roles.clone(),
            ),
            None => (None, None, Vec::new()),
        };
        Self {
            request_id: request_id.map(str::to_string),
            actor_user_id,
            actor_username,
            actor_roles,
            action: action.to_string(),
            entity_type: None,
            entity_id: None,
            branch_id: None,
            before_value: None,
            after_value: None,
            reason: None,
        }
    }

    pub fn entity(mut self, entity_type: &str, entity_id: impl Into<String>) -> Self {
        self.entity_type = Some(entity_type.to_string());
        self.entity_id = Some(entity_id.into());
        self
    }

    pub fn branch(mut self, branch_id: Option<Uuid>) -> Self {
        self.branch_id = branch_id;
        self
    }

    pub fn before(mut self, value: Value) -> Self {
        self.before_value = Some(value);
        self
    }

    pub fn after(mut self, value: Value) -> Self {
        self.after_value = Some(value);
        self
    }

    pub fn reason(mut self, reason: impl Into<String>) -> Self {
        self.reason = Some(reason.into());
        self
    }
}

/// Input for creating a user.
#[derive(Debug, Clone)]
pub struct CreateUserInput {
    pub username: String,
    pub email: String,
    pub password: String,
    pub full_name: String,
    pub role_ids: Vec<Uuid>,
    pub branch_scopes: Vec<Uuid>,
    pub warehouse_scopes: Vec<Uuid>,
}

/// Input for updating a user. `None` leaves the field unchanged.
#[derive(Debug, Clone, Default)]
pub struct UpdateUserInput {
    pub email: Option<String>,
    pub full_name: Option<String>,
    pub is_active: Option<bool>,
    pub password: Option<String>,
    pub role_ids: Option<Vec<Uuid>>,
    pub branch_scopes: Option<Vec<Uuid>>,
    pub warehouse_scopes: Option<Vec<Uuid>>,
}

/// Input for creating or updating a role.
#[derive(Debug, Clone)]
pub struct UpsertRoleInput {
    pub code: String,
    pub name: String,
    pub description: Option<String>,
    pub is_active: bool,
    pub permission_ids: Vec<Uuid>,
}

/// Input for creating or updating an approval matrix.
#[derive(Debug, Clone)]
pub struct UpsertApprovalMatrixInput {
    pub document_type: String,
    pub maker_role_codes: Vec<String>,
    pub checker_role_codes: Vec<String>,
    pub requires_apj: bool,
    pub requires_mfa: bool,
    pub description: Option<String>,
    pub is_active: bool,
}

/// MFA record as stored for a user.
#[derive(Debug, Clone, PartialEq)]
pub struct MfaRecord {
    pub user_id: Uuid,
    pub secret: String,
    pub is_enabled: bool,
}

/// Stored idempotency record.
#[derive(Debug, Clone, PartialEq)]
pub struct IdempotencyRecord {
    pub id: Uuid,
    pub payload_hash: String,
    pub status: String,
    pub response_status: Option<i32>,
    pub response_body: Option<Value>,
}

/// Outcome of starting an idempotent operation.
#[derive(Debug, Clone, PartialEq)]
pub enum IdempotencyBegin {
    Started(Uuid),
    Replay(IdempotencyRecord),
    Conflict,
}

/// Outbound port for password hashing (Argon2id adapter in infrastructure).
pub trait PasswordHasherPort: Send + Sync {
    fn hash_password(&self, password: &str) -> Result<String, IamError>;
    fn verify_password(&self, password: &str, password_hash: &str) -> bool;
}

/// Outbound port for encrypting TOTP secrets at rest.
pub trait MfaSecretCipherPort: Send + Sync {
    fn encrypt(&self, plaintext: &str) -> Result<String, IamError>;
    fn decrypt(&self, ciphertext: &str) -> Result<String, IamError>;
}

/// Minimal session state checked on every authenticated request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionState {
    pub is_active: bool,
    pub session_version: i64,
}

/// Outcome of an atomic refresh-token rotation.
#[derive(Debug, Clone, PartialEq)]
pub enum RefreshRotation {
    Rotated {
        user_id: Uuid,
        family_id: Uuid,
        mfa_verified: bool,
    },
    Reused {
        user_id: Uuid,
        family_id: Uuid,
    },
    Invalid,
}

/// Outbound port for issuing and verifying signed tokens (JWT adapter).
pub trait TokenIssuerPort: Send + Sync {
    fn issue_access(&self, claims: &AccessTokenClaims) -> Result<String, IamError>;
    fn issue_mfa_challenge(&self, claims: &AccessTokenClaims) -> Result<String, IamError>;
    fn verify_access(&self, token: &str) -> Result<AccessTokenClaims, IamError>;
    fn verify_mfa_challenge(&self, token: &str) -> Result<AccessTokenClaims, IamError>;
}

/// Outbound persistence port for IAM aggregates.
pub trait IamRepositoryPort: Send + Sync {
    fn find_user_by_username(
        &self,
        username: &str,
    ) -> BoxFuture<'_, Result<Option<UserAggregate>, IamError>>;
    fn find_user_by_id(&self, id: Uuid) -> BoxFuture<'_, Result<Option<UserAggregate>, IamError>>;
    fn create_user(
        &self,
        id: Uuid,
        input: &CreateUserInput,
        password_hash: &str,
        created_by: Option<Uuid>,
        audit: AuditEvent,
    ) -> BoxFuture<'_, Result<UserAggregate, IamError>>;
    fn list_users(
        &self,
        page: u64,
        per_page: u64,
        branch_filter: Option<Vec<Uuid>>,
        warehouse_filter: Option<Vec<Uuid>>,
    ) -> BoxFuture<'_, Result<(Vec<UserAggregate>, u64), IamError>>;
    fn update_user(
        &self,
        id: Uuid,
        input: &UpdateUserInput,
        password_hash: Option<String>,
        audit: AuditEvent,
    ) -> BoxFuture<'_, Result<UserAggregate, IamError>>;
    fn soft_delete_user(&self, id: Uuid, audit: AuditEvent) -> BoxFuture<'_, Result<(), IamError>>;
    fn touch_last_login(&self, id: Uuid) -> BoxFuture<'_, Result<(), IamError>>;
    fn session_state(&self, id: Uuid) -> BoxFuture<'_, Result<Option<SessionState>, IamError>>;

    fn list_roles(&self) -> BoxFuture<'_, Result<Vec<RoleRecord>, IamError>>;
    fn find_role_by_id(&self, id: Uuid) -> BoxFuture<'_, Result<Option<RoleRecord>, IamError>>;
    fn find_role_by_code(&self, code: &str) -> BoxFuture<'_, Result<Option<RoleRecord>, IamError>>;
    fn create_role(
        &self,
        id: Uuid,
        input: &UpsertRoleInput,
        audit: AuditEvent,
    ) -> BoxFuture<'_, Result<RoleRecord, IamError>>;
    fn update_role(
        &self,
        id: Uuid,
        input: &UpsertRoleInput,
        audit: AuditEvent,
    ) -> BoxFuture<'_, Result<RoleRecord, IamError>>;
    fn soft_delete_role(&self, id: Uuid, audit: AuditEvent) -> BoxFuture<'_, Result<(), IamError>>;
    fn list_permissions(&self) -> BoxFuture<'_, Result<Vec<PermissionRecord>, IamError>>;

    fn list_approval_matrices(&self) -> BoxFuture<'_, Result<Vec<ApprovalMatrixRecord>, IamError>>;
    fn find_approval_matrix_by_id(
        &self,
        id: Uuid,
    ) -> BoxFuture<'_, Result<Option<ApprovalMatrixRecord>, IamError>>;
    fn find_approval_matrix_by_document_type(
        &self,
        document_type: &str,
    ) -> BoxFuture<'_, Result<Option<ApprovalMatrixRecord>, IamError>>;
    fn create_approval_matrix(
        &self,
        id: Uuid,
        input: &UpsertApprovalMatrixInput,
        created_by: Option<Uuid>,
        audit: AuditEvent,
    ) -> BoxFuture<'_, Result<ApprovalMatrixRecord, IamError>>;
    fn update_approval_matrix(
        &self,
        id: Uuid,
        input: &UpsertApprovalMatrixInput,
        audit: AuditEvent,
    ) -> BoxFuture<'_, Result<ApprovalMatrixRecord, IamError>>;
    fn soft_delete_approval_matrix(
        &self,
        id: Uuid,
        audit: AuditEvent,
    ) -> BoxFuture<'_, Result<(), IamError>>;

    fn store_refresh_token(
        &self,
        user_id: Uuid,
        family_id: Uuid,
        token_hash: &str,
        expires_at: DateTime<Utc>,
        mfa_verified: bool,
    ) -> BoxFuture<'_, Result<Uuid, IamError>>;
    fn find_refresh_token_by_hash(
        &self,
        token_hash: &str,
    ) -> BoxFuture<'_, Result<Option<RefreshTokenRecord>, IamError>>;
    fn rotate_refresh_token(
        &self,
        old_token_hash: &str,
        new_token_hash: &str,
        new_expires_at: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<RefreshRotation, IamError>>;
    fn revoke_refresh_family(&self, family_id: Uuid) -> BoxFuture<'_, Result<(), IamError>>;

    fn get_mfa(&self, user_id: Uuid) -> BoxFuture<'_, Result<Option<MfaRecord>, IamError>>;
    fn upsert_mfa(
        &self,
        user_id: Uuid,
        secret: &str,
        is_enabled: bool,
        audit: AuditEvent,
    ) -> BoxFuture<'_, Result<(), IamError>>;
    fn delete_mfa(&self, user_id: Uuid, audit: AuditEvent) -> BoxFuture<'_, Result<(), IamError>>;
    fn create_mfa_challenge(
        &self,
        jti: Uuid,
        user_id: Uuid,
        expires_at: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<(), IamError>>;
    fn consume_mfa_challenge(
        &self,
        jti: Uuid,
        user_id: Uuid,
    ) -> BoxFuture<'_, Result<bool, IamError>>;
    fn consume_totp_step(&self, user_id: Uuid, step: i64) -> BoxFuture<'_, Result<bool, IamError>>;

    fn append_audit(&self, event: AuditEvent) -> BoxFuture<'_, Result<AuditEntryRecord, IamError>>;
    fn list_audit(
        &self,
        page: u64,
        per_page: u64,
        branch_filter: Option<Vec<Uuid>>,
        own_user_id: Uuid,
    ) -> BoxFuture<'_, Result<(Vec<AuditEntryRecord>, u64), IamError>>;
    fn list_audit_chain(&self) -> BoxFuture<'_, Result<Vec<AuditEntryRecord>, IamError>>;
    fn latest_audit_checkpoint(
        &self,
    ) -> BoxFuture<'_, Result<Option<AuditCheckpointRecord>, IamError>>;
    fn create_audit_checkpoint(
        &self,
        from_sequence: i64,
        to_sequence: i64,
        checkpoint_hash: &str,
        entry_count: i64,
        signature: &str,
        created_by: Option<Uuid>,
    ) -> BoxFuture<'_, Result<(), IamError>>;

    fn begin_idempotency(
        &self,
        user_id: Uuid,
        operation: &str,
        key: &str,
        payload_hash: &str,
    ) -> BoxFuture<'_, Result<IdempotencyBegin, IamError>>;
    fn complete_idempotency(
        &self,
        id: Uuid,
        response_status: i32,
        response_body: Value,
    ) -> BoxFuture<'_, Result<(), IamError>>;
    /// Marks a reserved idempotency key as failed so a corrected retry with a
    /// new key is possible instead of leaving the key stuck in progress.
    fn abort_idempotency(&self, id: Uuid) -> BoxFuture<'_, Result<(), IamError>>;
}

/// A freshly issued access/refresh token pair.
#[derive(Debug, Clone)]
pub struct TokenPair {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: i64,
    pub user: UserAggregate,
}

/// Result of a login attempt.
#[derive(Debug, Clone)]
pub enum LoginOutcome {
    Authenticated(TokenPair),
    MfaRequired {
        mfa_token: String,
        user: UserAggregate,
    },
}

/// Result of chain verification.
#[derive(Debug, Clone, PartialEq)]
pub struct ChainVerification {
    pub valid: bool,
    pub checked_entries: u64,
    pub first_invalid_sequence: Option<i64>,
}

/// Generates a raw refresh token. Only its hash is persisted.
fn generate_refresh_token() -> String {
    format!("rt_{}", Uuid::new_v4().simple()) + &Uuid::new_v4().simple().to_string()
}

fn validate_role_input(input: &UpsertRoleInput) -> Result<(), IamError> {
    if input.code.trim().is_empty() || input.name.trim().is_empty() {
        return Err(IamError::Validation(
            "role code and name are required".to_string(),
        ));
    }
    if !input
        .code
        .chars()
        .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
    {
        return Err(IamError::Validation(
            "role code must use lowercase letters, digits, or underscores".to_string(),
        ));
    }
    Ok(())
}

fn validate_approval_matrix_input(input: &UpsertApprovalMatrixInput) -> Result<(), IamError> {
    if input.document_type.trim().is_empty() {
        return Err(IamError::Validation(
            "document_type is required".to_string(),
        ));
    }
    if input.checker_role_codes.is_empty() {
        return Err(IamError::Validation(
            "at least one checker role is required".to_string(),
        ));
    }
    if input.requires_apj && !input.checker_role_codes.iter().any(|role| role == "apj") {
        return Err(IamError::Validation(
            "requires_apj needs apj in checker_role_codes".to_string(),
        ));
    }
    Ok(())
}

fn is_super_admin(actor: &UserAggregate) -> bool {
    actor.roles.iter().any(|role| role == "super_admin")
}

fn require_permission(actor: &UserAggregate, permission: &str) -> Result<(), IamError> {
    if is_super_admin(actor) || permission_granted(&actor.permissions, permission) {
        Ok(())
    } else {
        Err(IamError::Forbidden(
            "actor lacks the required permission".to_string(),
        ))
    }
}

fn ensure_scope_subset(
    actor: &UserAggregate,
    branch_scopes: &[Uuid],
    warehouse_scopes: &[Uuid],
) -> Result<(), IamError> {
    if is_super_admin(actor) {
        return Ok(());
    }
    if branch_scopes
        .iter()
        .any(|branch| !actor.branch_scopes.contains(branch))
    {
        return Err(IamError::Forbidden(
            "branch scope is outside the actor's scope".to_string(),
        ));
    }
    if warehouse_scopes
        .iter()
        .any(|warehouse| !actor.warehouse_scopes.contains(warehouse))
    {
        return Err(IamError::Forbidden(
            "warehouse scope is outside the actor's scope".to_string(),
        ));
    }
    Ok(())
}

fn ensure_target_within_actor(
    actor: &UserAggregate,
    target: &UserAggregate,
) -> Result<(), IamError> {
    if is_super_admin(actor) {
        return Ok(());
    }
    if target
        .branch_scopes
        .iter()
        .any(|branch| !actor.branch_scopes.contains(branch))
        || target
            .warehouse_scopes
            .iter()
            .any(|warehouse| !actor.warehouse_scopes.contains(warehouse))
    {
        return Err(IamError::Forbidden(
            "target user is outside the actor's scope".to_string(),
        ));
    }
    Ok(())
}

fn authorize_role_grant(
    actor: &UserAggregate,
    target_roles: Option<&[String]>,
    new_roles: &[String],
) -> Result<(), IamError> {
    if is_super_admin(actor) {
        return Ok(());
    }
    if target_roles.is_some_and(|roles| roles.iter().any(|role| is_protected_role(role))) {
        return Err(IamError::Forbidden(
            "only a super admin may manage this role assignment".to_string(),
        ));
    }
    if new_roles
        .iter()
        .any(|role| !role_may_be_granted(&actor.roles, role))
    {
        return Err(IamError::Forbidden(
            "actor is not allowed to grant one of the requested roles".to_string(),
        ));
    }
    Ok(())
}

fn user_snapshot(user: &UserAggregate) -> Value {
    serde_json::json!({
        "username": user.username,
        "email": user.email,
        "full_name": user.full_name,
        "is_active": user.is_active,
        "roles": user.roles,
        "branch_scopes": user.branch_scopes,
        "warehouse_scopes": user.warehouse_scopes,
    })
}

fn role_snapshot(role: &RoleRecord) -> Value {
    serde_json::json!({
        "code": role.code,
        "name": role.name,
        "is_active": role.is_active,
        "permission_codes": role.permission_codes,
    })
}

fn matrix_snapshot(matrix: &ApprovalMatrixRecord) -> Value {
    serde_json::json!({
        "document_type": matrix.document_type,
        "maker_role_codes": matrix.maker_role_codes,
        "checker_role_codes": matrix.checker_role_codes,
        "requires_apj": matrix.requires_apj,
        "requires_mfa": matrix.requires_mfa,
        "is_active": matrix.is_active,
    })
}

/// IAM use-case service. One instance is shared through `AppState`.
pub struct IamService {
    repository: Arc<dyn IamRepositoryPort>,
    password_hasher: Arc<dyn PasswordHasherPort>,
    token_issuer: Arc<dyn TokenIssuerPort>,
    mfa_cipher: Arc<dyn MfaSecretCipherPort>,
    config: Arc<AuthConfig>,
    auth_rate_limiter: AuthRateLimiter,
}

impl IamService {
    pub fn new(
        repository: Arc<dyn IamRepositoryPort>,
        password_hasher: Arc<dyn PasswordHasherPort>,
        token_issuer: Arc<dyn TokenIssuerPort>,
        mfa_cipher: Arc<dyn MfaSecretCipherPort>,
        config: Arc<AuthConfig>,
    ) -> Self {
        let auth_rate_limiter = AuthRateLimiter::new(
            config.auth_rate_limit_max_attempts as usize,
            std::time::Duration::from_secs(config.auth_rate_limit_window_seconds),
        );
        Self {
            repository,
            password_hasher,
            token_issuer,
            mfa_cipher,
            config,
            auth_rate_limiter,
        }
    }

    /// Applies brute-force protection to an authentication attempt.
    pub fn check_auth_rate_limit(&self, scope: &str, key: &str) -> Result<(), IamError> {
        self.auth_rate_limiter
            .check_and_record(&format!("{scope}:{key}"))
            .map_err(IamError::RateLimited)
    }

    /// Keyed hash of a canonical JSON request body for idempotency.
    pub fn idempotency_payload_hash(&self, raw_body: &[u8]) -> Result<String, IamError> {
        let canonical = match serde_json::from_slice::<Value>(raw_body) {
            Ok(value) => serde_json::to_string(&value)
                .map_err(|error| IamError::Internal(error.to_string()))?,
            Err(_) => String::from_utf8_lossy(raw_body).to_string(),
        };
        Ok(super::domain::hmac_sha256_hex(
            self.config.idempotency_hmac_key.as_bytes(),
            &canonical,
        ))
    }

    fn claims_for(
        &self,
        user: &UserAggregate,
        mfa_verified: bool,
        token_type: &str,
        ttl: i64,
    ) -> AccessTokenClaims {
        let now = Utc::now().timestamp();
        AccessTokenClaims {
            sub: user.id.to_string(),
            username: user.username.clone(),
            roles: user.roles.clone(),
            permissions: user.permissions.clone(),
            branch_scopes: user.branch_scopes.clone(),
            warehouse_scopes: user.warehouse_scopes.clone(),
            mfa_verified,
            session_version: user.session_version,
            token_type: token_type.to_string(),
            iss: self.config.jwt_issuer.clone(),
            aud: self.config.jwt_audience.clone(),
            jti: Uuid::new_v4().to_string(),
            iat: now,
            exp: now + ttl,
        }
    }

    async fn issue_token_pair(
        &self,
        user: &UserAggregate,
        family_id: Uuid,
        mfa_verified: bool,
    ) -> Result<TokenPair, IamError> {
        let access_token = self.token_issuer.issue_access(&self.claims_for(
            user,
            mfa_verified,
            "access",
            self.config.jwt_access_expiry_seconds,
        ))?;
        let raw_refresh = generate_refresh_token();
        let expires_at = Utc::now() + Duration::days(self.config.jwt_refresh_expiry_days);
        self.repository
            .store_refresh_token(
                user.id,
                family_id,
                &sha256_hex(&raw_refresh),
                expires_at,
                mfa_verified,
            )
            .await?;
        Ok(TokenPair {
            access_token,
            refresh_token: raw_refresh,
            expires_in: self.config.jwt_access_expiry_seconds,
            user: user.clone(),
        })
    }

    /// Loads the current session state for middleware token validation.
    pub async fn validate_session(
        &self,
        user_id: Uuid,
        session_version: i64,
    ) -> Result<bool, IamError> {
        Ok(self
            .repository
            .session_state(user_id)
            .await?
            .is_some_and(|state| state.is_active && state.session_version == session_version))
    }

    /// Decrypts an MFA seed, tolerating plaintext rows created by S0.3 so an
    /// upgrade does not lock out existing MFA users. The caller re-encrypts
    /// the seed immediately after successful verification.
    fn decrypt_mfa_secret(&self, stored: &str) -> Result<(String, bool), IamError> {
        match self.mfa_cipher.decrypt(stored) {
            Ok(secret) => Ok((secret, false)),
            Err(error) => {
                if !stored.starts_with("v1:")
                    && super::domain::base32_decode(stored).is_some_and(|bytes| !bytes.is_empty())
                {
                    Ok((stored.to_string(), true))
                } else {
                    Err(error)
                }
            }
        }
    }

    /// Authenticates with username and password (Section 7.1).
    ///
    /// When MFA is enabled for the user, no access token is issued yet: a
    /// short-lived challenge token must be exchanged at MFA verification.
    /// High-risk users without MFA enabled can sign in, but their session is
    /// not MFA-verified, so approval/posting checks keep rejecting them.
    pub async fn login(
        &self,
        username: &str,
        password: &str,
        request_id: Option<&str>,
    ) -> Result<LoginOutcome, IamError> {
        let username = username.trim();
        if username.is_empty() || password.is_empty() {
            return Err(IamError::InvalidCredentials);
        }
        let user = self
            .repository
            .find_user_by_username(username)
            .await?
            .ok_or(IamError::InvalidCredentials)?;
        if !user.is_active {
            return Err(IamError::UserInactive);
        }
        if !self
            .password_hasher
            .verify_password(password, &user.password_hash)
        {
            return Err(IamError::InvalidCredentials);
        }
        let _ = self.repository.touch_last_login(user.id).await;

        if user.mfa_enabled {
            let claims = self.claims_for(&user, false, "mfa_challenge", 300);
            let jti = Uuid::parse_str(&claims.jti)
                .map_err(|_| IamError::Internal("invalid MFA challenge identifier".to_string()))?;
            let expires_at = DateTime::<Utc>::from_timestamp(claims.exp, 0)
                .ok_or_else(|| IamError::Internal("invalid challenge expiry".to_string()))?;
            self.repository
                .create_mfa_challenge(jti, user.id, expires_at)
                .await?;
            let challenge = self.token_issuer.issue_mfa_challenge(&claims)?;
            return Ok(LoginOutcome::MfaRequired {
                mfa_token: challenge,
                user,
            });
        }

        let pair = self.issue_token_pair(&user, Uuid::new_v4(), false).await?;
        let event = AuditEvent::new(Some(&user), "auth.login", request_id)
            .entity("users", user.id.to_string())
            .branch(user.branch_scopes.first().copied());
        let _ = self.repository.append_audit(event).await;
        Ok(LoginOutcome::Authenticated(pair))
    }

    /// Exchanges an MFA challenge token plus a valid TOTP code for a token pair.
    pub async fn verify_mfa(
        &self,
        mfa_token: &str,
        code: &str,
        request_id: Option<&str>,
    ) -> Result<TokenPair, IamError> {
        let claims = self
            .token_issuer
            .verify_mfa_challenge(mfa_token)
            .map_err(|_| IamError::TokenInvalid)?;
        let user_id = claims
            .sub
            .parse::<Uuid>()
            .map_err(|_| IamError::TokenInvalid)?;
        let user = self
            .repository
            .find_user_by_id(user_id)
            .await?
            .ok_or(IamError::TokenInvalid)?;
        if !user.is_active {
            return Err(IamError::UserInactive);
        }
        let mfa = self
            .repository
            .get_mfa(user_id)
            .await?
            .filter(|record| record.is_enabled)
            .ok_or(IamError::MfaInvalid)?;
        let (secret, legacy_secret) = self.decrypt_mfa_secret(&mfa.secret)?;
        let Some(step) = verify_totp_step(&secret, code, Utc::now().timestamp()) else {
            return Err(IamError::MfaInvalid);
        };
        let jti = Uuid::parse_str(&claims.jti).map_err(|_| IamError::TokenInvalid)?;
        if !self.repository.consume_mfa_challenge(jti, user_id).await? {
            return Err(IamError::TokenInvalid);
        }
        if !self.repository.consume_totp_step(user_id, step).await? {
            return Err(IamError::MfaInvalid);
        }
        if legacy_secret {
            let encrypted = self.mfa_cipher.encrypt(&secret)?;
            let event = AuditEvent::new(Some(&user), "auth.mfa_secret_rotated", request_id)
                .entity("users", user_id.to_string())
                .reason("legacy plaintext TOTP seed encrypted under S0.3.1")
                .branch(user.branch_scopes.first().copied());
            self.repository
                .upsert_mfa(user_id, &encrypted, true, event)
                .await?;
        }
        let pair = self.issue_token_pair(&user, Uuid::new_v4(), true).await?;
        let event = AuditEvent::new(Some(&user), "auth.mfa_verify", request_id)
            .entity("users", user.id.to_string())
            .branch(user.branch_scopes.first().copied());
        let _ = self.repository.append_audit(event).await;
        Ok(pair)
    }

    /// Starts MFA enrolment: stores a pending (not yet enabled) TOTP secret.
    pub async fn setup_mfa(
        &self,
        user_id: Uuid,
        request_id: Option<&str>,
    ) -> Result<(String, String), IamError> {
        let user = self
            .repository
            .find_user_by_id(user_id)
            .await?
            .ok_or_else(|| IamError::NotFound("user not found".to_string()))?;
        let mut secret_bytes = [0_u8; 20];
        {
            use rand::RngCore;
            rand::thread_rng().fill_bytes(&mut secret_bytes);
        }
        let secret = super::domain::base32_encode(&secret_bytes);
        let encrypted = self.mfa_cipher.encrypt(&secret)?;
        let event = AuditEvent::new(Some(&user), "auth.mfa_setup", request_id)
            .entity("users", user_id.to_string())
            .after(serde_json::json!({ "mfa_pending": true }))
            .branch(user.branch_scopes.first().copied());
        self.repository
            .upsert_mfa(user_id, &encrypted, false, event)
            .await?;
        let otpauth_uri = format!(
            "otpauth://totp/PBF%20ERP:{}?secret={}&issuer=PBF%20ERP",
            user.username, secret
        );
        Ok((secret, otpauth_uri))
    }

    /// Enables MFA after the user proves possession of the pending secret.
    pub async fn enable_mfa(
        &self,
        user_id: Uuid,
        code: &str,
        request_id: Option<&str>,
    ) -> Result<(), IamError> {
        let mfa = self
            .repository
            .get_mfa(user_id)
            .await?
            .ok_or(IamError::MfaInvalid)?;
        let (secret, _) = self.decrypt_mfa_secret(&mfa.secret)?;
        if !verify_totp(&secret, code, Utc::now().timestamp()) {
            return Err(IamError::MfaInvalid);
        }
        if let Some(user) = self.repository.find_user_by_id(user_id).await? {
            let encrypted = self.mfa_cipher.encrypt(&secret)?;
            let event = AuditEvent::new(Some(&user), "auth.mfa_enabled", request_id)
                .entity("users", user_id.to_string())
                .before(serde_json::json!({ "mfa_enabled": false }))
                .after(serde_json::json!({ "mfa_enabled": true }))
                .branch(user.branch_scopes.first().copied());
            self.repository
                .upsert_mfa(user_id, &encrypted, true, event)
                .await?;
        } else {
            return Err(IamError::NotFound("user not found".to_string()));
        }
        Ok(())
    }

    /// Disables MFA after re-authentication with password and a valid TOTP.
    /// Every existing session is revoked because its MFA claim is no longer
    /// trustworthy.
    pub async fn disable_mfa(
        &self,
        user_id: Uuid,
        password: &str,
        code: &str,
        request_id: Option<&str>,
    ) -> Result<(), IamError> {
        let user = self
            .repository
            .find_user_by_id(user_id)
            .await?
            .ok_or_else(|| IamError::NotFound("user not found".to_string()))?;
        if !self
            .password_hasher
            .verify_password(password, &user.password_hash)
        {
            return Err(IamError::InvalidCredentials);
        }
        let mfa = self
            .repository
            .get_mfa(user_id)
            .await?
            .filter(|record| record.is_enabled)
            .ok_or(IamError::MfaInvalid)?;
        let secret = self.decrypt_mfa_secret(&mfa.secret)?.0;
        if !verify_totp(&secret, code, Utc::now().timestamp()) {
            return Err(IamError::MfaInvalid);
        }
        let event = AuditEvent::new(Some(&user), "auth.mfa_disabled", request_id)
            .entity("users", user_id.to_string())
            .before(serde_json::json!({ "mfa_enabled": true }))
            .after(serde_json::json!({ "mfa_enabled": false }))
            .branch(user.branch_scopes.first().copied());
        self.repository.delete_mfa(user_id, event).await
    }
    pub async fn refresh(
        &self,
        raw_refresh_token: &str,
        request_id: Option<&str>,
    ) -> Result<TokenPair, IamError> {
        let raw = raw_refresh_token.trim();
        if raw.is_empty() {
            return Err(IamError::TokenInvalid);
        }
        let new_raw = generate_refresh_token();
        let new_expires_at = Utc::now() + Duration::days(self.config.jwt_refresh_expiry_days);
        let rotation = self
            .repository
            .rotate_refresh_token(&sha256_hex(raw), &sha256_hex(&new_raw), new_expires_at)
            .await?;
        let (user_id, family_id, mfa_verified) = match rotation {
            RefreshRotation::Rotated {
                user_id,
                family_id,
                mfa_verified,
            } => (user_id, family_id, mfa_verified),
            RefreshRotation::Reused { user_id, family_id } => {
                if let Ok(Some(user)) = self.repository.find_user_by_id(user_id).await {
                    let event =
                        AuditEvent::new(Some(&user), "auth.refresh_reuse_detected", request_id)
                            .entity("refresh_tokens", family_id.to_string())
                            .reason("revoked refresh token presented again; family revoked")
                            .branch(user.branch_scopes.first().copied());
                    let _ = self.repository.append_audit(event).await;
                }
                return Err(IamError::TokenReuseDetected);
            }
            RefreshRotation::Invalid => return Err(IamError::TokenInvalid),
        };
        let user = self
            .repository
            .find_user_by_id(user_id)
            .await?
            .ok_or(IamError::TokenInvalid)?;
        if !user.is_active {
            let _ = self.repository.revoke_refresh_family(family_id).await;
            return Err(IamError::UserInactive);
        }
        let access_token = self.token_issuer.issue_access(&self.claims_for(
            &user,
            mfa_verified,
            "access",
            self.config.jwt_access_expiry_seconds,
        ))?;
        let event = AuditEvent::new(Some(&user), "auth.refresh", request_id)
            .entity("users", user.id.to_string())
            .branch(user.branch_scopes.first().copied());
        let _ = self.repository.append_audit(event).await;
        Ok(TokenPair {
            access_token,
            refresh_token: new_raw,
            expires_in: self.config.jwt_access_expiry_seconds,
            user,
        })
    }

    /// Revokes the presented refresh token (or its whole family when absent).
    pub async fn logout(
        &self,
        user_id: Uuid,
        raw_refresh_token: Option<&str>,
        request_id: Option<&str>,
    ) -> Result<(), IamError> {
        if let Some(raw) = raw_refresh_token
            .map(str::trim)
            .filter(|value| !value.is_empty())
            && let Some(record) = self
                .repository
                .find_refresh_token_by_hash(&sha256_hex(raw))
                .await?
            && record.user_id == user_id
        {
            self.repository
                .revoke_refresh_family(record.family_id)
                .await?;
        }
        if let Ok(Some(user)) = self.repository.find_user_by_id(user_id).await {
            let event = AuditEvent::new(Some(&user), "auth.logout", request_id)
                .entity("users", user.id.to_string())
                .branch(user.branch_scopes.first().copied());
            let _ = self.repository.append_audit(event).await;
        }
        Ok(())
    }

    pub async fn get_user(&self, id: Uuid) -> Result<UserAggregate, IamError> {
        self.repository
            .find_user_by_id(id)
            .await?
            .ok_or_else(|| IamError::NotFound("user not found".to_string()))
    }

    pub async fn get_user_for_actor(
        &self,
        actor: &UserAggregate,
        id: Uuid,
    ) -> Result<UserAggregate, IamError> {
        require_permission(actor, "users.read")?;
        let user = self.get_user(id).await?;
        ensure_target_within_actor(actor, &user)?;
        Ok(user)
    }

    pub async fn list_users_for_actor(
        &self,
        actor: &UserAggregate,
        page: u64,
        per_page: u64,
    ) -> Result<(Vec<UserAggregate>, u64), IamError> {
        require_permission(actor, "users.read")?;
        if is_super_admin(actor) {
            return self.repository.list_users(page, per_page, None, None).await;
        }
        if actor.branch_scopes.is_empty() {
            return Ok((vec![actor.clone()], 1));
        }
        self.repository
            .list_users(
                page,
                per_page,
                Some(actor.branch_scopes.clone()),
                Some(actor.warehouse_scopes.clone()),
            )
            .await
    }

    pub async fn list_roles(&self) -> Result<Vec<RoleRecord>, IamError> {
        self.repository.list_roles().await
    }

    pub async fn get_role(&self, id: Uuid) -> Result<RoleRecord, IamError> {
        self.repository
            .find_role_by_id(id)
            .await?
            .ok_or_else(|| IamError::NotFound("role not found".to_string()))
    }

    pub async fn find_role_by_id(&self, id: Uuid) -> Result<Option<RoleRecord>, IamError> {
        self.repository.find_role_by_id(id).await
    }

    pub async fn list_permissions(&self) -> Result<Vec<PermissionRecord>, IamError> {
        self.repository.list_permissions().await
    }

    pub async fn list_approval_matrices(&self) -> Result<Vec<ApprovalMatrixRecord>, IamError> {
        self.repository.list_approval_matrices().await
    }

    pub async fn get_approval_matrix(&self, id: Uuid) -> Result<ApprovalMatrixRecord, IamError> {
        self.repository
            .find_approval_matrix_by_id(id)
            .await?
            .ok_or_else(|| IamError::NotFound("approval matrix not found".to_string()))
    }

    pub async fn list_audit(
        &self,
        actor: &UserAggregate,
        page: u64,
        per_page: u64,
    ) -> Result<(Vec<AuditEntryRecord>, u64), IamError> {
        require_permission(actor, "audit_logs.read")?;
        let branch_filter = if is_super_admin(actor) {
            None
        } else {
            Some(actor.branch_scopes.clone())
        };
        self.repository
            .list_audit(page, per_page, branch_filter, actor.id)
            .await
    }

    pub async fn begin_idempotency(
        &self,
        user_id: Uuid,
        operation: &str,
        key: &str,
        payload_hash: &str,
    ) -> Result<IdempotencyBegin, IamError> {
        self.repository
            .begin_idempotency(user_id, operation, key, payload_hash)
            .await
    }

    pub async fn complete_idempotency(
        &self,
        id: Uuid,
        response_status: i32,
        response_body: Value,
    ) -> Result<(), IamError> {
        self.repository
            .complete_idempotency(id, response_status, response_body)
            .await
    }

    pub async fn abort_idempotency(&self, id: Uuid) -> Result<(), IamError> {
        self.repository.abort_idempotency(id).await
    }

    async fn role_codes_for_ids(&self, role_ids: &[Uuid]) -> Result<Vec<String>, IamError> {
        let mut codes = Vec::with_capacity(role_ids.len());
        for role_id in role_ids {
            let role = self
                .repository
                .find_role_by_id(*role_id)
                .await?
                .ok_or_else(|| IamError::Validation("role not found".to_string()))?;
            if !role.is_active {
                return Err(IamError::Validation(
                    "inactive roles cannot be assigned".to_string(),
                ));
            }
            codes.push(role.code);
        }
        Ok(codes)
    }

    pub async fn create_user(
        &self,
        actor: &UserAggregate,
        input: &CreateUserInput,
        request_id: Option<&str>,
    ) -> Result<UserAggregate, IamError> {
        require_permission(actor, "users.create")?;
        validate_password(&input.password).map_err(IamError::Validation)?;
        if input.username.trim().is_empty() || input.email.trim().is_empty() {
            return Err(IamError::Validation(
                "username and email are required".to_string(),
            ));
        }
        ensure_scope_subset(actor, &input.branch_scopes, &input.warehouse_scopes)?;
        let role_codes = self.role_codes_for_ids(&input.role_ids).await?;
        authorize_role_grant(actor, None, &role_codes)?;
        let password_hash = self.password_hasher.hash_password(&input.password)?;
        let user_id = Uuid::new_v4();
        let event = AuditEvent::new(Some(actor), "users.create", request_id)
            .entity("users", user_id.to_string())
            .after(serde_json::json!({
                "username": input.username.trim(),
                "email": input.email.trim(),
                "full_name": input.full_name.trim(),
                "roles": role_codes,
                "branch_scopes": input.branch_scopes,
                "warehouse_scopes": input.warehouse_scopes,
            }))
            .branch(input.branch_scopes.first().copied());
        let mut repository_input = input.clone();
        repository_input.password.clear();
        self.repository
            .create_user(
                user_id,
                &repository_input,
                &password_hash,
                Some(actor.id),
                event,
            )
            .await
    }

    /// Updates a user profile, credentials, and bindings, then audits the
    /// change in the same database transaction. Password policy and hashing
    /// stay out of the transport layer.
    pub async fn update_user(
        &self,
        actor: &UserAggregate,
        id: Uuid,
        input: &UpdateUserInput,
        request_id: Option<&str>,
    ) -> Result<UserAggregate, IamError> {
        require_permission(actor, "users.update")?;
        let existing = self
            .repository
            .find_user_by_id(id)
            .await?
            .ok_or_else(|| IamError::NotFound("user not found".to_string()))?;
        ensure_target_within_actor(actor, &existing)?;
        let branch_scopes = input
            .branch_scopes
            .clone()
            .unwrap_or_else(|| existing.branch_scopes.clone());
        let warehouse_scopes = input
            .warehouse_scopes
            .clone()
            .unwrap_or_else(|| existing.warehouse_scopes.clone());
        ensure_scope_subset(actor, &branch_scopes, &warehouse_scopes)?;
        let role_codes = match &input.role_ids {
            Some(role_ids) => self.role_codes_for_ids(role_ids).await?,
            None => existing.roles.clone(),
        };
        authorize_role_grant(actor, Some(&existing.roles), &role_codes)?;
        let password_hash = match &input.password {
            Some(password) => {
                validate_password(password).map_err(IamError::Validation)?;
                Some(self.password_hasher.hash_password(password)?)
            }
            None => None,
        };
        let before = user_snapshot(&existing);
        let after = serde_json::json!({
            "username": existing.username,
            "email": input.email.clone().unwrap_or_else(|| existing.email.clone()),
            "full_name": input.full_name.clone().unwrap_or_else(|| existing.full_name.clone()),
            "is_active": input.is_active.unwrap_or(existing.is_active),
            "roles": role_codes,
            "branch_scopes": branch_scopes,
            "warehouse_scopes": warehouse_scopes,
            "password_changed": input.password.is_some(),
        });
        let event = AuditEvent::new(Some(actor), "users.update", request_id)
            .entity("users", id.to_string())
            .branch(branch_scopes.first().copied())
            .before(before)
            .after(after);
        let mut repository_input = input.clone();
        repository_input.password = None;
        self.repository
            .update_user(id, &repository_input, password_hash, event)
            .await
    }

    /// Deactivates a user, revokes sessions, and writes the audit entry in the
    /// same transaction.
    pub async fn delete_user(
        &self,
        actor: &UserAggregate,
        id: Uuid,
        request_id: Option<&str>,
    ) -> Result<(), IamError> {
        require_permission(actor, "users.delete")?;
        let existing = self
            .repository
            .find_user_by_id(id)
            .await?
            .ok_or_else(|| IamError::NotFound("user not found".to_string()))?;
        ensure_target_within_actor(actor, &existing)?;
        authorize_role_grant(actor, Some(&existing.roles), &[])?;
        let event = AuditEvent::new(Some(actor), "users.delete", request_id)
            .entity("users", id.to_string())
            .branch(existing.branch_scopes.first().copied())
            .before(user_snapshot(&existing))
            .after(serde_json::json!({ "is_active": false }));
        self.repository.soft_delete_user(id, event).await
    }

    pub async fn create_role(
        &self,
        actor: &UserAggregate,
        input: &UpsertRoleInput,
        request_id: Option<&str>,
    ) -> Result<RoleRecord, IamError> {
        require_permission(actor, "roles.create")?;
        validate_role_input(input)?;
        let role_id = Uuid::new_v4();
        let event = AuditEvent::new(Some(actor), "roles.create", request_id)
            .entity("roles", role_id.to_string())
            .after(serde_json::json!({
                "code": input.code.trim(),
                "name": input.name.trim(),
                "is_active": input.is_active,
                "permission_ids": input.permission_ids,
            }));
        self.repository.create_role(role_id, input, event).await
    }

    pub async fn update_role(
        &self,
        actor: &UserAggregate,
        id: Uuid,
        input: &UpsertRoleInput,
        request_id: Option<&str>,
    ) -> Result<RoleRecord, IamError> {
        require_permission(actor, "roles.update")?;
        validate_role_input(input)?;
        let existing = self
            .repository
            .find_role_by_id(id)
            .await?
            .ok_or_else(|| IamError::NotFound("role not found".to_string()))?;
        if existing.is_system && (!input.is_active || input.code.trim() != existing.code) {
            return Err(IamError::Forbidden(
                "system roles cannot be renamed or deactivated".to_string(),
            ));
        }
        let event = AuditEvent::new(Some(actor), "roles.update", request_id)
            .entity("roles", id.to_string())
            .before(role_snapshot(&existing))
            .after(serde_json::json!({
                "code": input.code.trim(),
                "name": input.name.trim(),
                "is_active": input.is_active,
                "permission_ids": input.permission_ids,
            }));
        self.repository.update_role(id, input, event).await
    }

    pub async fn delete_role(
        &self,
        actor: &UserAggregate,
        id: Uuid,
        request_id: Option<&str>,
    ) -> Result<(), IamError> {
        require_permission(actor, "roles.delete")?;
        let existing = self
            .repository
            .find_role_by_id(id)
            .await?
            .ok_or_else(|| IamError::NotFound("role not found".to_string()))?;
        let event = AuditEvent::new(Some(actor), "roles.delete", request_id)
            .entity("roles", id.to_string())
            .before(role_snapshot(&existing))
            .after(serde_json::json!({ "is_active": false }));
        self.repository.soft_delete_role(id, event).await
    }

    pub async fn create_approval_matrix(
        &self,
        actor: &UserAggregate,
        input: &UpsertApprovalMatrixInput,
        request_id: Option<&str>,
    ) -> Result<ApprovalMatrixRecord, IamError> {
        require_permission(actor, "approval_matrices.create")?;
        validate_approval_matrix_input(input)?;
        let matrix_id = Uuid::new_v4();
        let event = AuditEvent::new(Some(actor), "approval_matrices.create", request_id)
            .entity("approval_matrices", matrix_id.to_string())
            .after(serde_json::json!({
                "document_type": input.document_type.trim(),
                "maker_role_codes": input.maker_role_codes,
                "checker_role_codes": input.checker_role_codes,
                "requires_apj": input.requires_apj,
                "requires_mfa": input.requires_mfa,
                "is_active": input.is_active,
            }));
        self.repository
            .create_approval_matrix(matrix_id, input, Some(actor.id), event)
            .await
    }

    pub async fn update_approval_matrix(
        &self,
        actor: &UserAggregate,
        id: Uuid,
        input: &UpsertApprovalMatrixInput,
        request_id: Option<&str>,
    ) -> Result<ApprovalMatrixRecord, IamError> {
        require_permission(actor, "approval_matrices.update")?;
        validate_approval_matrix_input(input)?;
        let existing = self
            .repository
            .find_approval_matrix_by_id(id)
            .await?
            .ok_or_else(|| IamError::NotFound("approval matrix not found".to_string()))?;
        let event = AuditEvent::new(Some(actor), "approval_matrices.update", request_id)
            .entity("approval_matrices", id.to_string())
            .before(matrix_snapshot(&existing))
            .after(serde_json::json!({
                "document_type": input.document_type.trim(),
                "maker_role_codes": input.maker_role_codes,
                "checker_role_codes": input.checker_role_codes,
                "requires_apj": input.requires_apj,
                "requires_mfa": input.requires_mfa,
                "is_active": input.is_active,
            }));
        self.repository
            .update_approval_matrix(id, input, event)
            .await
    }

    pub async fn delete_approval_matrix(
        &self,
        actor: &UserAggregate,
        id: Uuid,
        request_id: Option<&str>,
    ) -> Result<(), IamError> {
        require_permission(actor, "approval_matrices.delete")?;
        let existing = self
            .repository
            .find_approval_matrix_by_id(id)
            .await?
            .ok_or_else(|| IamError::NotFound("approval matrix not found".to_string()))?;
        let event = AuditEvent::new(Some(actor), "approval_matrices.delete", request_id)
            .entity("approval_matrices", id.to_string())
            .before(matrix_snapshot(&existing))
            .after(serde_json::json!({ "is_active": false }));
        self.repository.soft_delete_approval_matrix(id, event).await
    }

    /// Evaluates whether the checker may approve a document of the given type.
    pub async fn check_approval(
        &self,
        document_type: &str,
        maker_user_id: Uuid,
        checker: &UserAggregate,
        checker_mfa_verified: bool,
    ) -> Result<MakerCheckerDecision, IamError> {
        require_permission(checker, "approval.approve")?;
        let matrix = self
            .repository
            .find_approval_matrix_by_document_type(document_type)
            .await?
            .ok_or_else(|| IamError::NotFound("approval matrix not found".to_string()))?;
        let maker = self
            .repository
            .find_user_by_id(maker_user_id)
            .await?
            .ok_or_else(|| IamError::NotFound("maker user not found".to_string()))?;
        Ok(evaluate_maker_checker(
            &matrix,
            maker.id,
            &maker.roles,
            checker.id,
            &checker.roles,
            checker_mfa_verified,
        ))
    }

    /// HMAC over checkpoint fields using a key held outside PostgreSQL, so a
    /// database administrator cannot forge a replacement checkpoint.
    fn checkpoint_signature(
        &self,
        from_sequence: i64,
        to_sequence: i64,
        checkpoint_hash: &str,
        entry_count: i64,
    ) -> String {
        let payload = format!("{from_sequence}|{to_sequence}|{checkpoint_hash}|{entry_count}");
        super::domain::hmac_sha256_hex(self.config.audit_hmac_key.as_bytes(), &payload)
    }

    /// Verifies the audit hash chain and records a checkpoint when valid.
    ///
    /// The latest checkpoint is also checked so deleting the newest rows
    /// (tail truncation) is detected even though the remaining chain is
    /// internally consistent.
    pub async fn verify_audit_chain(
        &self,
        actor: &UserAggregate,
        request_id: Option<&str>,
    ) -> Result<ChainVerification, IamError> {
        require_permission(actor, "audit_logs.verify")?;
        let entries = self.repository.list_audit_chain().await?;
        let mut first_invalid = super::domain::first_invalid_sequence(&entries);
        if first_invalid.is_none()
            && let Some(checkpoint) = self.repository.latest_audit_checkpoint().await?
        {
            let expected_signature = self.checkpoint_signature(
                checkpoint.from_sequence,
                checkpoint.to_sequence,
                &checkpoint.checkpoint_hash,
                checkpoint.entry_count,
            );
            let hash_matches = entries
                .iter()
                .find(|entry| entry.sequence_no == checkpoint.to_sequence)
                .is_some_and(|entry| entry.entry_hash == checkpoint.checkpoint_hash);
            let signature_matches = checkpoint
                .signature
                .as_deref()
                .is_none_or(|signature| signature == expected_signature);
            if !hash_matches || !signature_matches {
                first_invalid = Some(checkpoint.to_sequence);
            }
        }
        let verification = ChainVerification {
            valid: first_invalid.is_none(),
            checked_entries: entries.len() as u64,
            first_invalid_sequence: first_invalid,
        };
        if verification.valid
            && let (Some(first), Some(last)) = (entries.first(), entries.last())
        {
            let signature = self.checkpoint_signature(
                first.sequence_no,
                last.sequence_no,
                &last.entry_hash,
                entries.len() as i64,
            );
            let _ = self
                .repository
                .create_audit_checkpoint(
                    first.sequence_no,
                    last.sequence_no,
                    &last.entry_hash,
                    entries.len() as i64,
                    &signature,
                    Some(actor.id),
                )
                .await;
        }
        let event = AuditEvent::new(Some(actor), "audit_logs.verify_chain", request_id)
            .entity("audit_logs", "chain")
            .after(serde_json::json!({
                "valid": verification.valid,
                "checked_entries": verification.checked_entries,
                "first_invalid_sequence": verification.first_invalid_sequence,
            }));
        let _ = self.repository.append_audit(event).await;
        Ok(verification)
    }
}
