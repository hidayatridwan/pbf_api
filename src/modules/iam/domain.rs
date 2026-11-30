//! Domain layer of the IAM module (Section 6.4 A).
//!
//! Pure values and rules only: no Axum, HTTP, SQLx, database, or repository
//! types. Password hashing, JWT signing, and persistence live in
//! infrastructure adapters behind application-layer ports.

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// Genesis `prev_hash` for the first audit entry (64 zero characters).
pub const GENESIS_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// Roles that must use MFA before approval or posting (Sections 6.4 D, 7.1).
pub const HIGH_RISK_ROLES: [&str; 3] = ["super_admin", "apj", "finance"];

/// Roles a branch administrator may assign. Everything else is deny by
/// default, including `admin_cabang` itself, to prevent lateral escalation.
pub const BRANCH_ADMIN_GRANTABLE_ROLES: [&str; 8] = [
    "sales",
    "sales_supervisor",
    "purchasing",
    "petugas_gudang",
    "kepala_gudang",
    "accounting",
    "hr",
    "pimpinan",
];

/// Roles whose holders may only be managed by a super admin.
pub const PROTECTED_ROLE_CODES: [&str; 4] = ["super_admin", "admin_cabang", "apj", "finance"];

/// Application roles seeded by the S0.3 migration (Section 11.1).
pub const SEEDED_ROLE_CODES: [&str; 12] = [
    "super_admin",
    "admin_cabang",
    "apj",
    "purchasing",
    "kepala_gudang",
    "petugas_gudang",
    "sales",
    "sales_supervisor",
    "finance",
    "accounting",
    "hr",
    "pimpinan",
];

/// Returns true when the role code is a high-risk role requiring MFA.
pub fn is_high_risk_role(role_code: &str) -> bool {
    HIGH_RISK_ROLES.contains(&role_code)
}

/// Returns true when any of the given roles is a high-risk role.
pub fn requires_mfa(role_codes: &[String]) -> bool {
    role_codes.iter().any(|code| is_high_risk_role(code))
}

/// Role grant matrix: deny by default, allow only the explicit owner.
pub fn role_may_be_granted(actor_roles: &[String], target_role_code: &str) -> bool {
    if actor_roles.iter().any(|role| role == "super_admin") {
        return true;
    }
    if actor_roles.iter().any(|role| role == "admin_cabang") {
        return BRANCH_ADMIN_GRANTABLE_ROLES.contains(&target_role_code);
    }
    false
}

/// True when a non-super-admin must not modify this role assignment.
pub fn is_protected_role(role_code: &str) -> bool {
    PROTECTED_ROLE_CODES.contains(&role_code)
}

/// Validates the minimum password policy (Section 7.1: at least 8 characters).
pub fn validate_password(password: &str) -> Result<(), String> {
    if password.chars().count() < 8 {
        return Err("password must be at least 8 characters".to_string());
    }
    Ok(())
}

