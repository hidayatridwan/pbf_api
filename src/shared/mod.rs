//! Shared utilities (pagination envelopes, validation helpers, document numbering, export helpers).

use serde::Serialize;

/// Standard single-resource API success response envelope (Section 9.1).
#[derive(Debug, Clone, Serialize)]
pub struct ApiResponse<T> {
    pub data: T,
}

impl<T> ApiResponse<T> {
    pub fn new(data: T) -> Self {
        Self { data }
    }
}
