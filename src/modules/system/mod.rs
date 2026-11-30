//! System module: health checks, private file uploads, PostgreSQL job queue, idempotency records, and internal notifications.
//!
//! Layer contract (Section 6.4 A), implemented here as the reference module:
//! `handler` (Axum transport) -> `application` (use cases and ports) ->
//! `domain` (pure values and rules). `infrastructure` adapters implement
//! application ports from the outside. The domain depends on nothing else
//! in this crate; handlers contain no business rules and no SQL.

pub mod application;
pub mod domain;
pub mod handler;
pub mod infrastructure;

pub use handler::{HealthStatus, api_v1_health_check_handler, health_check_handler};
