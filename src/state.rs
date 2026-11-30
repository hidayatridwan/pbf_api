//! Composition root: shared application state injected into Axum handlers.
//!
//! This is the one place allowed to wire a concrete infrastructure adapter
//! to an application-layer port (Section 6.4 A). Handlers and use cases
//! only ever see the port trait.

use std::sync::Arc;

use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;

use crate::config::{AppConfig, AuthConfig};
use crate::modules::iam::application::IamService;
use crate::modules::iam::infrastructure::{
    AesGcmMfaCipher, Argon2PasswordHasher, JwtTokenIssuer, SqlxIamRepository,
};
use crate::modules::system::application::DatabaseHealthPort;
use crate::modules::system::infrastructure::SqlxDatabaseHealthAdapter;

pub use crate::modules::system::application::BoxFuture;

/// Shared application state injected into Axum handlers.
#[derive(Clone)]
pub struct AppState {
    pub config: Arc<AppConfig>,
    pub auth_config: Arc<AuthConfig>,
    pub db_pool: Option<PgPool>,
    pub db_health: Arc<dyn DatabaseHealthPort>,
    /// IAM use-case service; `None` only in router tests without a database.
    pub iam_service: Option<Arc<IamService>>,
}

impl AppState {
    /// Creates an `AppState` backed by a live PostgreSQL connection pool.
    pub fn new(config: AppConfig, db_pool: PgPool) -> Self {
        let auth_config =
            AuthConfig::from_env(config.env).unwrap_or_else(|_| AuthConfig::for_test());
        Self::with_auth_config(config, db_pool, auth_config)
    }

    /// Creates an `AppState` with explicit auth settings (used by tests and
    /// by `main` after it resolves the environment once).
    pub fn with_auth_config(config: AppConfig, db_pool: PgPool, auth_config: AuthConfig) -> Self {
        let db_health = Arc::new(SqlxDatabaseHealthAdapter::new(db_pool.clone()));
        let auth_config = Arc::new(auth_config);
        let mfa_cipher = Arc::new(
            AesGcmMfaCipher::new(&auth_config.mfa_encryption_key)
                .expect("validated MFA encryption key"),
        );
        let iam_service = Arc::new(IamService::new(
            Arc::new(SqlxIamRepository::new(db_pool.clone())),
            Arc::new(Argon2PasswordHasher),
            Arc::new(JwtTokenIssuer::new(
                auth_config.jwt_secret.clone(),
                auth_config.jwt_issuer.clone(),
                auth_config.jwt_audience.clone(),
            )),
            mfa_cipher,
            auth_config.clone(),
        ));
        Self {
            config: Arc::new(config),
            auth_config,
            db_pool: Some(db_pool),
            db_health,
            iam_service: Some(iam_service),
        }
    }

    /// Creates an `AppState` with a custom health check port implementation (used in unit/router tests).
    pub fn with_health_port(config: AppConfig, db_health: Arc<dyn DatabaseHealthPort>) -> Self {
        Self {
            config: Arc::new(config),
            auth_config: Arc::new(AuthConfig::for_test()),
            db_pool: None,
            db_health,
            iam_service: None,
        }
    }
}

/// Builds a lazy PostgreSQL connection pool using settings from `AppConfig`.
pub fn build_lazy_pg_pool(config: &AppConfig) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new()
        .max_connections(config.database_max_connections)
        .min_connections(config.database_min_connections)
        .acquire_timeout(config.database_acquire_timeout)
        .connect_lazy(&config.database_url)
}

/// Connects and verifies a live PostgreSQL connection pool using settings from `AppConfig`.
pub async fn connect_pg_pool(config: &AppConfig) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new()
        .max_connections(config.database_max_connections)
        .min_connections(config.database_min_connections)
        .acquire_timeout(config.database_acquire_timeout)
        .connect(&config.database_url)
        .await
}
