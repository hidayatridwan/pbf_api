//! Application layer of the system module (Section 6.4 A).
//!
//! Use cases orchestrate domain values through ports defined in this layer.
//! This layer depends on the domain only; infrastructure adapters implement
//! the ports from the outside. No Axum or SQLx types appear here.

use std::future::Future;
use std::pin::Pin;

use chrono::Utc;

use super::domain::ServiceHealth;

/// Boxed future alias for async port methods on dynamic trait objects.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Failure reported by a health-check port or use case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HealthCheckError {
    DatabaseUnavailable,
}

/// Outbound port for checking database connectivity.
///
/// Defined in the application layer and implemented by an infrastructure
/// adapter (for example the SQLx adapter), never the other way around.
pub trait DatabaseHealthPort: Send + Sync {
    fn check_database(&self) -> BoxFuture<'_, Result<(), HealthCheckError>>;
}

/// Use case: report service health if the database is reachable.
pub struct CheckHealthUseCase<'a> {
    database_health: &'a dyn DatabaseHealthPort,
    service: &'static str,
    version: &'static str,
    environment: &'static str,
}

impl<'a> CheckHealthUseCase<'a> {
    pub fn new(
        database_health: &'a dyn DatabaseHealthPort,
        service: &'static str,
        version: &'static str,
        environment: &'static str,
    ) -> Self {
        Self {
            database_health,
            service,
            version,
            environment,
        }
    }

    /// Executes the health check and returns a domain health snapshot.
    pub async fn execute(&self) -> Result<ServiceHealth, HealthCheckError> {
        self.database_health.check_database().await?;
        Ok(ServiceHealth::healthy(
            self.service,
            self.version,
            self.environment,
            Utc::now(),
        ))
    }
}
