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
    evaluate_maker_checker, requires_mfa, sha256_hex, validate_password, verify_totp,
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
/// Grouped into a struct so the repository port keeps a readable signature and
/// future fields do not ripple through every call site (Section 6.4 A).
#[derive(Debug, Clone)]
pub struct AuditEvent<'a> {
    pub request_id: Option<String>,
    pub actor: Option<&'a UserAggregate>,
    pub action: &'a str,
    pub entity_type: Option<String>,
    pub entity_id: Option<String>,
    pub before_value: Option<Value>,
    pub after_value: Option<Value>,
    pub reason: Option<String>,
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
        input: &CreateUserInput,
        password_hash: &str,
        created_by: Option<Uuid>,
    ) -> BoxFuture<'_, Result<UserAggregate, IamError>>;
    fn list_users(
        &self,
        page: u64,
        per_page: u64,
        branch_filter: Option<Vec<Uuid>>,
    ) -> BoxFuture<'_, Result<(Vec<UserAggregate>, u64), IamError>>;
    fn update_user(
        &self,
        id: Uuid,
        input: &UpdateUserInput,
        password_hash: Option<String>,
    ) -> BoxFuture<'_, Result<UserAggregate, IamError>>;
    fn soft_delete_user(&self, id: Uuid) -> BoxFuture<'_, Result<(), IamError>>;
    fn touch_last_login(&self, id: Uuid) -> BoxFuture<'_, Result<(), IamError>>;

    fn list_roles(&self) -> BoxFuture<'_, Result<Vec<RoleRecord>, IamError>>;
    fn find_role_by_id(&self, id: Uuid) -> BoxFuture<'_, Result<Option<RoleRecord>, IamError>>;
    fn find_role_by_code(&self, code: &str) -> BoxFuture<'_, Result<Option<RoleRecord>, IamError>>;
    fn create_role(&self, input: &UpsertRoleInput) -> BoxFuture<'_, Result<RoleRecord, IamError>>;
    fn update_role(
        &self,
        id: Uuid,
        input: &UpsertRoleInput,
    ) -> BoxFuture<'_, Result<RoleRecord, IamError>>;
    fn soft_delete_role(&self, id: Uuid) -> BoxFuture<'_, Result<(), IamError>>;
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
        input: &UpsertApprovalMatrixInput,
        created_by: Option<Uuid>,
    ) -> BoxFuture<'_, Result<ApprovalMatrixRecord, IamError>>;
    fn update_approval_matrix(
        &self,
        id: Uuid,
        input: &UpsertApprovalMatrixInput,
    ) -> BoxFuture<'_, Result<ApprovalMatrixRecord, IamError>>;
    fn soft_delete_approval_matrix(&self, id: Uuid) -> BoxFuture<'_, Result<(), IamError>>;

    fn store_refresh_token(
        &self,
        user_id: Uuid,
        family_id: Uuid,
        token_hash: &str,
        expires_at: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<Uuid, IamError>>;
    fn find_refresh_token_by_hash(
        &self,
        token_hash: &str,
    ) -> BoxFuture<'_, Result<Option<RefreshTokenRecord>, IamError>>;
    fn revoke_refresh_token(
        &self,
        id: Uuid,
        replaced_by_id: Option<Uuid>,
    ) -> BoxFuture<'_, Result<(), IamError>>;
    fn revoke_refresh_family(&self, family_id: Uuid) -> BoxFuture<'_, Result<(), IamError>>;

    fn get_mfa(&self, user_id: Uuid) -> BoxFuture<'_, Result<Option<MfaRecord>, IamError>>;
    fn upsert_mfa(
        &self,
        user_id: Uuid,
        secret: &str,
        is_enabled: bool,
    ) -> BoxFuture<'_, Result<(), IamError>>;

    fn append_audit(
        &self,
        event: AuditEvent<'_>,
    ) -> BoxFuture<'_, Result<AuditEntryRecord, IamError>>;
    fn list_audit(
        &self,
        page: u64,
        per_page: u64,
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

/// IAM use-case service. One instance is shared through `AppState`.
pub struct IamService {
    repository: Arc<dyn IamRepositoryPort>,
    password_hasher: Arc<dyn PasswordHasherPort>,
    token_issuer: Arc<dyn TokenIssuerPort>,
    config: Arc<AuthConfig>,
    auth_rate_limiter: AuthRateLimiter,
}

impl IamService {
    pub fn new(
        repository: Arc<dyn IamRepositoryPort>,
        password_hasher: Arc<dyn PasswordHasherPort>,
        token_issuer: Arc<dyn TokenIssuerPort>,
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
            token_type: token_type.to_string(),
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
            .store_refresh_token(user.id, family_id, &sha256_hex(&raw_refresh), expires_at)
            .await?;
        Ok(TokenPair {
            access_token,
            refresh_token: raw_refresh,
            expires_in: self.config.jwt_access_expiry_seconds,
            user: user.clone(),
        })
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
            let challenge = self.token_issuer.issue_mfa_challenge(&self.claims_for(
                &user,
                false,
                "mfa_challenge",
                300,
            ))?;
            return Ok(LoginOutcome::MfaRequired {
                mfa_token: challenge,
                user,
            });
        }

        let pair = self.issue_token_pair(&user, Uuid::new_v4(), false).await?;
        let _ = self
            .repository
            .append_audit(AuditEvent {
                request_id: request_id.map(str::to_string),
                actor: Some(&user),
                action: "auth.login",
                entity_type: Some("users".to_string()),
                entity_id: Some(user.id.to_string()),
                before_value: None,
                after_value: None,
                reason: None,
            })
            .await;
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
        if !verify_totp(&mfa.secret, code, Utc::now().timestamp()) {
            return Err(IamError::MfaInvalid);
        }
        let pair = self.issue_token_pair(&user, Uuid::new_v4(), true).await?;
        let _ = self
            .repository
            .append_audit(AuditEvent {
                request_id: request_id.map(str::to_string),
                actor: Some(&user),
                action: "auth.mfa_verify",
                entity_type: Some("users".to_string()),
                entity_id: Some(user.id.to_string()),
                before_value: None,
                after_value: None,
                reason: None,
            })
            .await;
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
        self.repository.upsert_mfa(user_id, &secret, false).await?;
        let otpauth_uri = format!(
            "otpauth://totp/PBF%20ERP:{}?secret={}&issuer=PBF%20ERP",
            user.username, secret
        );
        let _ = self
            .repository
            .append_audit(AuditEvent {
                request_id: request_id.map(str::to_string),
                actor: Some(&user),
                action: "auth.mfa_setup",
                entity_type: Some("users".to_string()),
                entity_id: Some(user_id.to_string()),
                before_value: None,
                after_value: Some(serde_json::json!({ "mfa_pending": true })),
                reason: None,
            })
            .await;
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
        if !verify_totp(&mfa.secret, code, Utc::now().timestamp()) {
            return Err(IamError::MfaInvalid);
        }
        self.repository
            .upsert_mfa(user_id, &mfa.secret, true)
            .await?;
        if let Ok(Some(user)) = self.repository.find_user_by_id(user_id).await {
            let _ = self
                .repository
                .append_audit(AuditEvent {
                    request_id: request_id.map(str::to_string),
                    actor: Some(&user),
                    action: "auth.mfa_enabled",
                    entity_type: Some("users".to_string()),
                    entity_id: Some(user_id.to_string()),
                    before_value: Some(serde_json::json!({ "mfa_enabled": false })),
                    after_value: Some(serde_json::json!({ "mfa_enabled": true })),
                    reason: None,
                })
                .await;
        }
        Ok(())
    }

    /// Rotates a refresh token. Reuse of a revoked token revokes its family.
    pub async fn refresh(
        &self,
        raw_refresh_token: &str,
        request_id: Option<&str>,
    ) -> Result<TokenPair, IamError> {
        let raw = raw_refresh_token.trim();
        if raw.is_empty() {
            return Err(IamError::TokenInvalid);
        }
        let record = self
            .repository
            .find_refresh_token_by_hash(&sha256_hex(raw))
            .await?
            .ok_or(IamError::TokenInvalid)?;
        if record.expires_at <= Utc::now() {
            return Err(IamError::TokenInvalid);
        }
        if record.revoked_at.is_some() {
            // Reuse detection: a rotated/revoked token was presented again.
            let _ = self
                .repository
                .revoke_refresh_family(record.family_id)
                .await;
            if let Ok(Some(user)) = self.repository.find_user_by_id(record.user_id).await {
                let _ = self
                    .repository
                    .append_audit(AuditEvent {
                        request_id: request_id.map(str::to_string),
                        actor: Some(&user),
                        action: "auth.refresh_reuse_detected",
                        entity_type: Some("refresh_tokens".to_string()),
                        entity_id: Some(record.family_id.to_string()),
                        before_value: None,
                        after_value: None,
                        reason: Some(
                            "revoked refresh token presented again; family revoked".to_string(),
                        ),
                    })
                    .await;
            }
            return Err(IamError::TokenReuseDetected);
        }
        let user = self
            .repository
            .find_user_by_id(record.user_id)
            .await?
            .ok_or(IamError::TokenInvalid)?;
        if !user.is_active {
            return Err(IamError::UserInactive);
        }
        // High-risk sessions keep their MFA-verified status only when MFA is
        // enabled and was verified; a refresh cannot upgrade verification.
        let mfa_verified = user.mfa_enabled && requires_mfa(&user.roles);
        let pair = self
            .issue_token_pair(&user, record.family_id, mfa_verified)
            .await?;
        // Mark the old token as replaced by the newest family member. The new
        // token row is the only active one; find it through a fresh hash lookup
        // is unnecessary because revocation only needs the old row id and the
        // replacement linkage is informational.
        self.repository
            .revoke_refresh_token(record.id, None)
            .await?;
        let _ = self
            .repository
            .append_audit(AuditEvent {
                request_id: request_id.map(str::to_string),
                actor: Some(&user),
                action: "auth.refresh",
                entity_type: Some("users".to_string()),
                entity_id: Some(user.id.to_string()),
                before_value: None,
                after_value: None,
                reason: None,
            })
            .await;
        Ok(pair)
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
            let _ = self
                .repository
                .append_audit(AuditEvent {
                    request_id: request_id.map(str::to_string),
                    actor: Some(&user),
                    action: "auth.logout",
                    entity_type: Some("users".to_string()),
                    entity_id: Some(user.id.to_string()),
                    before_value: None,
                    after_value: None,
                    reason: None,
                })
                .await;
        }
        Ok(())
    }

    pub async fn get_user(&self, id: Uuid) -> Result<UserAggregate, IamError> {
        self.repository
            .find_user_by_id(id)
            .await?
            .ok_or_else(|| IamError::NotFound("user not found".to_string()))
    }

    pub async fn list_users(
        &self,
        page: u64,
        per_page: u64,
        branch_filter: Option<Vec<Uuid>>,
    ) -> Result<(Vec<UserAggregate>, u64), IamError> {
        self.repository
            .list_users(page, per_page, branch_filter)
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
        page: u64,
        per_page: u64,
    ) -> Result<(Vec<AuditEntryRecord>, u64), IamError> {
        self.repository.list_audit(page, per_page).await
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

    pub async fn create_user(
        &self,
        actor: &UserAggregate,
        input: &CreateUserInput,
        request_id: Option<&str>,
    ) -> Result<UserAggregate, IamError> {
        validate_password(&input.password).map_err(IamError::Validation)?;
        if input.username.trim().is_empty() || input.email.trim().is_empty() {
            return Err(IamError::Validation(
                "username and email are required".to_string(),
            ));
        }
        let password_hash = self.password_hasher.hash_password(&input.password)?;
        let mut repository_input = input.clone();
        repository_input.password.clear();
        let created = self
            .repository
            .create_user(&repository_input, &password_hash, Some(actor.id))
            .await?;
        let _ = self
            .repository
            .append_audit(AuditEvent {
                request_id: request_id.map(str::to_string),
                actor: Some(actor),
                action: "users.create",
                entity_type: Some("users".to_string()),
                entity_id: Some(created.id.to_string()),
                before_value: None,
                after_value: Some(serde_json::json!({
                    "username": created.username,
                    "email": created.email,
                    "roles": created.roles,
                })),
                reason: None,
            })
            .await;
        Ok(created)
    }

    /// Updates a user profile, credentials, and bindings, then audits the
    /// change. Password policy and hashing stay out of the transport layer.
    pub async fn update_user(
        &self,
        actor: &UserAggregate,
        id: Uuid,
        input: &UpdateUserInput,
        request_id: Option<&str>,
    ) -> Result<UserAggregate, IamError> {
        let existing = self
            .repository
            .find_user_by_id(id)
            .await?
            .ok_or_else(|| IamError::NotFound("user not found".to_string()))?;
        let password_hash = match &input.password {
            Some(password) => {
                validate_password(password).map_err(IamError::Validation)?;
                Some(self.password_hasher.hash_password(password)?)
            }
            None => None,
        };
        let mut repository_input = input.clone();
        repository_input.password = None;
        let updated = self
            .repository
            .update_user(id, &repository_input, password_hash)
            .await?;
        let _ = self
            .repository
            .append_audit(AuditEvent {
                request_id: request_id.map(str::to_string),
                actor: Some(actor),
                action: "users.update",
                entity_type: Some("users".to_string()),
                entity_id: Some(id.to_string()),
                before_value: Some(serde_json::json!({
                    "email": existing.email,
                    "full_name": existing.full_name,
                    "is_active": existing.is_active,
                    "roles": existing.roles,
                    "branch_scopes": existing.branch_scopes,
                    "warehouse_scopes": existing.warehouse_scopes,
                })),
                after_value: Some(serde_json::json!({
                    "email": updated.email,
                    "full_name": updated.full_name,
                    "is_active": updated.is_active,
                    "roles": updated.roles,
                    "branch_scopes": updated.branch_scopes,
                    "warehouse_scopes": updated.warehouse_scopes,
                    "password_changed": input.password.is_some(),
                })),
                reason: None,
            })
            .await;
        Ok(updated)
    }

    /// Deactivates a user and revokes its refresh tokens, with an audit entry.
    pub async fn delete_user(
        &self,
        actor: &UserAggregate,
        id: Uuid,
        request_id: Option<&str>,
    ) -> Result<(), IamError> {
        let existing = self
            .repository
            .find_user_by_id(id)
            .await?
            .ok_or_else(|| IamError::NotFound("user not found".to_string()))?;
        self.repository.soft_delete_user(id).await?;
        let _ = self
            .repository
            .append_audit(AuditEvent {
                request_id: request_id.map(str::to_string),
                actor: Some(actor),
                action: "users.delete",
                entity_type: Some("users".to_string()),
                entity_id: Some(id.to_string()),
                before_value: Some(serde_json::json!({
                    "username": existing.username,
                    "is_active": existing.is_active,
                })),
                after_value: Some(serde_json::json!({ "is_active": false })),
                reason: None,
            })
            .await;
        Ok(())
    }

    pub async fn create_role(
        &self,
        actor: &UserAggregate,
        input: &UpsertRoleInput,
        request_id: Option<&str>,
    ) -> Result<RoleRecord, IamError> {
        validate_role_input(input)?;
        let created = self.repository.create_role(input).await?;
        let _ = self
            .audit_role_change(actor, "roles.create", None, &created, request_id)
            .await;
        Ok(created)
    }

    pub async fn update_role(
        &self,
        actor: &UserAggregate,
        id: Uuid,
        input: &UpsertRoleInput,
        request_id: Option<&str>,
    ) -> Result<RoleRecord, IamError> {
        validate_role_input(input)?;
        let existing = self
            .repository
            .find_role_by_id(id)
            .await?
            .ok_or_else(|| IamError::NotFound("role not found".to_string()))?;
        let updated = self.repository.update_role(id, input).await?;
        let _ = self
            .audit_role_change(actor, "roles.update", Some(&existing), &updated, request_id)
            .await;
        Ok(updated)
    }

    pub async fn delete_role(
        &self,
        actor: &UserAggregate,
        id: Uuid,
        request_id: Option<&str>,
    ) -> Result<(), IamError> {
        let existing = self
            .repository
            .find_role_by_id(id)
            .await?
            .ok_or_else(|| IamError::NotFound("role not found".to_string()))?;
        self.repository.soft_delete_role(id).await?;
        let _ = self
            .audit_role_change(actor, "roles.delete", None, &existing, request_id)
            .await;
        Ok(())
    }

    async fn audit_role_change(
        &self,
        actor: &UserAggregate,
        action: &str,
        before: Option<&RoleRecord>,
        after: &RoleRecord,
        request_id: Option<&str>,
    ) -> Result<AuditEntryRecord, IamError> {
        let to_json = |role: &RoleRecord| {
            serde_json::json!({
                "code": role.code,
                "name": role.name,
                "is_active": role.is_active,
                "permission_codes": role.permission_codes,
            })
        };
        self.repository
            .append_audit(AuditEvent {
                request_id: request_id.map(str::to_string),
                actor: Some(actor),
                action,
                entity_type: Some("roles".to_string()),
                entity_id: Some(after.id.to_string()),
                before_value: before.map(to_json),
                after_value: Some(to_json(after)),
                reason: None,
            })
            .await
    }

    pub async fn create_approval_matrix(
        &self,
        actor: &UserAggregate,
        input: &UpsertApprovalMatrixInput,
        request_id: Option<&str>,
    ) -> Result<ApprovalMatrixRecord, IamError> {
        validate_approval_matrix_input(input)?;
        let created = self
            .repository
            .create_approval_matrix(input, Some(actor.id))
            .await?;
        let _ = self
            .audit_approval_matrix_change(
                actor,
                "approval_matrices.create",
                None,
                &created,
                request_id,
            )
            .await;
        Ok(created)
    }

    pub async fn update_approval_matrix(
        &self,
        actor: &UserAggregate,
        id: Uuid,
        input: &UpsertApprovalMatrixInput,
        request_id: Option<&str>,
    ) -> Result<ApprovalMatrixRecord, IamError> {
        validate_approval_matrix_input(input)?;
        let existing = self
            .repository
            .find_approval_matrix_by_id(id)
            .await?
            .ok_or_else(|| IamError::NotFound("approval matrix not found".to_string()))?;
        let updated = self.repository.update_approval_matrix(id, input).await?;
        let _ = self
            .audit_approval_matrix_change(
                actor,
                "approval_matrices.update",
                Some(&existing),
                &updated,
                request_id,
            )
            .await;
        Ok(updated)
    }

    pub async fn delete_approval_matrix(
        &self,
        actor: &UserAggregate,
        id: Uuid,
        request_id: Option<&str>,
    ) -> Result<(), IamError> {
        let existing = self
            .repository
            .find_approval_matrix_by_id(id)
            .await?
            .ok_or_else(|| IamError::NotFound("approval matrix not found".to_string()))?;
        self.repository.soft_delete_approval_matrix(id).await?;
        let _ = self
            .audit_approval_matrix_change(
                actor,
                "approval_matrices.delete",
                None,
                &existing,
                request_id,
            )
            .await;
        Ok(())
    }

    async fn audit_approval_matrix_change(
        &self,
        actor: &UserAggregate,
        action: &str,
        before: Option<&ApprovalMatrixRecord>,
        after: &ApprovalMatrixRecord,
        request_id: Option<&str>,
    ) -> Result<AuditEntryRecord, IamError> {
        let to_json = |matrix: &ApprovalMatrixRecord| {
            serde_json::json!({
                "document_type": matrix.document_type,
                "maker_role_codes": matrix.maker_role_codes,
                "checker_role_codes": matrix.checker_role_codes,
                "requires_apj": matrix.requires_apj,
                "requires_mfa": matrix.requires_mfa,
                "is_active": matrix.is_active,
            })
        };
        self.repository
            .append_audit(AuditEvent {
                request_id: request_id.map(str::to_string),
                actor: Some(actor),
                action,
                entity_type: Some("approval_matrices".to_string()),
                entity_id: Some(after.id.to_string()),
                before_value: before.map(to_json),
                after_value: Some(to_json(after)),
                reason: None,
            })
            .await
    }

    /// Evaluates whether the checker may approve a document of the given type.
    pub async fn check_approval(
        &self,
        document_type: &str,
        maker_user_id: Uuid,
        checker: &UserAggregate,
        checker_mfa_verified: bool,
    ) -> Result<MakerCheckerDecision, IamError> {
        let matrix = self
            .repository
            .find_approval_matrix_by_document_type(document_type)
            .await?
            .ok_or_else(|| IamError::NotFound("approval matrix not found".to_string()))?;
        Ok(evaluate_maker_checker(
            &matrix,
            maker_user_id,
            checker.id,
            &checker.roles,
            checker_mfa_verified,
        ))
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
        let entries = self.repository.list_audit_chain().await?;
        let mut first_invalid = super::domain::first_invalid_sequence(&entries);
        if first_invalid.is_none()
            && let Some(checkpoint) = self.repository.latest_audit_checkpoint().await?
        {
            match entries
                .iter()
                .find(|entry| entry.sequence_no == checkpoint.to_sequence)
            {
                Some(entry) if entry.entry_hash == checkpoint.checkpoint_hash => {}
                _ => first_invalid = Some(checkpoint.to_sequence),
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
            let _ = self
                .repository
                .create_audit_checkpoint(
                    first.sequence_no,
                    last.sequence_no,
                    &last.entry_hash,
                    entries.len() as i64,
                    Some(actor.id),
                )
                .await;
        }
        let _ = self
            .repository
            .append_audit(AuditEvent {
                request_id: request_id.map(str::to_string),
                actor: Some(actor),
                action: "audit_logs.verify_chain",
                entity_type: Some("audit_logs".to_string()),
                entity_id: None,
                before_value: None,
                after_value: Some(serde_json::json!({
                    "valid": verification.valid,
                    "checked_entries": verification.checked_entries,
                    "first_invalid_sequence": verification.first_invalid_sequence,
                })),
                reason: None,
            })
            .await;
        Ok(verification)
    }
}
