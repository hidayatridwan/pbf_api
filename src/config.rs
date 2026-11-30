use std::env;
use std::net::SocketAddr;
use std::time::Duration;

use thiserror::Error;

/// Application runtime environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppEnvironment {
    Development,
    Staging,
    Production,
}

impl AppEnvironment {
    /// Returns true if the application is running in production mode.
    pub fn is_production(self) -> bool {
        matches!(self, Self::Production)
    }

    /// Returns the canonical lowercase name of the environment.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Development => "development",
            Self::Staging => "staging",
            Self::Production => "production",
        }
    }
}

/// Configuration loading errors.
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("missing required environment variable: {0}")]
    MissingVar(&'static str),

    #[error("invalid value for environment variable {key}: {reason}")]
    InvalidVar { key: &'static str, reason: String },
}

/// Strongly typed application configuration loaded from environment variables.
#[derive(Debug, Clone)]
pub struct AppConfig {
    pub env: AppEnvironment,
    pub host: String,
    pub port: u16,
    pub database_url: String,
    /// Privileged connection used only to apply migrations. Production must
    /// provide a different role from `database_url` (Section 6.4 D).
    pub migrator_database_url: Option<String>,
    pub database_max_connections: u32,
    pub database_min_connections: u32,
    pub database_acquire_timeout: Duration,
    /// Whether OpenAPI JSON and Swagger UI are exposed. Always false in production (Section 9.1).
    pub openapi_enabled: bool,
}

impl AppConfig {
    /// Loads application configuration from the process environment.
    pub fn from_env() -> Result<Self, ConfigError> {
        let env_raw = env::var("APP_ENV").unwrap_or_else(|_| "development".to_string());
        let app_env = match env_raw.trim().to_ascii_lowercase().as_str() {
            "development" | "dev" => AppEnvironment::Development,
            "staging" => AppEnvironment::Staging,
            "production" | "prod" => AppEnvironment::Production,
            other => {
                return Err(ConfigError::InvalidVar {
                    key: "APP_ENV",
                    reason: format!(
                        "unsupported environment '{other}', expected development|staging|production"
                    ),
                });
            }
        };

        let host = env::var("APP_HOST").unwrap_or_else(|_| "0.0.0.0".to_string());
        let port = parse_optional_u16("APP_PORT", 8080)?;

        let database_url = env::var("DATABASE_URL")
            .map_err(|_| ConfigError::MissingVar("DATABASE_URL"))?
            .trim()
            .to_string();

        if database_url.is_empty() {
            return Err(ConfigError::InvalidVar {
                key: "DATABASE_URL",
                reason: "must not be empty".to_string(),
            });
        }

        let database_max_connections = parse_optional_u32("DATABASE_MAX_CONNECTIONS", 20)?;
        let database_min_connections = parse_optional_u32("DATABASE_MIN_CONNECTIONS", 2)?;
        let acquire_timeout_secs = parse_optional_u64("DATABASE_ACQUIRE_TIMEOUT_SECS", 5)?;
        let migrator_database_url = env::var("MIGRATOR_DATABASE_URL")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        if app_env.is_production() && migrator_database_url.is_none() {
            return Err(ConfigError::MissingVar("MIGRATOR_DATABASE_URL"));
        }
        if app_env.is_production()
            && migrator_database_url.as_deref() == Some(database_url.as_str())
        {
            return Err(ConfigError::InvalidVar {
                key: "MIGRATOR_DATABASE_URL",
                reason: "production requires a migrator role distinct from the runtime role"
                    .to_string(),
            });
        }

        if database_max_connections == 0 || database_min_connections > database_max_connections {
            return Err(ConfigError::InvalidVar {
                key: "DATABASE_MAX_CONNECTIONS",
                reason: "max connections must be >= 1 and >= DATABASE_MIN_CONNECTIONS".to_string(),
            });
        }

        // OpenAPI/Swagger UI are non-production only (Sections 6.4 D and 9.1):
        // an explicit OPENAPI_ENABLED=true can never re-enable them in production.
        let openapi_requested = parse_optional_bool("OPENAPI_ENABLED", true)?;
        let openapi_enabled = openapi_requested && !app_env.is_production();

        Ok(Self {
            env: app_env,
            host,
            port,
            database_url,
            migrator_database_url,
            database_max_connections,
            database_min_connections,
            database_acquire_timeout: Duration::from_secs(acquire_timeout_secs),
            openapi_enabled,
        })
    }

    /// Resolves the socket address for binding the HTTP server.
    pub fn socket_addr(&self) -> Result<SocketAddr, ConfigError> {
        format!("{}:{}", self.host, self.port)
            .parse()
            .map_err(|err| ConfigError::InvalidVar {
                key: "APP_HOST/APP_PORT",
                reason: format!("invalid socket address: {err}"),
            })
    }
}

/// Authentication and seed settings for S0.3 (Sections 7.1, 10, Q10).
///
/// Kept separate from `AppConfig` so existing router/test construction of
/// `AppConfig` is unchanged; `AppState` resolves this from the environment.
#[derive(Debug, Clone)]
pub struct AuthConfig {
    pub jwt_secret: String,
    pub jwt_access_expiry_seconds: i64,
    pub jwt_refresh_expiry_days: i64,
    pub jwt_issuer: String,
    pub jwt_audience: String,
    pub idempotency_hmac_key: String,
    pub audit_hmac_key: String,
    pub mfa_encryption_key: String,
    pub seed_admin_username: Option<String>,
    pub seed_admin_email: Option<String>,
    pub seed_admin_password: Option<String>,
    pub auth_rate_limit_max_attempts: u32,
    pub auth_rate_limit_window_seconds: u64,
}

impl AuthConfig {
    /// Fallback secret used only outside production so local development and
    /// tests run without extra setup. Production must set `JWT_SECRET`.
    pub const DEV_FALLBACK_SECRET: &'static str = "dev-only-jwt-secret-change-me-at-least-32-bytes";
    pub const DEV_FALLBACK_HMAC_KEY: &'static str =
        "dev-only-idempotency-hmac-key-at-least-32-bytes";
    pub const DEV_FALLBACK_AUDIT_KEY: &'static str = "dev-only-audit-checkpoint-hmac-key-32-bytes";
    pub const DEV_FALLBACK_MFA_KEY: &'static str =
        "6465762d6f6e6c792d6d66612d6b65792d33322d62797465732d6c6f6e672121";

    /// Loads auth settings from the environment for the given app environment.
    pub fn from_env(app_env: AppEnvironment) -> Result<Self, ConfigError> {
        let jwt_secret = env::var("JWT_SECRET")
            .map(|value| value.trim().to_string())
            .ok()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| Self::DEV_FALLBACK_SECRET.to_string());
        if app_env.is_production()
            && (jwt_secret == Self::DEV_FALLBACK_SECRET || jwt_secret.len() < 32)
        {
            return Err(ConfigError::InvalidVar {
                key: "JWT_SECRET",
                reason: "production requires a JWT_SECRET of at least 32 bytes".to_string(),
            });
        }
        if jwt_secret.len() < 32 {
            return Err(ConfigError::InvalidVar {
                key: "JWT_SECRET",
                reason: "must be at least 32 bytes".to_string(),
            });
        }
        let access_raw = env::var("JWT_ACCESS_EXPIRY_SECONDS")
            .ok()
            .and_then(|value| value.trim().parse::<i64>().ok())
            .unwrap_or(900);
        let refresh_raw = env::var("JWT_REFRESH_EXPIRY_DAYS")
            .ok()
            .and_then(|value| value.trim().parse::<i64>().ok())
            .unwrap_or(7);
        if access_raw <= 0 || refresh_raw <= 0 {
            return Err(ConfigError::InvalidVar {
                key: "JWT_ACCESS_EXPIRY_SECONDS",
                reason: "token expiry values must be positive".to_string(),
            });
        }
        let optional = |key: &str| {
            env::var(key)
                .map(|value| value.trim().to_string())
                .ok()
                .filter(|value| !value.is_empty())
        };
        let rate_limit_max = env::var("AUTH_RATE_LIMIT_MAX_ATTEMPTS")
            .ok()
            .and_then(|value| value.trim().parse::<u32>().ok())
            .unwrap_or(20)
            .max(1);
        let rate_limit_window = env::var("AUTH_RATE_LIMIT_WINDOW_SECONDS")
            .ok()
            .and_then(|value| value.trim().parse::<u64>().ok())
            .unwrap_or(60)
            .max(1);
        let jwt_issuer = env::var("JWT_ISSUER")
            .map(|value| value.trim().to_string())
            .ok()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "pbf-api".to_string());
        let jwt_audience = env::var("JWT_AUDIENCE")
            .map(|value| value.trim().to_string())
            .ok()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "pbf-clients".to_string());
        let idempotency_hmac_key = env::var("IDEMPOTENCY_HMAC_KEY")
            .map(|value| value.trim().to_string())
            .ok()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| Self::DEV_FALLBACK_HMAC_KEY.to_string());
        if app_env.is_production()
            && (idempotency_hmac_key == Self::DEV_FALLBACK_HMAC_KEY
                || idempotency_hmac_key.len() < 32)
        {
            return Err(ConfigError::InvalidVar {
                key: "IDEMPOTENCY_HMAC_KEY",
                reason: "production requires a key of at least 32 bytes".to_string(),
            });
        }
        let audit_hmac_key = env::var("AUDIT_CHECKPOINT_HMAC_KEY")
            .map(|value| value.trim().to_string())
            .ok()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| Self::DEV_FALLBACK_AUDIT_KEY.to_string());
        if app_env.is_production()
            && (audit_hmac_key == Self::DEV_FALLBACK_AUDIT_KEY || audit_hmac_key.len() < 32)
        {
            return Err(ConfigError::InvalidVar {
                key: "AUDIT_CHECKPOINT_HMAC_KEY",
                reason: "production requires a key of at least 32 bytes".to_string(),
            });
        }
        let mfa_encryption_key = env::var("MFA_ENCRYPTION_KEY")
            .map(|value| value.trim().to_string())
            .ok()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| Self::DEV_FALLBACK_MFA_KEY.to_string());
        if app_env.is_production() && mfa_encryption_key == Self::DEV_FALLBACK_MFA_KEY {
            return Err(ConfigError::InvalidVar {
                key: "MFA_ENCRYPTION_KEY",
                reason: "production requires a dedicated 64-hex-character key".to_string(),
            });
        }
        if mfa_encryption_key.len() != 64
            || !mfa_encryption_key.chars().all(|ch| ch.is_ascii_hexdigit())
        {
            return Err(ConfigError::InvalidVar {
                key: "MFA_ENCRYPTION_KEY",
                reason: "must be 64 hex characters (32 bytes)".to_string(),
            });
        }
        Ok(Self {
            jwt_secret,
            jwt_access_expiry_seconds: access_raw,
            jwt_refresh_expiry_days: refresh_raw,
            jwt_issuer,
            jwt_audience,
            idempotency_hmac_key,
            audit_hmac_key,
            mfa_encryption_key,
            seed_admin_username: optional("SEED_ADMIN_USERNAME"),
            seed_admin_email: optional("SEED_ADMIN_EMAIL"),
            seed_admin_password: optional("SEED_ADMIN_PASSWORD"),
            auth_rate_limit_max_attempts: rate_limit_max,
            auth_rate_limit_window_seconds: rate_limit_window,
        })
    }

    /// Deterministic settings for router/unit tests without a database.
    pub fn for_test() -> Self {
        Self {
            jwt_secret: "test-only-jwt-secret-at-least-32-bytes-long".to_string(),
            jwt_access_expiry_seconds: 900,
            jwt_refresh_expiry_days: 7,
            jwt_issuer: "pbf-api".to_string(),
            jwt_audience: "pbf-clients".to_string(),
            idempotency_hmac_key: "test-only-idempotency-hmac-key-32-bytes".to_string(),
            audit_hmac_key: "test-only-audit-checkpoint-hmac-key-32-bytes".to_string(),
            mfa_encryption_key: Self::DEV_FALLBACK_MFA_KEY.to_string(),
            seed_admin_username: None,
            seed_admin_email: None,
            seed_admin_password: None,
            auth_rate_limit_max_attempts: 1_000,
            auth_rate_limit_window_seconds: 60,
        }
    }
}

