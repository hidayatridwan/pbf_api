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