/// A user together with its authorization projection.
#[derive(Debug, Clone, PartialEq)]
pub struct UserAggregate {
    pub id: Uuid,
    pub username: String,
    pub email: String,
    pub password_hash: String,
    pub full_name: String,
    pub is_active: bool,
    pub roles: Vec<String>,
    pub role_ids: Vec<Uuid>,
    pub permissions: Vec<String>,
    pub branch_scopes: Vec<Uuid>,
    pub warehouse_scopes: Vec<Uuid>,
    pub mfa_enabled: bool,
    pub session_version: i64,
    pub last_login_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

impl UserAggregate {
    /// Public projection without the password hash.
    pub fn public_profile(&self) -> UserProfile {
        UserProfile {
            id: self.id,
            username: self.username.clone(),
            email: self.email.clone(),
            full_name: self.full_name.clone(),
            is_active: self.is_active,
            roles: self.roles.clone(),
            permissions: self.permissions.clone(),
            branch_scopes: self.branch_scopes.clone(),
            warehouse_scopes: self.warehouse_scopes.clone(),
            mfa_enabled: self.mfa_enabled,
            mfa_required: requires_mfa(&self.roles),
        }
    }
}

/// Public user profile returned by the API.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserProfile {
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

/// A role record.
#[derive(Debug, Clone, PartialEq)]
pub struct RoleRecord {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    pub description: Option<String>,
    pub is_system: bool,
    pub is_active: bool,
    pub permission_codes: Vec<String>,
}

/// A permission record.
#[derive(Debug, Clone, PartialEq)]
pub struct PermissionRecord {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    pub description: Option<String>,
    pub resource: String,
    pub action: String,
}

/// A maker-checker matrix row (`approval_matrices`).
#[derive(Debug, Clone, PartialEq)]
pub struct ApprovalMatrixRecord {
    pub id: Uuid,
    pub document_type: String,
    pub maker_role_codes: Vec<String>,
    pub checker_role_codes: Vec<String>,
    pub requires_apj: bool,
    pub requires_mfa: bool,
    pub description: Option<String>,
    pub is_active: bool,
}

/// Decision produced by maker-checker evaluation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MakerCheckerDecision {
    pub allowed: bool,
    pub reason: String,
}

/// Evaluates maker-checker and segregation of duties (Q1, Section 6.4 D).
///
/// The maker can never approve their own document; the checker must hold a
/// checker role for the document type, an `apj` role when the matrix requires
/// it, and an MFA-verified session when the matrix requires MFA.
pub fn evaluate_maker_checker(
    matrix: &ApprovalMatrixRecord,
    maker_user_id: Uuid,
    maker_roles: &[String],
    checker_user_id: Uuid,
    checker_roles: &[String],
    checker_mfa_verified: bool,
) -> MakerCheckerDecision {
    if maker_user_id == checker_user_id {
        return MakerCheckerDecision {
            allowed: false,
            reason: "maker cannot approve their own document".to_string(),
        };
    }
    if !matrix.is_active {
        return MakerCheckerDecision {
            allowed: false,
            reason: "approval matrix is inactive".to_string(),
        };
    }
    if !maker_roles
        .iter()
        .any(|role| matrix.maker_role_codes.contains(role))
    {
        return MakerCheckerDecision {
            allowed: false,
            reason: "maker does not hold a maker role for this document type".to_string(),
        };
    }
    if !checker_roles
        .iter()
        .any(|role| matrix.checker_role_codes.contains(role))
    {
        return MakerCheckerDecision {
            allowed: false,
            reason: "checker role is not allowed for this document type".to_string(),
        };
    }
    if matrix.requires_apj && !checker_roles.iter().any(|role| role == "apj") {
        return MakerCheckerDecision {
            allowed: false,
            reason: "this document type requires APJ approval".to_string(),
        };
    }
    if matrix.requires_mfa && !checker_mfa_verified {
        return MakerCheckerDecision {
            allowed: false,
            reason: "this document type requires an MFA-verified session".to_string(),
        };
    }
    MakerCheckerDecision {
        allowed: true,
        reason: "approval allowed".to_string(),
    }
}

/// Returns true when `granted` covers the required permission code.
///
/// `super_admin` is handled by the caller; here exact matches, `*`, and
/// resource wildcards such as `users.*` are honoured.
pub fn permission_granted(granted: &[String], required: &str) -> bool {
    granted.iter().any(|code| {
        code == required
            || code == "*"
            || code
                .strip_suffix(".*")
                .is_some_and(|resource| required.starts_with(&format!("{resource}.")))
    })
}

/// Claims carried by an access token (and, with `token_type = "mfa_challenge"`,
/// by the short-lived MFA challenge token).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccessTokenClaims {
    pub sub: String,
    pub username: String,
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub branch_scopes: Vec<Uuid>,
    #[serde(default)]
    pub warehouse_scopes: Vec<Uuid>,
    #[serde(default)]
    pub mfa_verified: bool,
    #[serde(default)]
    pub session_version: i64,
    pub token_type: String,
    pub iss: String,
    pub aud: String,
    pub jti: String,
    pub exp: i64,
    pub iat: i64,
}

