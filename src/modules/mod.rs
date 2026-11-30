//! Business modules of the modular monolith (Sections 6.1 and 6.2).
//!
//! Layering contract for every module (Section 6.4 A, binding):
//!
//! ```text
//! handler (Axum)         -> transport validation, auth context, DTO mapping
//!     | depends on
//! application (use case) -> orchestration, transaction boundary, coordination
//!     | depends on
//! domain                 -> entities, value objects, pure business rules
//!     ^ ports (traits) defined in domain/application
//!     | implemented by
//! infrastructure         -> SQLx repositories, file storage, job queue, exporters
//! ```
//!
//! Rules: the domain never depends on Axum, SQLx, HTTP, or a repository;
//! handlers contain no business rules and write no SQL; ports are defined in
//! the inner layers and adapters implement them from the outside; modules
//! talk to each other only through the target module's application service.
//!
//! `system` is the implemented reference module. The remaining modules are
//! documented placeholders that gain their `domain`/`application`/
//! `infrastructure`/`handler` submodules in their own roadmap slices;
//! they must not accumulate logic in `mod.rs` before then.

pub mod compliance;
pub mod crm;
pub mod finance;
pub mod hr;
pub mod iam;
pub mod inventory;
pub mod master;
pub mod procurement;
pub mod quality;
pub mod reporting;
pub mod sales;
pub mod system;
