//! Composition root: shared application state injected into Axum handlers.
//!
//! This is the one place allowed to wire a concrete infrastructure adapter
//! to an application-layer port (Section 6.4 A). Handlers and use cases
//! only ever see the port trait.

use std::sync::Arc;

use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;

use crate::config::AppConfig;
use crate::modules::system::application::DatabaseHealthPort;
use crate::modules::system::infrastructure::SqlxDatabaseHealthAdapter;

pub use crate::modules::system::application::BoxFuture;

/// Shared application state injected into Axum handlers.
#[derive(Clone)]
pub struct AppState {
    pub config: Arc<AppConfig>,
    pub db_pool: Option<PgPool>,
    pub db_health: Arc<dyn DatabaseHealthPort>,
}

impl AppState {
    /// Creates an `AppState` backed by a live PostgreSQL connection pool.
    pub fn new(config: AppConfig, db_pool: PgPool) -> Self {
        let db_health = Arc::new(SqlxDatabaseHealthAdapter::new(db_pool.clone()));
        Self {
            config: Arc::new(config),
            db_pool: Some(db_pool),
            db_health,
        }
    }

    /// Creates an `AppState` with a custom health check port implementation (used in unit/router tests).
    pub fn with_health_port(config: AppConfig, db_health: Arc<dyn DatabaseHealthPort>) -> Self {
        Self {
            config: Arc::new(config),
            db_pool: None,
            db_health,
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
