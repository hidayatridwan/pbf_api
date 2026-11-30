//! Infrastructure layer of the IAM module (Section 6.4 A).
//!
//! SQLx persistence, Argon2id password hashing, and JWT issuing/verification
//! adapters. Business rules never live here; they are in the domain and are
//! orchestrated by the application layer through its ports.

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use argon2::Argon2;
use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher as _, PasswordVerifier as _, SaltString};
use chrono::{DateTime, Utc};
use jsonwebtoken::{DecodingKey, EncodingKey, Header, Validation, decode, encode};
use serde_json::Value;
use sqlx::PgPool;
use sqlx::Row;
use uuid::Uuid;

use super::application::{
    AuditEvent, BoxFuture, CreateUserInput, IamError, IamRepositoryPort, IdempotencyBegin,
    IdempotencyRecord, MfaRecord, MfaSecretCipherPort, PasswordHasherPort, RefreshRotation,
    SessionState, TokenIssuerPort, UpdateUserInput, UpsertApprovalMatrixInput, UpsertRoleInput,
};
use super::domain::{
    AccessTokenClaims, ApprovalMatrixRecord, AuditCheckpointRecord, AuditEntryRecord,
    PermissionRecord, RefreshTokenRecord, RoleRecord, UserAggregate, canonical_audit_payload,
    compute_entry_hash,
};

const AUDIT_CHAIN_LOCK_KEY: i64 = 9_182_730_001;

/// Appends an audit row inside the caller's transaction. Business mutations
/// and their audit entry therefore commit or roll back together.
async fn append_audit_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    event: AuditEvent,
) -> Result<AuditEntryRecord, IamError> {
    let AuditEvent {
        request_id,
        actor_user_id,
        actor_username,
        actor_roles,
        action,
        entity_type,
        entity_id,
        branch_id,
        before_value,
        after_value,
        reason,
    } = event;
    // Serialize chain appends so prev_hash/sequence never race.
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(AUDIT_CHAIN_LOCK_KEY)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    let last = sqlx::query(
        "SELECT sequence_no, entry_hash FROM audit_logs ORDER BY sequence_no DESC LIMIT 1",
    )
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_error)?;
    let (sequence_no, prev_hash) = match &last {
        Some(row) => {
            let seq: i64 = row.try_get("sequence_no").map_err(db_error)?;
            let hash: String = row.try_get("entry_hash").map_err(db_error)?;
            (seq + 1, hash)
        }
        None => (1, super::domain::GENESIS_HASH.to_string()),
    };
    let created_at = Utc::now();
    let created_at =
        DateTime::<Utc>::from_timestamp_micros(created_at.timestamp_micros()).unwrap_or(created_at);
    let mut entry = AuditEntryRecord {
        sequence_no,
        request_id: request_id.clone(),
        actor_user_id,
        actor_username: actor_username.clone(),
        actor_roles: actor_roles.clone(),
        action: action.clone(),
        entity_type: entity_type.clone(),
        entity_id: entity_id.clone(),
        branch_id,
        before_value: before_value.clone(),
        after_value: after_value.clone(),
        reason: reason.clone(),
        prev_hash: prev_hash.clone(),
        entry_hash: String::new(),
        created_at,
    };
    entry.entry_hash = compute_entry_hash(&prev_hash, &canonical_audit_payload(&entry));
    sqlx::query(
        r#"INSERT INTO audit_logs (sequence_no, request_id, actor_user_id, actor_username, actor_roles, action, entity_type, entity_id, branch_id, before_value, after_value, reason, prev_hash, entry_hash, created_at)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)"#,
    )
    .bind(sequence_no)
    .bind(&request_id)
    .bind(actor_user_id)
    .bind(&actor_username)
    .bind(&actor_roles)
    .bind(&action)
    .bind(&entity_type)
    .bind(&entity_id)
    .bind(branch_id)
    .bind(&before_value)
    .bind(&after_value)
    .bind(&reason)
    .bind(&prev_hash)
    .bind(&entry.entry_hash)
    .bind(created_at)
    .execute(&mut **tx)
    .await
    .map_err(db_error)?;
    Ok(entry)
}

/// Argon2id password hasher (D5, Section 10).
#[derive(Debug, Default, Clone, Copy)]
pub struct Argon2PasswordHasher;

impl PasswordHasherPort for Argon2PasswordHasher {
    fn hash_password(&self, password: &str) -> Result<String, IamError> {
        let salt = SaltString::generate(&mut OsRng);
        Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map(|hash| hash.to_string())
            .map_err(|error| IamError::Internal(format!("password hashing failed: {error}")))
    }

    fn verify_password(&self, password: &str, password_hash: &str) -> bool {
        let Ok(parsed) = PasswordHash::new(password_hash) else {
            return false;
        };
        Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok()
    }
}

/// AES-256-GCM encryption for TOTP seeds stored in `user_mfa`.
pub struct AesGcmMfaCipher {
    cipher: Aes256Gcm,
}

impl AesGcmMfaCipher {
    pub fn new(key_hex: &str) -> Result<Self, IamError> {
        let key = hex::decode(key_hex.trim())
            .map_err(|_| IamError::Internal("MFA encryption key must be hex".to_string()))?;
        if key.len() != 32 {
            return Err(IamError::Internal(
                "MFA encryption key must be 32 bytes (64 hex characters)".to_string(),
            ));
        }
        let cipher = Aes256Gcm::new_from_slice(&key)
            .map_err(|_| IamError::Internal("invalid MFA encryption key".to_string()))?;
        Ok(Self { cipher })
    }
}

impl MfaSecretCipherPort for AesGcmMfaCipher {
    fn encrypt(&self, plaintext: &str) -> Result<String, IamError> {
        use rand::RngCore;
        let mut nonce = [0_u8; 12];
        rand::thread_rng().fill_bytes(&mut nonce);
        let ciphertext = self
            .cipher
            .encrypt(Nonce::from_slice(&nonce), plaintext.as_bytes())
            .map_err(|_| IamError::Internal("MFA secret encryption failed".to_string()))?;
        Ok(format!(
            "v1:{}:{}",
            hex::encode(nonce),
            hex::encode(ciphertext)
        ))
    }

    fn decrypt(&self, ciphertext: &str) -> Result<String, IamError> {
        let mut parts = ciphertext.split(':');
        let version = parts.next().unwrap_or_default();
        let nonce = parts.next().unwrap_or_default();
        let payload = parts.next().unwrap_or_default();
        if version != "v1" || parts.next().is_some() {
            return Err(IamError::Internal(
                "unsupported MFA secret format".to_string(),
            ));
        }
        let nonce =
            hex::decode(nonce).map_err(|_| IamError::Internal("invalid MFA nonce".to_string()))?;
        let payload = hex::decode(payload)
            .map_err(|_| IamError::Internal("invalid MFA ciphertext".to_string()))?;
        if nonce.len() != 12 {
            return Err(IamError::Internal("invalid MFA nonce".to_string()));
        }
        let plaintext = self
            .cipher
            .decrypt(Nonce::from_slice(&nonce), payload.as_ref())
            .map_err(|_| IamError::Internal("MFA secret decryption failed".to_string()))?;
        String::from_utf8(plaintext)
            .map_err(|_| IamError::Internal("invalid MFA secret".to_string()))
    }
}