/// A stored refresh-token row. Only the SHA-256 hash is ever persisted.
#[derive(Debug, Clone, PartialEq)]
pub struct RefreshTokenRecord {
    pub id: Uuid,
    pub user_id: Uuid,
    pub family_id: Uuid,
    pub token_hash: String,
    pub expires_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub replaced_by_id: Option<Uuid>,
    pub mfa_verified: bool,
}

/// An audit-log row in hash-chain order.
#[derive(Debug, Clone, PartialEq)]
pub struct AuditEntryRecord {
    pub sequence_no: i64,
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
    pub prev_hash: String,
    pub entry_hash: String,
    pub created_at: DateTime<Utc>,
}

/// The newest audit checkpoint used to detect tail truncation.
#[derive(Debug, Clone, PartialEq)]
pub struct AuditCheckpointRecord {
    pub from_sequence: i64,
    pub to_sequence: i64,
    pub checkpoint_hash: String,
    pub entry_count: i64,
    pub signature: Option<String>,
}

/// Canonical payload hashed into `entry_hash` (Section 6.4 D).
///
/// The field order is fixed so the writer and the verifier always hash the
/// exact same bytes for the same logical entry. `branch_id` is intentionally
/// outside the hash so audit rows written by S0.3 remain verifiable after the
/// S0.3.1 migration; it is used only for scoped reads.
pub fn canonical_audit_payload(entry: &AuditEntryRecord) -> String {
    let json_or_null = |value: &Option<Value>| match value {
        Some(value) => serde_json::to_string(value).unwrap_or_else(|_| "null".to_string()),
        None => "null".to_string(),
    };
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        entry.sequence_no,
        entry.request_id.clone().unwrap_or_default(),
        entry
            .actor_user_id
            .map(|id| id.to_string())
            .unwrap_or_default(),
        entry.actor_username.clone().unwrap_or_default(),
        entry.actor_roles.join(","),
        entry.action,
        entry.entity_type.clone().unwrap_or_default(),
        entry.entity_id.clone().unwrap_or_default(),
        json_or_null(&entry.before_value),
        json_or_null(&entry.after_value),
        entry.reason.clone().unwrap_or_default(),
        entry
            .created_at
            .to_rfc3339_opts(SecondsFormat::Micros, true),
    )
}

/// Computes `entry_hash = SHA256(prev_hash || canonical_payload)` as hex.
pub fn compute_entry_hash(prev_hash: &str, canonical_payload: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(prev_hash.as_bytes());
    hasher.update(canonical_payload.as_bytes());
    hex::encode(hasher.finalize())
}

/// Verifies a whole chain in sequence order. Returns the first invalid
/// sequence number, if any.
pub fn first_invalid_sequence(entries: &[AuditEntryRecord]) -> Option<i64> {
    let mut expected_prev = GENESIS_HASH.to_string();
    for (index, entry) in entries.iter().enumerate() {
        let expected_sequence = index as i64 + 1;
        if entry.sequence_no != expected_sequence || entry.prev_hash != expected_prev {
            return Some(entry.sequence_no);
        }
        let recomputed = compute_entry_hash(&entry.prev_hash, &canonical_audit_payload(entry));
        if recomputed != entry.entry_hash {
            return Some(entry.sequence_no);
        }
        expected_prev = entry.entry_hash.clone();
    }
    None
}

/// SHA-256 hex of a raw secret token or request payload.
pub fn sha256_hex(raw: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(raw.as_bytes());
    hex::encode(hasher.finalize())
}

