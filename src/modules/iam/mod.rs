//! Identity and Access Management (IAM) module: users, roles, permissions,
//! scopes, MFA, refresh-token rotation, maker-checker matrices, idempotency,
//! and hash-chained audit logs (S0.3).
//!
//! Layer contract (Section 6.4 A): `handler` (Axum transport) ->
//! `application` (use cases and ports) -> `domain` (pure values and rules).
//! `infrastructure` adapters (SQLx, Argon2id, JWT) implement application
//! ports from the outside. The domain depends on nothing else in this crate.

pub mod application;
pub mod domain;
pub mod handler;
pub mod infrastructure;
pub mod rate_limit;

pub use handler::routes;