/// HS256 JWT issuer/verifier for access and MFA-challenge tokens.
#[derive(Clone)]
pub struct JwtTokenIssuer {
    secret: String,
    issuer: String,
    audience: String,
}

impl JwtTokenIssuer {
    pub fn new(secret: String, issuer: String, audience: String) -> Self {
        Self {
            secret,
            issuer,
            audience,
        }
    }

    fn validation(&self, expected_type: &str) -> Validation {
        let mut validation = Validation::default();
        validation.set_issuer(&[self.issuer.as_str()]);
        validation.set_audience(&[self.audience.as_str()]);
        validation.required_spec_claims = ["exp", "iss", "aud"]
            .into_iter()
            .map(str::to_string)
            .collect();
        validation.validate_exp = true;
        let _ = expected_type;
        validation
    }

    fn encode_claims(&self, claims: &AccessTokenClaims) -> Result<String, IamError> {
        encode(
            &Header::default(),
            claims,
            &EncodingKey::from_secret(self.secret.as_bytes()),
        )
        .map_err(|error| IamError::Internal(format!("token issuing failed: {error}")))
    }

    fn decode_claims(
        &self,
        token: &str,
        expected_type: &str,
    ) -> Result<AccessTokenClaims, IamError> {
        let data = decode::<AccessTokenClaims>(
            token,
            &DecodingKey::from_secret(self.secret.as_bytes()),
            &self.validation(expected_type),
        )
        .map_err(|_| IamError::TokenInvalid)?;
        if data.claims.token_type != expected_type {
            return Err(IamError::TokenInvalid);
        }
        Ok(data.claims)
    }
}

impl TokenIssuerPort for JwtTokenIssuer {
    fn issue_access(&self, claims: &AccessTokenClaims) -> Result<String, IamError> {
        self.encode_claims(claims)
    }

    fn issue_mfa_challenge(&self, claims: &AccessTokenClaims) -> Result<String, IamError> {
        self.encode_claims(claims)
    }

    fn verify_access(&self, token: &str) -> Result<AccessTokenClaims, IamError> {
        self.decode_claims(token, "access")
    }

    fn verify_mfa_challenge(&self, token: &str) -> Result<AccessTokenClaims, IamError> {
        self.decode_claims(token, "mfa_challenge")
    }
}

fn db_error(error: sqlx::Error) -> IamError {
    if let Some(db) = error.as_database_error()
        && db.is_unique_violation()
    {
        return IamError::Duplicate(db.message().to_string());
    }
    IamError::database(error)
}

fn row_to_user(row: &sqlx::postgres::PgRow) -> Result<UserAggregate, IamError> {
    Ok(UserAggregate {
        id: row.try_get("id").map_err(db_error)?,
        username: row.try_get("username").map_err(db_error)?,
        email: row.try_get("email").map_err(db_error)?,
        password_hash: row.try_get("password_hash").map_err(db_error)?,
        full_name: row.try_get("full_name").map_err(db_error)?,
        is_active: row.try_get("is_active").map_err(db_error)?,
        roles: row.try_get("roles").map_err(db_error)?,
        role_ids: row.try_get("role_ids").map_err(db_error)?,
        permissions: row.try_get("permissions").map_err(db_error)?,
        branch_scopes: row.try_get("branch_scopes").map_err(db_error)?,
        warehouse_scopes: row.try_get("warehouse_scopes").map_err(db_error)?,
        mfa_enabled: row.try_get("mfa_enabled").map_err(db_error)?,
        session_version: row.try_get("session_version").map_err(db_error)?,
        last_login_at: row.try_get("last_login_at").map_err(db_error)?,
        created_at: row.try_get("created_at").map_err(db_error)?,
    })
}

const USER_SELECT: &str = r#"
    SELECT u.id, u.username, u.email, u.password_hash, u.full_name, u.is_active,
           u.session_version, u.last_login_at, u.created_at,
           COALESCE(array_agg(DISTINCT r.code) FILTER (WHERE r.code IS NOT NULL), '{}') AS roles,
           COALESCE(array_agg(DISTINCT r.id) FILTER (WHERE r.id IS NOT NULL), '{}') AS role_ids,
           COALESCE(array_agg(DISTINCT p.code) FILTER (WHERE p.code IS NOT NULL), '{}') AS permissions,
           COALESCE((SELECT array_agg(DISTINCT us.branch_id) FROM user_scopes us WHERE us.user_id = u.id AND us.branch_id IS NOT NULL), '{}') AS branch_scopes,
           COALESCE((SELECT array_agg(DISTINCT us.warehouse_id) FROM user_scopes us WHERE us.user_id = u.id AND us.warehouse_id IS NOT NULL), '{}') AS warehouse_scopes,
           COALESCE((SELECT m.is_enabled FROM user_mfa m WHERE m.user_id = u.id), FALSE) AS mfa_enabled
    FROM users u
    LEFT JOIN user_roles ur ON ur.user_id = u.id
    LEFT JOIN roles r ON r.id = ur.role_id AND r.deleted_at IS NULL AND r.is_active = TRUE
    LEFT JOIN role_permissions rp ON rp.role_id = r.id
    LEFT JOIN permissions p ON p.id = rp.permission_id
"#;

/// SQLx PostgreSQL adapter implementing `IamRepositoryPort`.
#[derive(Clone)]
pub struct SqlxIamRepository {
    pool: PgPool,
}

