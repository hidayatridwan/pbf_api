//! Domain layer of the system module (Section 6.4 A).
//!
//! Pure domain values only: no Axum, HTTP, SQLx, database, or repository types.

use chrono::{DateTime, Utc};

/// Database connectivity as observed by a health check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatabaseStatus {
    Connected,
}

/// Snapshot of service health produced by the health-check use case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceHealth {
    pub status: &'static str,
    pub service: &'static str,
    pub version: &'static str,
    pub environment: &'static str,
    pub database: DatabaseStatus,
    pub checked_at: DateTime<Utc>,
}

impl ServiceHealth {
    /// Builds a healthy snapshot for the given service identity.
    pub fn healthy(
        service: &'static str,
        version: &'static str,
        environment: &'static str,
        checked_at: DateTime<Utc>,
    ) -> Self {
        Self {
            status: "healthy",
            service,
            version,
            environment,
            database: DatabaseStatus::Connected,
            checked_at,
        }
    }
}

impl DatabaseStatus {
    /// Returns the stable wire label for this status.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Connected => "connected",
        }
    }
}
