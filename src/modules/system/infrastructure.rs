//! Infrastructure layer of the system module (Section 6.4 A).
//!
//! Adapters implement application-layer ports using concrete technology
//! (SQLx/PostgreSQL). Business rules never live here.

use sqlx::PgPool;

use super::application::{BoxFuture, DatabaseHealthPort, HealthCheckError};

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
    fn check_database(&self) -> BoxFuture<'_, Result<(), HealthCheckError>> {
        Box::pin(async move {
            sqlx::query_scalar::<_, i32>("SELECT 1")
                .fetch_one(&self.pool)
                .await
                .map(|_| ())
                .map_err(|err| {
                    tracing::warn!(error = %err, "Database health check probe failed");
                    HealthCheckError::DatabaseUnavailable
                })
        })
    }
}