impl SqlxIamRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    async fn replace_user_bindings(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        user_id: Uuid,
        role_ids: &[Uuid],
        branch_scopes: &[Uuid],
        warehouse_scopes: &[Uuid],
    ) -> Result<(), IamError> {
        sqlx::query("DELETE FROM user_roles WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut **tx)
            .await
            .map_err(db_error)?;
        for role_id in role_ids {
            sqlx::query(
                "INSERT INTO user_roles (user_id, role_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
            )
            .bind(user_id)
            .bind(role_id)
            .execute(&mut **tx)
            .await
            .map_err(db_error)?;
        }
        sqlx::query("DELETE FROM user_scopes WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut **tx)
            .await
            .map_err(db_error)?;
        for branch_id in branch_scopes {
            sqlx::query("INSERT INTO user_scopes (user_id, branch_id) VALUES ($1, $2)")
                .bind(user_id)
                .bind(branch_id)
                .execute(&mut **tx)
                .await
                .map_err(db_error)?;
        }
        for warehouse_id in warehouse_scopes {
            sqlx::query("INSERT INTO user_scopes (user_id, warehouse_id) VALUES ($1, $2)")
                .bind(user_id)
                .bind(warehouse_id)
                .execute(&mut **tx)
                .await
                .map_err(db_error)?;
        }
        Ok(())
    }
}

impl IamRepositoryPort for SqlxIamRepository {
    fn find_user_by_username(
        &self,
        username: &str,
    ) -> BoxFuture<'_, Result<Option<UserAggregate>, IamError>> {
        let username = username.to_string();
        Box::pin(async move {
            let sql = format!(
                "{USER_SELECT} WHERE LOWER(u.username) = LOWER($1) AND u.deleted_at IS NULL GROUP BY u.id"
            );
            let row = sqlx::query(&sql)
                .bind(&username)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_error)?;
            row.as_ref().map(row_to_user).transpose()
        })
    }

    fn find_user_by_id(&self, id: Uuid) -> BoxFuture<'_, Result<Option<UserAggregate>, IamError>> {
        Box::pin(async move {
            let sql =
                format!("{USER_SELECT} WHERE u.id = $1 AND u.deleted_at IS NULL GROUP BY u.id");
            let row = sqlx::query(&sql)
                .bind(id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_error)?;
            row.as_ref().map(row_to_user).transpose()
        })
    }

    fn create_user(
        &self,
        id: Uuid,
        input: &CreateUserInput,
        password_hash: &str,
        created_by: Option<Uuid>,
        audit: AuditEvent,
    ) -> BoxFuture<'_, Result<UserAggregate, IamError>> {
        let input = input.clone();
        let password_hash = password_hash.to_string();
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(db_error)?;
            sqlx::query(
                "INSERT INTO users (id, username, email, password_hash, full_name, created_by) VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(id)
            .bind(input.username.trim())
            .bind(input.email.trim())
            .bind(&password_hash)
            .bind(input.full_name.trim())
            .bind(created_by)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
            self.replace_user_bindings(
                &mut tx,
                id,
                &input.role_ids,
                &input.branch_scopes,
                &input.warehouse_scopes,
            )
            .await?;
            append_audit_tx(&mut tx, audit).await?;
            tx.commit().await.map_err(db_error)?;
            self.find_user_by_id(id)
                .await?
                .ok_or_else(|| IamError::Internal("created user could not be reloaded".to_string()))
        })
    }

    fn list_users(
        &self,
        page: u64,
        per_page: u64,
        branch_filter: Option<Vec<Uuid>>,
        warehouse_filter: Option<Vec<Uuid>>,
    ) -> BoxFuture<'_, Result<(Vec<UserAggregate>, u64), IamError>> {
        Box::pin(async move {
            let offset = (page.saturating_sub(1) * per_page) as i64;
            let (rows, total_row) = match &branch_filter {
                Some(branches) => {
                    let warehouses = warehouse_filter.unwrap_or_default();
                    let sql = format!(
                        "{USER_SELECT} WHERE u.deleted_at IS NULL \
                         AND EXISTS (SELECT 1 FROM user_scopes us WHERE us.user_id = u.id AND us.branch_id = ANY($1)) \
                         AND NOT EXISTS (SELECT 1 FROM user_scopes us WHERE us.user_id = u.id AND us.branch_id IS NOT NULL AND NOT (us.branch_id = ANY($1))) \
                         AND NOT EXISTS (SELECT 1 FROM user_scopes us WHERE us.user_id = u.id AND us.warehouse_id IS NOT NULL AND NOT (us.warehouse_id = ANY($2))) \
                         GROUP BY u.id ORDER BY u.created_at DESC LIMIT $3 OFFSET $4"
                    );
                    let rows = sqlx::query(&sql)
                        .bind(branches)
                        .bind(&warehouses)
                        .bind(per_page as i64)
                        .bind(offset)
                        .fetch_all(&self.pool)
                        .await
                        .map_err(db_error)?;
                    let total_row = sqlx::query(
                        "SELECT COUNT(DISTINCT u.id) AS total FROM users u \
                         WHERE u.deleted_at IS NULL \
                         AND EXISTS (SELECT 1 FROM user_scopes us WHERE us.user_id = u.id AND us.branch_id = ANY($1)) \
                         AND NOT EXISTS (SELECT 1 FROM user_scopes us WHERE us.user_id = u.id AND us.branch_id IS NOT NULL AND NOT (us.branch_id = ANY($1))) \
                         AND NOT EXISTS (SELECT 1 FROM user_scopes us WHERE us.user_id = u.id AND us.warehouse_id IS NOT NULL AND NOT (us.warehouse_id = ANY($2)))",
                    )
                    .bind(branches)
                    .bind(&warehouses)
                    .fetch_one(&self.pool)
                    .await
                    .map_err(db_error)?;
                    (rows, total_row)
                }
                None => {
                    let sql = format!(
                        "{USER_SELECT} WHERE u.deleted_at IS NULL GROUP BY u.id ORDER BY u.created_at DESC LIMIT $1 OFFSET $2"
                    );
                    let rows = sqlx::query(&sql)
                        .bind(per_page as i64)
                        .bind(offset)
                        .fetch_all(&self.pool)
                        .await
                        .map_err(db_error)?;
                    let total_row =
                        sqlx::query("SELECT COUNT(*) AS total FROM users WHERE deleted_at IS NULL")
                            .fetch_one(&self.pool)
                            .await
                            .map_err(db_error)?;
                    (rows, total_row)
                }
            };
            let total: i64 = total_row.try_get("total").map_err(db_error)?;
            let users = rows
                .iter()
                .map(row_to_user)
                .collect::<Result<Vec<_>, _>>()?;
            Ok((users, total as u64))
        })
    }

    fn update_user(
        &self,
        id: Uuid,
        input: &UpdateUserInput,
        password_hash: Option<String>,
        audit: AuditEvent,
    ) -> BoxFuture<'_, Result<UserAggregate, IamError>> {
        let input = input.clone();
        Box::pin(async move {
            let existing = self
                .find_user_by_id(id)
                .await?
                .ok_or_else(|| IamError::NotFound("user not found".to_string()))?;
            let mut tx = self.pool.begin().await.map_err(db_error)?;
            sqlx::query(
                "UPDATE users SET email = $2, full_name = $3, is_active = $4, password_hash = COALESCE($5, password_hash), updated_at = NOW() WHERE id = $1 AND deleted_at IS NULL",
            )
            .bind(id)
            .bind(input.email.as_deref().unwrap_or(&existing.email))
            .bind(input.full_name.as_deref().unwrap_or(&existing.full_name))
            .bind(input.is_active.unwrap_or(existing.is_active))
            .bind(password_hash.as_deref())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;

            if input.role_ids.is_some()
                || input.branch_scopes.is_some()
                || input.warehouse_scopes.is_some()
            {
                let role_ids = input.role_ids.clone().unwrap_or(existing.role_ids.clone());
                let branch_scopes = input
                    .branch_scopes
                    .clone()
                    .unwrap_or(existing.branch_scopes.clone());
                let warehouse_scopes = input
                    .warehouse_scopes
                    .clone()
                    .unwrap_or(existing.warehouse_scopes.clone());
                self.replace_user_bindings(
                    &mut tx,
                    id,
                    &role_ids,
                    &branch_scopes,
                    &warehouse_scopes,
                )
                .await?;
            }
            // Role/scope/password changes and deactivation revoke all refresh
            // tokens and invalidate access tokens through session_version
            // (Section 6.4 D).
            let authorization_changed = input.role_ids.is_some()
                || input.branch_scopes.is_some()
                || input.warehouse_scopes.is_some();
            if authorization_changed || password_hash.is_some() || input.is_active == Some(false) {
                sqlx::query(
                    "UPDATE refresh_tokens SET revoked_at = NOW() WHERE user_id = $1 AND revoked_at IS NULL",
                )
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
                sqlx::query(
                    "UPDATE users SET session_version = session_version + 1, updated_at = NOW() WHERE id = $1",
                )
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
            }
            append_audit_tx(&mut tx, audit).await?;
            tx.commit().await.map_err(db_error)?;
            self.find_user_by_id(id)
                .await?
                .ok_or_else(|| IamError::NotFound("user not found".to_string()))
        })
    }

    fn soft_delete_user(&self, id: Uuid, audit: AuditEvent) -> BoxFuture<'_, Result<(), IamError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(db_error)?;
            let result = sqlx::query(
                "UPDATE users SET is_active = FALSE, deleted_at = NOW(), session_version = session_version + 1, updated_at = NOW() WHERE id = $1 AND deleted_at IS NULL",
            )
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
            if result.rows_affected() == 0 {
                return Err(IamError::NotFound("user not found".to_string()));
            }
            // Revoke every live refresh token of the deactivated user.
            sqlx::query("UPDATE refresh_tokens SET revoked_at = NOW() WHERE user_id = $1 AND revoked_at IS NULL")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
            append_audit_tx(&mut tx, audit).await?;
            tx.commit().await.map_err(db_error)?;
            Ok(())
        })
    }

    fn session_state(&self, id: Uuid) -> BoxFuture<'_, Result<Option<SessionState>, IamError>> {
        Box::pin(async move {
            let row = sqlx::query(
                "SELECT is_active, session_version FROM users WHERE id = $1 AND deleted_at IS NULL",
            )
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_error)?;
            row.map(|row| {
                Ok(SessionState {
                    is_active: row.try_get("is_active").map_err(db_error)?,
                    session_version: row.try_get("session_version").map_err(db_error)?,
                })
            })
            .transpose()
        })
    }

    fn touch_last_login(&self, id: Uuid) -> BoxFuture<'_, Result<(), IamError>> {
        Box::pin(async move {
            sqlx::query("UPDATE users SET last_login_at = NOW() WHERE id = $1")
                .bind(id)
                .execute(&self.pool)
                .await
                .map_err(db_error)?;
            Ok(())
        })
    }

    fn list_roles(&self) -> BoxFuture<'_, Result<Vec<RoleRecord>, IamError>> {
        Box::pin(async move {
            let rows = sqlx::query(
                r#"SELECT r.id, r.code, r.name, r.description, r.is_system, r.is_active,
                          COALESCE(array_agg(DISTINCT p.code) FILTER (WHERE p.code IS NOT NULL), '{}') AS permission_codes
                   FROM roles r
                   LEFT JOIN role_permissions rp ON rp.role_id = r.id
                   LEFT JOIN permissions p ON p.id = rp.permission_id
                   WHERE r.deleted_at IS NULL
                   GROUP BY r.id ORDER BY r.code"#,
            )
            .fetch_all(&self.pool)
            .await
            .map_err(db_error)?;
            rows.iter()
                .map(|row| {
                    Ok(RoleRecord {
                        id: row.try_get("id").map_err(db_error)?,
                        code: row.try_get("code").map_err(db_error)?,
                        name: row.try_get("name").map_err(db_error)?,
                        description: row.try_get("description").map_err(db_error)?,
                        is_system: row.try_get("is_system").map_err(db_error)?,
                        is_active: row.try_get("is_active").map_err(db_error)?,
                        permission_codes: row.try_get("permission_codes").map_err(db_error)?,
                    })
                })
                .collect()
        })
    }

    fn find_role_by_id(&self, id: Uuid) -> BoxFuture<'_, Result<Option<RoleRecord>, IamError>> {
        Box::pin(async move {
            let roles = self.list_roles().await?;
            Ok(roles.into_iter().find(|role| role.id == id))
        })
    }

    fn find_role_by_code(&self, code: &str) -> BoxFuture<'_, Result<Option<RoleRecord>, IamError>> {
        let code = code.to_string();
        Box::pin(async move {
            let roles = self.list_roles().await?;
            Ok(roles.into_iter().find(|role| role.code == code))
        })
    }

    fn create_role(
        &self,
        id: Uuid,
        input: &UpsertRoleInput,
        audit: AuditEvent,
    ) -> BoxFuture<'_, Result<RoleRecord, IamError>> {
        let input = input.clone();
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(db_error)?;
            sqlx::query(
                "INSERT INTO roles (id, code, name, description, is_active) VALUES ($1, $2, $3, $4, $5)",
            )
            .bind(id)
            .bind(input.code.trim())
            .bind(input.name.trim())
            .bind(&input.description)
            .bind(input.is_active)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
            for permission_id in &input.permission_ids {
                sqlx::query("INSERT INTO role_permissions (role_id, permission_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
                    .bind(id)
                    .bind(permission_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(db_error)?;
            }
            append_audit_tx(&mut tx, audit).await?;
            tx.commit().await.map_err(db_error)?;
            self.find_role_by_id(id)
                .await?
                .ok_or_else(|| IamError::Internal("created role could not be reloaded".to_string()))
        })
    }

    fn update_role(
        &self,
        id: Uuid,
        input: &UpsertRoleInput,
        audit: AuditEvent,
    ) -> BoxFuture<'_, Result<RoleRecord, IamError>> {
        let input = input.clone();
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(db_error)?;
            let result = sqlx::query(
                "UPDATE roles SET code = $2, name = $3, description = $4, is_active = $5, updated_at = NOW() WHERE id = $1 AND deleted_at IS NULL",
            )
            .bind(id)
            .bind(input.code.trim())
            .bind(input.name.trim())
            .bind(&input.description)
            .bind(input.is_active)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
            if result.rows_affected() == 0 {
                return Err(IamError::NotFound("role not found".to_string()));
            }
            sqlx::query("DELETE FROM role_permissions WHERE role_id = $1")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
            for permission_id in &input.permission_ids {
                sqlx::query("INSERT INTO role_permissions (role_id, permission_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
                    .bind(id)
                    .bind(permission_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(db_error)?;
            }
            // A role change invalidates the authorization snapshot and access
            // tokens in every affected session (Section 6.4 D).
            sqlx::query(
                "UPDATE refresh_tokens SET revoked_at = NOW() WHERE revoked_at IS NULL AND user_id IN (SELECT user_id FROM user_roles WHERE role_id = $1)",
            )
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
            sqlx::query(
                "UPDATE users SET session_version = session_version + 1, updated_at = NOW() WHERE id IN (SELECT user_id FROM user_roles WHERE role_id = $1)",
            )
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
            append_audit_tx(&mut tx, audit).await?;
            tx.commit().await.map_err(db_error)?;
            self.find_role_by_id(id)
                .await?
                .ok_or_else(|| IamError::NotFound("role not found".to_string()))
        })
    }

    fn soft_delete_role(&self, id: Uuid, audit: AuditEvent) -> BoxFuture<'_, Result<(), IamError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(db_error)?;
            let result = sqlx::query(
                "UPDATE roles SET is_active = FALSE, deleted_at = NOW(), updated_at = NOW() WHERE id = $1 AND deleted_at IS NULL AND is_system = FALSE",
            )
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
            if result.rows_affected() == 0 {
                return Err(IamError::NotFound(
                    "role not found or system role cannot be deleted".to_string(),
                ));
            }
            sqlx::query(
                "UPDATE refresh_tokens SET revoked_at = NOW() WHERE revoked_at IS NULL AND user_id IN (SELECT user_id FROM user_roles WHERE role_id = $1)",
            )
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
            sqlx::query(
                "UPDATE users SET session_version = session_version + 1, updated_at = NOW() WHERE id IN (SELECT user_id FROM user_roles WHERE role_id = $1)",
            )
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
            append_audit_tx(&mut tx, audit).await?;
            tx.commit().await.map_err(db_error)?;
            Ok(())
        })
    }

    fn list_permissions(&self) -> BoxFuture<'_, Result<Vec<PermissionRecord>, IamError>> {
        Box::pin(async move {
            let rows = sqlx::query(
                "SELECT id, code, name, description, resource, action FROM permissions ORDER BY code",
            )
            .fetch_all(&self.pool)
            .await
            .map_err(db_error)?;
            rows.iter()
                .map(|row| {
                    Ok(PermissionRecord {
                        id: row.try_get("id").map_err(db_error)?,
                        code: row.try_get("code").map_err(db_error)?,
                        name: row.try_get("name").map_err(db_error)?,
                        description: row.try_get("description").map_err(db_error)?,
                        resource: row.try_get("resource").map_err(db_error)?,
                        action: row.try_get("action").map_err(db_error)?,
                    })
                })
                .collect()
        })
    }

    fn list_approval_matrices(&self) -> BoxFuture<'_, Result<Vec<ApprovalMatrixRecord>, IamError>> {
        Box::pin(async move {
            let rows = sqlx::query(
                "SELECT id, document_type, maker_role_codes, checker_role_codes, requires_apj, requires_mfa, description, is_active FROM approval_matrices WHERE deleted_at IS NULL ORDER BY document_type",
            )
            .fetch_all(&self.pool)
            .await
            .map_err(db_error)?;
            rows.iter().map(row_to_matrix).collect()
        })
    }

    fn find_approval_matrix_by_id(
        &self,
        id: Uuid,
    ) -> BoxFuture<'_, Result<Option<ApprovalMatrixRecord>, IamError>> {
        Box::pin(async move {
            let row = sqlx::query(
                "SELECT id, document_type, maker_role_codes, checker_role_codes, requires_apj, requires_mfa, description, is_active FROM approval_matrices WHERE id = $1 AND deleted_at IS NULL",
            )
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_error)?;
            row.as_ref().map(row_to_matrix).transpose()
        })
    }

    fn find_approval_matrix_by_document_type(
        &self,
        document_type: &str,
    ) -> BoxFuture<'_, Result<Option<ApprovalMatrixRecord>, IamError>> {
        let document_type = document_type.to_string();
        Box::pin(async move {
            let row = sqlx::query(
                "SELECT id, document_type, maker_role_codes, checker_role_codes, requires_apj, requires_mfa, description, is_active FROM approval_matrices WHERE document_type = $1 AND deleted_at IS NULL",
            )
            .bind(&document_type)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_error)?;
            row.as_ref().map(row_to_matrix).transpose()
        })
    }

    fn create_approval_matrix(
        &self,
        id: Uuid,
        input: &UpsertApprovalMatrixInput,
        created_by: Option<Uuid>,
        audit: AuditEvent,
    ) -> BoxFuture<'_, Result<ApprovalMatrixRecord, IamError>> {
        let input = input.clone();
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(db_error)?;
            let row = sqlx::query(
                "INSERT INTO approval_matrices (id, document_type, maker_role_codes, checker_role_codes, requires_apj, requires_mfa, description, is_active, created_by) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id, document_type, maker_role_codes, checker_role_codes, requires_apj, requires_mfa, description, is_active",
            )
            .bind(id)
            .bind(input.document_type.trim())
            .bind(&input.maker_role_codes)
            .bind(&input.checker_role_codes)
            .bind(input.requires_apj)
            .bind(input.requires_mfa)
            .bind(&input.description)
            .bind(input.is_active)
            .bind(created_by)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
            let matrix = row_to_matrix(&row)?;
            append_audit_tx(&mut tx, audit).await?;
            tx.commit().await.map_err(db_error)?;
            Ok(matrix)
        })
    }

    fn update_approval_matrix(
        &self,
        id: Uuid,
        input: &UpsertApprovalMatrixInput,
        audit: AuditEvent,
    ) -> BoxFuture<'_, Result<ApprovalMatrixRecord, IamError>> {
        let input = input.clone();
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(db_error)?;
            let row = sqlx::query(
                "UPDATE approval_matrices SET document_type = $2, maker_role_codes = $3, checker_role_codes = $4, requires_apj = $5, requires_mfa = $6, description = $7, is_active = $8, updated_at = NOW() WHERE id = $1 AND deleted_at IS NULL RETURNING id, document_type, maker_role_codes, checker_role_codes, requires_apj, requires_mfa, description, is_active",
            )
            .bind(id)
            .bind(input.document_type.trim())
            .bind(&input.maker_role_codes)
            .bind(&input.checker_role_codes)
            .bind(input.requires_apj)
            .bind(input.requires_mfa)
            .bind(&input.description)
            .bind(input.is_active)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?
            .ok_or_else(|| IamError::NotFound("approval matrix not found".to_string()))?;
            let matrix = row_to_matrix(&row)?;
            append_audit_tx(&mut tx, audit).await?;
            tx.commit().await.map_err(db_error)?;
            Ok(matrix)
        })
    }

    fn soft_delete_approval_matrix(
        &self,
        id: Uuid,
        audit: AuditEvent,
    ) -> BoxFuture<'_, Result<(), IamError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(db_error)?;
            let result = sqlx::query(
                "UPDATE approval_matrices SET is_active = FALSE, deleted_at = NOW(), updated_at = NOW() WHERE id = $1 AND deleted_at IS NULL",
            )
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
            if result.rows_affected() == 0 {
                return Err(IamError::NotFound("approval matrix not found".to_string()));
            }
            append_audit_tx(&mut tx, audit).await?;
            tx.commit().await.map_err(db_error)?;
            Ok(())
        })
    }

    fn store_refresh_token(
        &self,
        user_id: Uuid,
        family_id: Uuid,
        token_hash: &str,
        expires_at: DateTime<Utc>,
        mfa_verified: bool,
    ) -> BoxFuture<'_, Result<Uuid, IamError>> {
        let token_hash = token_hash.to_string();
        Box::pin(async move {
            let row = sqlx::query(
                "INSERT INTO refresh_tokens (user_id, family_id, token_hash, expires_at, mfa_verified) VALUES ($1, $2, $3, $4, $5) RETURNING id",
            )
            .bind(user_id)
            .bind(family_id)
            .bind(&token_hash)
            .bind(expires_at)
            .bind(mfa_verified)
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)?;
            row.try_get("id").map_err(db_error)
        })
    }

    fn find_refresh_token_by_hash(
        &self,
        token_hash: &str,
    ) -> BoxFuture<'_, Result<Option<RefreshTokenRecord>, IamError>> {
        let token_hash = token_hash.to_string();
        Box::pin(async move {
            let row = sqlx::query(
                "SELECT id, user_id, family_id, token_hash, expires_at, revoked_at, replaced_by_id, mfa_verified FROM refresh_tokens WHERE token_hash = $1",
            )
            .bind(&token_hash)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_error)?;
            row.as_ref()
                .map(|row| {
                    Ok(RefreshTokenRecord {
                        id: row.try_get("id").map_err(db_error)?,
                        user_id: row.try_get("user_id").map_err(db_error)?,
                        family_id: row.try_get("family_id").map_err(db_error)?,
                        token_hash: row.try_get("token_hash").map_err(db_error)?,
                        expires_at: row.try_get("expires_at").map_err(db_error)?,
                        revoked_at: row.try_get("revoked_at").map_err(db_error)?,
                        replaced_by_id: row.try_get("replaced_by_id").map_err(db_error)?,
                        mfa_verified: row.try_get("mfa_verified").map_err(db_error)?,
                    })
                })
                .transpose()
        })
    }

    fn rotate_refresh_token(
        &self,
        old_token_hash: &str,
        new_token_hash: &str,
        new_expires_at: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<RefreshRotation, IamError>> {
        let old_token_hash = old_token_hash.to_string();
        let new_token_hash = new_token_hash.to_string();
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(db_error)?;
            let row = sqlx::query(
                "SELECT id, user_id, family_id, expires_at, revoked_at, mfa_verified FROM refresh_tokens WHERE token_hash = $1 FOR UPDATE",
            )
            .bind(&old_token_hash)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?;
            let Some(row) = row else {
                tx.rollback().await.map_err(db_error)?;
                return Ok(RefreshRotation::Invalid);
            };
            let id: Uuid = row.try_get("id").map_err(db_error)?;
            let user_id: Uuid = row.try_get("user_id").map_err(db_error)?;
            let family_id: Uuid = row.try_get("family_id").map_err(db_error)?;
            let expires_at: DateTime<Utc> = row.try_get("expires_at").map_err(db_error)?;
            let revoked_at: Option<DateTime<Utc>> = row.try_get("revoked_at").map_err(db_error)?;
            let mfa_verified: bool = row.try_get("mfa_verified").map_err(db_error)?;
            if revoked_at.is_some() {
                sqlx::query(
                    "UPDATE refresh_tokens SET revoked_at = NOW() WHERE family_id = $1 AND revoked_at IS NULL",
                )
                .bind(family_id)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
                tx.commit().await.map_err(db_error)?;
                return Ok(RefreshRotation::Reused { user_id, family_id });
            }
            if expires_at <= Utc::now() {
                tx.rollback().await.map_err(db_error)?;
                return Ok(RefreshRotation::Invalid);
            }
            let new_id = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO refresh_tokens (id, user_id, family_id, token_hash, expires_at, mfa_verified) VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(new_id)
            .bind(user_id)
            .bind(family_id)
            .bind(&new_token_hash)
            .bind(new_expires_at)
            .bind(mfa_verified)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
            sqlx::query(
                "UPDATE refresh_tokens SET revoked_at = NOW(), replaced_by_id = $2 WHERE id = $1",
            )
            .bind(id)
            .bind(new_id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
            tx.commit().await.map_err(db_error)?;
            Ok(RefreshRotation::Rotated {
                user_id,
                family_id,
                mfa_verified,
            })
        })
    }

    fn revoke_refresh_family(&self, family_id: Uuid) -> BoxFuture<'_, Result<(), IamError>> {
        Box::pin(async move {
            sqlx::query(
                "UPDATE refresh_tokens SET revoked_at = NOW() WHERE family_id = $1 AND revoked_at IS NULL",
            )
            .bind(family_id)
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
            Ok(())
        })
    }

    fn get_mfa(&self, user_id: Uuid) -> BoxFuture<'_, Result<Option<MfaRecord>, IamError>> {
        Box::pin(async move {
            let row =
                sqlx::query("SELECT user_id, secret, is_enabled FROM user_mfa WHERE user_id = $1")
                    .bind(user_id)
                    .fetch_optional(&self.pool)
                    .await
                    .map_err(db_error)?;
            row.as_ref()
                .map(|row| {
                    Ok(MfaRecord {
                        user_id: row.try_get("user_id").map_err(db_error)?,
                        secret: row.try_get("secret").map_err(db_error)?,
                        is_enabled: row.try_get("is_enabled").map_err(db_error)?,
                    })
                })
                .transpose()
        })
    }

    fn upsert_mfa(
        &self,
        user_id: Uuid,
        secret: &str,
        is_enabled: bool,
        audit: AuditEvent,
    ) -> BoxFuture<'_, Result<(), IamError>> {
        let secret = secret.to_string();
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(db_error)?;
            sqlx::query(
                r#"INSERT INTO user_mfa (user_id, secret, is_enabled, confirmed_at)
                   VALUES ($1, $2, $3, CASE WHEN $3 THEN NOW() ELSE NULL END)
                   ON CONFLICT (user_id) DO UPDATE SET secret = EXCLUDED.secret,
                       is_enabled = EXCLUDED.is_enabled,
                       confirmed_at = CASE WHEN EXCLUDED.is_enabled THEN NOW() ELSE user_mfa.confirmed_at END,
                       updated_at = NOW()"#,
            )
            .bind(user_id)
            .bind(&secret)
            .bind(is_enabled)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
            append_audit_tx(&mut tx, audit).await?;
            tx.commit().await.map_err(db_error)?;
            Ok(())
        })
    }

    fn delete_mfa(&self, user_id: Uuid, audit: AuditEvent) -> BoxFuture<'_, Result<(), IamError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(db_error)?;
            sqlx::query("DELETE FROM user_mfa WHERE user_id = $1")
                .bind(user_id)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
            sqlx::query(
                "UPDATE users SET session_version = session_version + 1, updated_at = NOW() WHERE id = $1",
            )
            .bind(user_id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
            sqlx::query(
                "UPDATE refresh_tokens SET revoked_at = NOW() WHERE user_id = $1 AND revoked_at IS NULL",
            )
            .bind(user_id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
            append_audit_tx(&mut tx, audit).await?;
            tx.commit().await.map_err(db_error)?;
            Ok(())
        })
    }

    fn create_mfa_challenge(
        &self,
        jti: Uuid,
        user_id: Uuid,
        expires_at: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<(), IamError>> {
        Box::pin(async move {
            sqlx::query(
                "DELETE FROM mfa_challenges WHERE expires_at < NOW() - INTERVAL '1 day' OR used_at < NOW() - INTERVAL '1 day'",
            )
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
            sqlx::query(
                "INSERT INTO mfa_challenges (jti, user_id, expires_at) VALUES ($1, $2, $3)",
            )
            .bind(jti)
            .bind(user_id)
            .bind(expires_at)
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
            Ok(())
        })
    }

    fn consume_mfa_challenge(
        &self,
        jti: Uuid,
        user_id: Uuid,
    ) -> BoxFuture<'_, Result<bool, IamError>> {
        Box::pin(async move {
            let result = sqlx::query(
                "UPDATE mfa_challenges SET used_at = NOW() WHERE jti = $1 AND user_id = $2 AND used_at IS NULL AND expires_at > NOW()",
            )
            .bind(jti)
            .bind(user_id)
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
            Ok(result.rows_affected() == 1)
        })
    }

    fn consume_totp_step(&self, user_id: Uuid, step: i64) -> BoxFuture<'_, Result<bool, IamError>> {
        Box::pin(async move {
            let row = sqlx::query(
                "UPDATE user_mfa SET last_totp_step = $2 WHERE user_id = $1 AND last_totp_step < $2 RETURNING user_id",
            )
            .bind(user_id)
            .bind(step)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_error)?;
            Ok(row.is_some())
        })
    }

    fn append_audit(&self, event: AuditEvent) -> BoxFuture<'_, Result<AuditEntryRecord, IamError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(db_error)?;
            let entry = append_audit_tx(&mut tx, event).await?;
            tx.commit().await.map_err(db_error)?;
            Ok(entry)
        })
    }

    fn list_audit(
        &self,
        page: u64,
        per_page: u64,
        branch_filter: Option<Vec<Uuid>>,
        own_user_id: Uuid,
    ) -> BoxFuture<'_, Result<(Vec<AuditEntryRecord>, u64), IamError>> {
        Box::pin(async move {
            let offset = (page.saturating_sub(1) * per_page) as i64;
            let (rows, total_row) = match &branch_filter {
                Some(branches) => {
                    let rows = sqlx::query(
                        "SELECT sequence_no, request_id, actor_user_id, actor_username, actor_roles, action, entity_type, entity_id, branch_id, before_value, after_value, reason, prev_hash, entry_hash, created_at FROM audit_logs WHERE (actor_user_id = $3 OR branch_id = ANY($1)) ORDER BY sequence_no DESC LIMIT $2 OFFSET $4",
                    )
                    .bind(branches)
                    .bind(per_page as i64)
                    .bind(own_user_id)
                    .bind(offset)
                    .fetch_all(&self.pool)
                    .await
                    .map_err(db_error)?;
                    let total_row = sqlx::query(
                        "SELECT COUNT(*) AS total FROM audit_logs WHERE (actor_user_id = $2 OR branch_id = ANY($1))",
                    )
                    .bind(branches)
                    .bind(own_user_id)
                    .fetch_one(&self.pool)
                    .await
                    .map_err(db_error)?;
                    (rows, total_row)
                }
                None => {
                    let rows = sqlx::query(
                        "SELECT sequence_no, request_id, actor_user_id, actor_username, actor_roles, action, entity_type, entity_id, branch_id, before_value, after_value, reason, prev_hash, entry_hash, created_at FROM audit_logs ORDER BY sequence_no DESC LIMIT $1 OFFSET $2",
                    )
                    .bind(per_page as i64)
                    .bind(offset)
                    .fetch_all(&self.pool)
                    .await
                    .map_err(db_error)?;
                    let total_row = sqlx::query("SELECT COUNT(*) AS total FROM audit_logs")
                        .fetch_one(&self.pool)
                        .await
                        .map_err(db_error)?;
                    (rows, total_row)
                }
            };
            let total: i64 = total_row.try_get("total").map_err(db_error)?;
            let entries = rows
                .iter()
                .map(row_to_audit)
                .collect::<Result<Vec<_>, _>>()?;
            Ok((entries, total as u64))
        })
    }

    fn list_audit_chain(&self) -> BoxFuture<'_, Result<Vec<AuditEntryRecord>, IamError>> {
        Box::pin(async move {
            let rows = sqlx::query(
                "SELECT sequence_no, request_id, actor_user_id, actor_username, actor_roles, action, entity_type, entity_id, branch_id, before_value, after_value, reason, prev_hash, entry_hash, created_at FROM audit_logs ORDER BY sequence_no ASC",
            )
            .fetch_all(&self.pool)
            .await
            .map_err(db_error)?;
            rows.iter().map(row_to_audit).collect()
        })
    }

    fn latest_audit_checkpoint(
        &self,
    ) -> BoxFuture<'_, Result<Option<AuditCheckpointRecord>, IamError>> {
        Box::pin(async move {
            let row = sqlx::query(
                "SELECT from_sequence, to_sequence, checkpoint_hash, entry_count, signature FROM audit_checkpoints ORDER BY to_sequence DESC, created_at DESC LIMIT 1",
            )
            .fetch_optional(&self.pool)
            .await
            .map_err(db_error)?;
            row.map(|row| {
                Ok(AuditCheckpointRecord {
                    from_sequence: row.try_get("from_sequence").map_err(db_error)?,
                    to_sequence: row.try_get("to_sequence").map_err(db_error)?,
                    checkpoint_hash: row.try_get("checkpoint_hash").map_err(db_error)?,
                    entry_count: row.try_get("entry_count").map_err(db_error)?,
                    signature: row.try_get("signature").map_err(db_error)?,
                })
            })
            .transpose()
        })
    }

    fn create_audit_checkpoint(
        &self,
        from_sequence: i64,
        to_sequence: i64,
        checkpoint_hash: &str,
        entry_count: i64,
        signature: &str,
        created_by: Option<Uuid>,
    ) -> BoxFuture<'_, Result<(), IamError>> {
        let checkpoint_hash = checkpoint_hash.to_string();
        let signature = signature.to_string();
        Box::pin(async move {
            sqlx::query(
                "INSERT INTO audit_checkpoints (from_sequence, to_sequence, checkpoint_hash, entry_count, signature, created_by) VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(from_sequence)
            .bind(to_sequence)
            .bind(&checkpoint_hash)
            .bind(entry_count)
            .bind(&signature)
            .bind(created_by)
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
            Ok(())
        })
    }

    fn begin_idempotency(
        &self,
        user_id: Uuid,
        operation: &str,
        key: &str,
        payload_hash: &str,
    ) -> BoxFuture<'_, Result<IdempotencyBegin, IamError>> {
        let operation = operation.to_string();
        let key = key.to_string();
        let payload_hash = payload_hash.to_string();
        Box::pin(async move {
            let inserted = sqlx::query(
                r#"INSERT INTO idempotency_records (idempotency_key, user_id, operation, payload_hash, status)
                   VALUES ($1, $2, $3, $4, 'in_progress')
                   ON CONFLICT (user_id, operation, idempotency_key) DO NOTHING
                   RETURNING id, payload_hash, status, response_status, response_body"#,
            )
            .bind(&key)
            .bind(user_id)
            .bind(&operation)
            .bind(&payload_hash)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_error)?;
            if let Some(row) = &inserted {
                let id: Uuid = row.try_get("id").map_err(db_error)?;
                return Ok(IdempotencyBegin::Started(id));
            }
            let existing = sqlx::query(
                "SELECT id, payload_hash, status, response_status, response_body, locked_until FROM idempotency_records WHERE user_id = $1 AND operation = $2 AND idempotency_key = $3",
            )
            .bind(user_id)
            .bind(&operation)
            .bind(&key)
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)?;
            let record = IdempotencyRecord {
                id: existing.try_get("id").map_err(db_error)?,
                payload_hash: existing.try_get("payload_hash").map_err(db_error)?,
                status: existing.try_get("status").map_err(db_error)?,
                response_status: existing.try_get("response_status").map_err(db_error)?,
                response_body: existing.try_get("response_body").map_err(db_error)?,
            };
            let locked_until: DateTime<Utc> = existing.try_get("locked_until").map_err(db_error)?;
            if record.payload_hash != payload_hash {
                return Ok(IdempotencyBegin::Conflict);
            }
            if record.status == "completed" {
                return Ok(IdempotencyBegin::Replay(record));
            }
            let lease_expired = record.status == "failed" || locked_until <= Utc::now();
            if lease_expired {
                let taken = sqlx::query(
                    "UPDATE idempotency_records SET status = 'in_progress', locked_until = NOW() + INTERVAL '2 minutes', response_status = NULL, response_body = NULL, updated_at = NOW() WHERE id = $1 AND status <> 'completed' AND (status = 'failed' OR locked_until <= NOW()) RETURNING id",
                )
                .bind(record.id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_error)?;
                if taken.is_some() {
                    return Ok(IdempotencyBegin::Started(record.id));
                }
            }
            // Same payload but another request still holds the lease.
            Ok(IdempotencyBegin::Conflict)
        })
    }

    fn complete_idempotency(
        &self,
        id: Uuid,
        response_status: i32,
        response_body: Value,
    ) -> BoxFuture<'_, Result<(), IamError>> {
        Box::pin(async move {
            sqlx::query(
                "UPDATE idempotency_records SET status = 'completed', response_status = $2, response_body = $3, updated_at = NOW() WHERE id = $1",
            )
            .bind(id)
            .bind(response_status)
            .bind(&response_body)
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
            Ok(())
        })
    }

    fn abort_idempotency(&self, id: Uuid) -> BoxFuture<'_, Result<(), IamError>> {
        Box::pin(async move {
            sqlx::query(
                "UPDATE idempotency_records SET status = 'failed', updated_at = NOW() WHERE id = $1 AND status = 'in_progress'",
            )
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
            Ok(())
        })
    }
}

