//! OpenAPI contract (D9, Section 9.1), generated from code with `utoipa`.
//!
//! The JSON document is served at `/api-docs/openapi.json` and Swagger UI at
//! `/swagger-ui` in non-production only; both routes are absent in
//! production (see `AppConfig::openapi_enabled`). Once IAM lands in S0.3 the
//! non-production UI additionally requires authentication per role
//! (Section 6.4 D); until then it must never be enabled in production.

use utoipa::OpenApi;

use crate::error::{ErrorBody, ErrorDetail, ErrorEnvelope};
use crate::modules::system::handler::HealthStatus;
use crate::shared::{ApiResponse, PageMeta, PaginatedResponse};

#[derive(OpenApi)]
#[openapi(
    info(
        title = "PBF ERP API",
        version = "0.1.0",
        description = "Backend API for the Pharmaceutical Wholesaler (PBF) Distributor ERP. Base path: /api/v1. Error responses follow the Section 9.1 envelope."
    ),
    paths(
        crate::modules::system::handler::health_check_handler,
        crate::modules::system::handler::api_v1_health_check_handler,
    ),
    components(schemas(
        HealthStatus,
        ApiResponse<HealthStatus>,
        PaginatedResponse<HealthStatus>,
        PageMeta,
        ErrorEnvelope,
        ErrorBody,
        ErrorDetail,
    )),
    tags(
        (name = "Health", description = "Liveness and database readiness probes"),
    )
)]
pub struct ApiDoc;
