use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;

use crate::config::AppConfig;
use crate::error::AppError;

/// Boxed future alias for async trait methods on dynamic ports.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Inbound/outbound port for checking database connectivity without coupling handlers to SQLx.
pub trait DatabaseHealthPort: Send + Sync {
    fn check_database(&self) -> BoxFuture<'_, Result<(), AppError>>;
}

/// SQLx PostgreSQL adapter implementing `DatabaseHealthPort`.
#[derive(Clone)]
pub struct SqlxDatabaseHealthAdapter {
    pool: PgPool,
}

impl SqlxDatabaseHealthAdapter {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

impl DatabaseHealthPort for SqlxDatabaseHealthAdapter {
    fn check_database(&self) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            sqlx::query_scalar::<_, i32>("SELECT 1")
                .fetch_one(&self.pool)
                .await
                .map(|_| ())
                .map_err(|err| {
                    tracing::warn!(error = %err, "Database health check probe failed");
                    AppError::ServiceUnavailable(
                        "Koneksi basis data sedang tidak tersedia.".to_string(),
                    )
                })
        })
    }
}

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