fn row_to_matrix(row: &sqlx::postgres::PgRow) -> Result<ApprovalMatrixRecord, IamError> {
    Ok(ApprovalMatrixRecord {
        id: row.try_get("id").map_err(db_error)?,
        document_type: row.try_get("document_type").map_err(db_error)?,
        maker_role_codes: row.try_get("maker_role_codes").map_err(db_error)?,
        checker_role_codes: row.try_get("checker_role_codes").map_err(db_error)?,
        requires_apj: row.try_get("requires_apj").map_err(db_error)?,
        requires_mfa: row.try_get("requires_mfa").map_err(db_error)?,
        description: row.try_get("description").map_err(db_error)?,
        is_active: row.try_get("is_active").map_err(db_error)?,
    })
}

fn row_to_audit(row: &sqlx::postgres::PgRow) -> Result<AuditEntryRecord, IamError> {
    Ok(AuditEntryRecord {
        sequence_no: row.try_get("sequence_no").map_err(db_error)?,
        request_id: row.try_get("request_id").map_err(db_error)?,
        actor_user_id: row.try_get("actor_user_id").map_err(db_error)?,
        actor_username: row.try_get("actor_username").map_err(db_error)?,
        actor_roles: row.try_get("actor_roles").map_err(db_error)?,
        action: row.try_get("action").map_err(db_error)?,
        entity_type: row.try_get("entity_type").map_err(db_error)?,
        entity_id: row.try_get("entity_id").map_err(db_error)?,
        branch_id: row.try_get("branch_id").map_err(db_error)?,
        before_value: row.try_get("before_value").map_err(db_error)?,
        after_value: row.try_get("after_value").map_err(db_error)?,
        reason: row.try_get("reason").map_err(db_error)?,
        prev_hash: row.try_get("prev_hash").map_err(db_error)?,
        entry_hash: row.try_get("entry_hash").map_err(db_error)?,
        created_at: row.try_get("created_at").map_err(db_error)?,
    })
}