fn parse_optional_bool(key: &'static str, default: bool) -> Result<bool, ConfigError> {
    match env::var(key) {
        Ok(val) => match val.trim().to_ascii_lowercase().as_str() {
            "true" | "1" => Ok(true),
            "false" | "0" => Ok(false),
            other => Err(ConfigError::InvalidVar {
                key,
                reason: format!("unsupported boolean '{other}', expected true|false"),
            }),
        },
        Err(_) => Ok(default),
    }
}

fn parse_optional_u16(key: &'static str, default: u16) -> Result<u16, ConfigError> {
    match env::var(key) {
        Ok(val) => val
            .trim()
            .parse::<u16>()
            .map_err(|err| ConfigError::InvalidVar {
                key,
                reason: err.to_string(),
            }),
        Err(_) => Ok(default),
    }
}

fn parse_optional_u32(key: &'static str, default: u32) -> Result<u32, ConfigError> {
    match env::var(key) {
        Ok(val) => val
            .trim()
            .parse::<u32>()
            .map_err(|err| ConfigError::InvalidVar {
                key,
                reason: err.to_string(),
            }),
        Err(_) => Ok(default),
    }
}

fn parse_optional_u64(key: &'static str, default: u64) -> Result<u64, ConfigError> {
    match env::var(key) {
        Ok(val) => val
            .trim()
            .parse::<u64>()
            .map_err(|err| ConfigError::InvalidVar {
                key,
                reason: err.to_string(),
            }),
        Err(_) => Ok(default),
    }
}