/// Keyed hash for idempotency payloads so request bodies containing
/// credentials are not exposed to offline guessing if the database leaks.
pub fn hmac_sha256_hex(key: &[u8], data: &str) -> String {
    use hmac::{Hmac, Mac};
    type HmacSha256 = Hmac<Sha256>;
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(data.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

// ---------------------------------------------------------------------------
// TOTP (RFC 6238, HMAC-SHA1, 30-second step, 6 digits)
// ---------------------------------------------------------------------------

const BASE32_ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// Encodes bytes as RFC 4648 base32 without padding (TOTP secret format).
pub fn base32_encode(bytes: &[u8]) -> String {
    let mut output = String::new();
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;
    for byte in bytes {
        buffer = (buffer << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            output.push(BASE32_ALPHABET[((buffer >> bits) & 0x1f) as usize] as char);
        }
    }
    if bits > 0 {
        output.push(BASE32_ALPHABET[((buffer << (5 - bits)) & 0x1f) as usize] as char);
    }
    output
}

/// Decodes an RFC 4648 base32 secret (padding and whitespace tolerated).
pub fn base32_decode(raw: &str) -> Option<Vec<u8>> {
    let mut output = Vec::new();
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;
    for ch in raw.chars() {
        if ch == '=' || ch.is_whitespace() {
            continue;
        }
        let value = BASE32_ALPHABET
            .iter()
            .position(|c| *c == ch.to_ascii_uppercase() as u8)? as u32;
        buffer = (buffer << 5) | value;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            output.push(((buffer >> bits) & 0xff) as u8);
        }
    }
    Some(output)
}

/// Computes the 6-digit TOTP code for the given Unix timestamp.
pub fn totp_code_at(secret_bytes: &[u8], unix_timestamp: i64) -> String {
    use hmac::{Hmac, Mac};
    use sha1::Sha1;

    type HmacSha1 = Hmac<Sha1>;
    let counter = (unix_timestamp / 30).to_be_bytes();
    let mut mac = HmacSha1::new_from_slice(secret_bytes).expect("HMAC accepts any key length");
    mac.update(&counter);
    let digest = mac.finalize().into_bytes();
    let offset = (digest[digest.len() - 1] & 0x0f) as usize;
    let binary = (u32::from(digest[offset] & 0x7f) << 24)
        | (u32::from(digest[offset + 1]) << 16)
        | (u32::from(digest[offset + 2]) << 8)
        | u32::from(digest[offset + 3]);
    format!("{:06}", binary % 1_000_000)
}

/// Verifies a TOTP code and returns the matched time-step, or `None`.
pub fn verify_totp_step(secret_base32: &str, code: &str, unix_timestamp: i64) -> Option<i64> {
    let code = code.trim();
    if code.len() != 6 || !code.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let secret_bytes = base32_decode(secret_base32)?;
    [-30_i64, 0, 30]
        .iter()
        .find(|drift| totp_code_at(&secret_bytes, unix_timestamp + *drift) == code)
        .map(|drift| (unix_timestamp + drift) / 30)
}

/// Verifies a TOTP code against a base32 secret, allowing one step of drift.
pub fn verify_totp(secret_base32: &str, code: &str, unix_timestamp: i64) -> bool {
    verify_totp_step(secret_base32, code, unix_timestamp).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_high_risk_roles_require_mfa() {
        assert!(requires_mfa(&["apj".to_string()]));
        assert!(requires_mfa(&["sales".to_string(), "finance".to_string()]));
        assert!(!requires_mfa(&["sales".to_string()]));
    }

    #[test]
    fn test_password_policy_requires_eight_characters() {
        assert!(validate_password("short").is_err());
        assert!(validate_password("long-enough").is_ok());
    }

    #[test]
    fn test_maker_cannot_approve_own_document() {
        let matrix = ApprovalMatrixRecord {
            id: Uuid::new_v4(),
            document_type: "purchase_order".to_string(),
            maker_role_codes: vec!["purchasing".to_string()],
            checker_role_codes: vec!["apj".to_string()],
            requires_apj: true,
            requires_mfa: true,
            description: None,
            is_active: true,
        };
        let maker = Uuid::new_v4();
        let maker_roles = vec!["purchasing".to_string()];
        let decision = evaluate_maker_checker(
            &matrix,
            maker,
            &maker_roles,
            maker,
            &["apj".to_string()],
            true,
        );
        assert!(!decision.allowed);
        let checker = Uuid::new_v4();
        let decision = evaluate_maker_checker(
            &matrix,
            maker,
            &maker_roles,
            checker,
            &["apj".to_string()],
            false,
        );
        assert!(!decision.allowed, "MFA must be enforced: {decision:?}");
        let decision = evaluate_maker_checker(
            &matrix,
            maker,
            &maker_roles,
            checker,
            &["apj".to_string()],
            true,
        );
        assert!(decision.allowed);
        let decision = evaluate_maker_checker(
            &matrix,
            maker,
            &["sales".to_string()],
            checker,
            &["apj".to_string()],
            true,
        );
        assert!(
            !decision.allowed,
            "maker must hold a maker role: {decision:?}"
        );
    }

    #[test]
    fn test_role_grant_matrix_is_deny_by_default() {
        assert!(role_may_be_granted(
            &["super_admin".to_string()],
            "admin_cabang"
        ));
        assert!(role_may_be_granted(&["admin_cabang".to_string()], "sales"));
        assert!(!role_may_be_granted(
            &["admin_cabang".to_string()],
            "admin_cabang"
        ));
        assert!(!role_may_be_granted(&["admin_cabang".to_string()], "apj"));
        assert!(!role_may_be_granted(&["sales".to_string()], "sales"));
    }

    #[test]
    fn test_permission_granted_supports_wildcards() {
        let granted = vec!["users.*".to_string()];
        assert!(permission_granted(&granted, "users.read"));
        assert!(!permission_granted(&granted, "roles.read"));
        assert!(permission_granted(&["*".to_string()], "roles.read"));
    }

    #[test]
    fn test_hash_chain_detects_tampering() {
        let make_entry = |sequence_no: i64, prev_hash: &str, action: &str| {
            let mut entry = AuditEntryRecord {
                sequence_no,
                request_id: Some("req-1".to_string()),
                actor_user_id: None,
                actor_username: Some("superadmin".to_string()),
                actor_roles: vec!["super_admin".to_string()],
                action: action.to_string(),
                entity_type: Some("users".to_string()),
                entity_id: None,
                branch_id: None,
                before_value: None,
                after_value: None,
                reason: None,
                prev_hash: prev_hash.to_string(),
                entry_hash: String::new(),
                created_at: Utc::now(),
            };
            entry.entry_hash = compute_entry_hash(prev_hash, &canonical_audit_payload(&entry));
            entry
        };
        let first = make_entry(1, GENESIS_HASH, "auth.login");
        let second = make_entry(2, &first.entry_hash.clone(), "users.create");
        assert_eq!(
            first_invalid_sequence(&[first.clone(), second.clone()]),
            None
        );

        let mut tampered = second.clone();
        tampered.action = "users.delete".to_string();
        assert_eq!(first_invalid_sequence(&[first, tampered]), Some(2));
    }

    #[test]
    fn test_totp_round_trip_and_base32() {
        // RFC 6238 test secret: ASCII "12345678901234567890".
        let secret = base32_encode(b"12345678901234567890");
        assert_eq!(secret, "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
        assert_eq!(
            base32_decode(&secret).expect("decode"),
            b"12345678901234567890".to_vec()
        );
        // T=59s, SHA1, 8-digit RFC value 94287082 -> 6-digit truncation 287082.
        assert_eq!(totp_code_at(b"12345678901234567890", 59), "287082");
        assert!(verify_totp(&secret, "287082", 59));
        assert!(!verify_totp(&secret, "000000", 59));
    }
}
