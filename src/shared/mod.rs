//! Shared transport utilities (Section 9.1): success envelopes, pagination,
//! and sorting. These types are transport DTOs; they hold no business rules.

use serde::Serialize;
use utoipa::ToSchema;

use crate::error::{AppError, ErrorDetail};

/// Standard single-resource API success response envelope (Section 9.1).
#[derive(Debug, Clone, Serialize, ToSchema)]
#[schema(bound = "T: ToSchema")]
pub struct ApiResponse<T> {
    pub data: T,
}

impl<T> ApiResponse<T> {
    pub fn new(data: T) -> Self {
        Self { data }
    }
}

/// Pagination metadata returned with list responses (Section 9.1).
#[derive(Debug, Clone, Serialize, PartialEq, Eq, ToSchema)]
pub struct PageMeta {
    pub page: u64,
    pub per_page: u64,
    pub total: u64,
    pub total_pages: u64,
}

impl PageMeta {
    pub fn new(page: u64, per_page: u64, total: u64) -> Self {
        let total_pages = if per_page == 0 {
            0
        } else {
            total.div_ceil(per_page)
        };
        Self {
            page,
            per_page,
            total,
            total_pages,
        }
    }
}

/// Standard list API success response envelope (Section 9.1):
/// `{ "data": [...], "meta": { "page", "per_page", "total", "total_pages" } }`.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[schema(bound = "T: ToSchema")]
pub struct PaginatedResponse<T> {
    pub data: Vec<T>,
    pub meta: PageMeta,
}

impl<T> PaginatedResponse<T> {
    pub fn new(data: Vec<T>, page: u64, per_page: u64, total: u64) -> Self {
        Self {
            data,
            meta: PageMeta::new(page, per_page, total),
        }
    }
}

/// Validated pagination parameters (Section 9.1: default 20, maximum 100).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaginationParams {
    pub page: u64,
    pub per_page: u64,
}

impl Default for PaginationParams {
    fn default() -> Self {
        Self {
            page: 1,
            per_page: 20,
        }
    }
}

impl PaginationParams {
    /// Builds validated params from optional raw query values.
    ///
    /// `page` must be at least 1. `per_page` above the Section 9.1 maximum
    /// of 100 is clamped instead of rejected, so list clients degrade gently.
    pub fn from_query(page: Option<u64>, per_page: Option<u64>) -> Result<Self, AppError> {
        let page = page.unwrap_or(1);
        if page == 0 {
            return Err(AppError::validation(
                "Parameter pagination tidak valid.",
                vec![ErrorDetail::new(
                    Some("page".to_string()),
                    "must be at least 1",
                )],
            ));
        }
        let per_page = per_page.unwrap_or(20).clamp(1, 100);
        Ok(Self { page, per_page })
    }

    /// Zero-based row offset for this page.
    pub fn offset(&self) -> u64 {
        (self.page - 1) * self.per_page
    }

    /// Row limit for this page.
    pub fn limit(&self) -> u64 {
        self.per_page
    }
}

/// Sort direction parsed from `?sort=field:asc|desc` (Section 9.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
    Asc,
    Desc,
}

/// A parsed sort instruction. The field name is only ever used after the
/// calling use case checks it against its own allow-list; it is never
/// interpolated into SQL unchecked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortParam {
    pub field: String,
    pub direction: SortDirection,
}

impl SortParam {
    /// Parses `field:asc` / `field:desc`; a missing direction means `asc`.
    pub fn parse(raw: &str) -> Result<Self, AppError> {
        let invalid = || {
            AppError::validation(
                "Parameter sorting tidak valid.",
                vec![ErrorDetail::new(
                    Some("sort".to_string()),
                    "expected format field:asc or field:desc",
                )],
            )
        };
        let (field, direction_raw) = match raw.trim().split_once(':') {
            Some((field, direction)) => (field.trim(), direction.trim()),
            None => (raw.trim(), "asc"),
        };
        if field.is_empty() {
            return Err(invalid());
        }
        let direction = match direction_raw.to_ascii_lowercase().as_str() {
            "asc" => SortDirection::Asc,
            "desc" => SortDirection::Desc,
            _ => return Err(invalid()),
        };
        Ok(Self {
            field: field.to_string(),
            direction,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pagination_defaults_to_page_1_and_20_per_page() {
        let params = PaginationParams::from_query(None, None).expect("defaults must be valid");
        assert_eq!(params.page, 1);
        assert_eq!(params.per_page, 20);
        assert_eq!(params.offset(), 0);
        assert_eq!(params.limit(), 20);
    }

    #[test]
    fn test_pagination_clamps_per_page_to_100_and_computes_offset() {
        let params =
            PaginationParams::from_query(Some(3), Some(500)).expect("params must be valid");
        assert_eq!(params.per_page, 100);
        assert_eq!(params.offset(), 200);
    }

    #[test]
    fn test_pagination_rejects_page_zero() {
        let err = PaginationParams::from_query(Some(0), None).expect_err("page 0 must fail");
        assert_eq!(err.status_and_code().1, "VALIDATION_ERROR");
    }

    #[test]
    fn test_page_meta_computes_total_pages() {
        assert_eq!(PageMeta::new(1, 20, 41).total_pages, 3);
        assert_eq!(PageMeta::new(1, 20, 0).total_pages, 0);
    }

    #[test]
    fn test_sort_param_parses_direction_and_defaults_to_asc() {
        let desc = SortParam::parse("created_at:desc").expect("valid sort");
        assert_eq!(desc.field, "created_at");
        assert_eq!(desc.direction, SortDirection::Desc);
        let bare = SortParam::parse("name").expect("valid sort");
        assert_eq!(bare.direction, SortDirection::Asc);
    }

    #[test]
    fn test_sort_param_rejects_unknown_direction() {
        let err = SortParam::parse("name:sideways").expect_err("bad direction must fail");
        assert_eq!(err.status_and_code().1, "VALIDATION_ERROR");
    }
}