/// Seeds the initial super admin from environment variables (Q10).
///
/// No default password exists in code: when the seed variables are absent or
/// the user already exists, this is a no-op. The password is Argon2id-hashed.
pub async fn seed_super_admin(
    pool: &PgPool,
    username: Option<&str>,
    email: Option<&str>,
    password: Option<&str>,
) -> Result<bool, IamError> {
    let (Some(username), Some(password)) = (username, password) else {
        return Ok(false);
    };
    if username.trim().is_empty() || password.is_empty() {
        return Ok(false);
    }
    let repository = SqlxIamRepository::new(pool.clone());
    use super::application::IamRepositoryPort as _;
    if repository.find_user_by_username(username).await?.is_some() {
        return Ok(false);
    }
    let role = repository
        .find_role_by_code("super_admin")
        .await?
        .ok_or_else(|| IamError::Internal("super_admin role is not seeded".to_string()))?;
    let hasher = Argon2PasswordHasher;
    use super::application::PasswordHasherPort as _;
    let password_hash = hasher.hash_password(password)?;
    let email = email.unwrap_or("superadmin@example.com");
    let user_id = Uuid::new_v4();
    let event = AuditEvent::new(None, "users.seed", None)
        .entity("users", user_id.to_string())
        .after(serde_json::json!({
            "username": username.trim(),
            "email": email.trim(),
            "roles": ["super_admin"],
        }));
    repository
        .create_user(
            user_id,
            &CreateUserInput {
                username: username.trim().to_string(),
                email: email.trim().to_string(),
                password: password.to_string(),
                full_name: "Super Admin".to_string(),
                role_ids: vec![role.id],
                branch_scopes: Vec::new(),
                warehouse_scopes: Vec::new(),
            },
            &password_hash,
            None,
            event,
        )
        .await?;
    Ok(true)
}
