//! End-to-end S0.3 proof through the HTTP router against PostgreSQL.
//!
//! Set `TEST_DATABASE_URL` (for example
//! `postgres://pbf_user:pbf_dev_password@localhost:5432/pbf_erp_test`) to run
//! this suite. Without it the test is skipped so the normal `cargo test` still
//! works on machines without a database.
//!
//! Scenarios covered (PLAN Sections 11.4, 14.2, 14.3): login, refresh rotation
//! and reuse detection, logout, MFA for a high-risk role, maker-checker,
//! branch RBAC with two roles, privilege-escalation guard, idempotency replay
//! and payload conflict, audit hash chain, and tamper detection.

use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use chrono::Utc;
use http_body_util::BodyExt;
use pbf_api::build_app_router;
use pbf_api::config::{AppConfig, AppEnvironment, AuthConfig};
use pbf_api::modules::iam::domain::{base32_decode, totp_code_at};
use pbf_api::modules::iam::infrastructure::seed_super_admin;
use pbf_api::state::AppState;
use serde_json::{Value, json};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;
use uuid::Uuid;

const ADMIN_USERNAME: &str = "it_superadmin";
const ADMIN_PASSWORD: &str = "ItSuperAdmin!123";
const ADMIN_EMAIL: &str = "it_superadmin@example.com";

fn app_config() -> AppConfig {
    AppConfig {
        env: AppEnvironment::Development,
        host: "127.0.0.1".to_string(),
        port: 8080,
        database_url: String::new(),
        database_max_connections: 2,
        database_min_connections: 1,
        database_acquire_timeout: Duration::from_secs(5),
        openapi_enabled: false,
    }
}

fn auth_config() -> AuthConfig {
    AuthConfig {
        jwt_secret: "integration-test-jwt-secret-at-least-32-bytes".to_string(),
        jwt_access_expiry_seconds: 900,
        jwt_refresh_expiry_days: 7,
        seed_admin_username: None,
        seed_admin_email: None,
        seed_admin_password: None,
        auth_rate_limit_max_attempts: 1_000,
        auth_rate_limit_window_seconds: 60,
    }
}

async fn test_pool() -> Option<PgPool> {
    let url = std::env::var("TEST_DATABASE_URL").ok()?;
    match PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&url)
        .await
    {
        Ok(pool) => Some(pool),
        Err(error) => {
            eprintln!(
                "skipping IAM integration test: cannot connect to TEST_DATABASE_URL: {error}"
            );
            None
        }
    }
}

async fn reset_and_migrate(pool: &PgPool) {
    sqlx::query("DROP SCHEMA IF EXISTS public CASCADE")
        .execute(pool)
        .await
        .expect("drop schema");
    sqlx::query("CREATE SCHEMA public")
        .execute(pool)
        .await
        .expect("create schema");
    sqlx::migrate!("./migrations")
        .run(pool)
        .await
        .expect("migrations must run from an empty database");
}

async fn call(
    app: &Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    idempotency_key: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if let Some(key) = idempotency_key {
        builder = builder.header("Idempotency-Key", key);
    }
    let request = builder
        .body(body.map_or_else(Body::empty, |value| Body::from(value.to_string())))
        .expect("request");
    let response = app.clone().oneshot(request).await.expect("response");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let payload = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, payload)
}

async fn login(app: &Router, username: &str, password: &str) -> (StatusCode, Value) {
    call(
        app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        None,
        Some(json!({ "username": username, "password": password })),
    )
    .await
}

async fn role_id(app: &Router, token: &str, code: &str) -> Uuid {
    let (status, body) = call(app, Method::GET, "/api/v1/roles", Some(token), None, None).await;
    assert_eq!(status, StatusCode::OK, "role list: {body}");
    body["data"]
        .as_array()
        .expect("roles array")
        .iter()
        .find(|role| role["code"] == code)
        .and_then(|role| role["id"].as_str())
        .and_then(|id| Uuid::parse_str(id).ok())
        .unwrap_or_else(|| panic!("role {code} is seeded"))
}

async fn create_user(
    app: &Router,
    token: &str,
    username: &str,
    password: &str,
    role_ids: Vec<Uuid>,
    branch_scopes: Vec<Uuid>,
) -> (StatusCode, Value) {
    call(
        app,
        Method::POST,
        "/api/v1/users",
        Some(token),
        None,
        Some(json!({
            "username": username,
            "email": format!("{username}@example.com"),
            "password": password,
            "full_name": username,
            "role_ids": role_ids,
            "branch_scopes": branch_scopes,
        })),
    )
    .await
}

#[tokio::test]
async fn test_s0_3_iam_security_audit_and_idempotency_end_to_end() {
    let Some(pool) = test_pool().await else {
        return;
    };
    reset_and_migrate(&pool).await;
    let seeded = seed_super_admin(
        &pool,
        Some(ADMIN_USERNAME),
        Some(ADMIN_EMAIL),
        Some(ADMIN_PASSWORD),
    )
    .await
    .expect("seed super admin");
    assert!(seeded, "first seed creates the super admin");
    assert!(
        !seed_super_admin(
            &pool,
            Some(ADMIN_USERNAME),
            Some(ADMIN_EMAIL),
            Some(ADMIN_PASSWORD),
        )
        .await
        .expect("second seed"),
        "seeding is idempotent"
    );

    let app = build_app_router(AppState::with_auth_config(
        app_config(),
        pool.clone(),
        auth_config(),
    ));

    // --- Login, /me, and public-route protection ---------------------------
    let (status, body) = login(&app, ADMIN_USERNAME, ADMIN_PASSWORD).await;
    assert_eq!(status, StatusCode::OK, "super admin login: {body}");
    let admin_access = body["data"]["access_token"]
        .as_str()
        .expect("access token")
        .to_string();
    assert_eq!(body["data"]["mfa_required"], false);

    let (status, body) = call(
        &app,
        Method::GET,
        "/api/v1/auth/me",
        Some(&admin_access),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "me: {body}");
    assert_eq!(body["data"]["username"], ADMIN_USERNAME);

    let (status, _) = call(&app, Method::GET, "/api/v1/users", None, None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // --- RBAC and branch scope with two roles ------------------------------
    let branch_a = Uuid::new_v4();
    let branch_b = Uuid::new_v4();
    let sales_role = role_id(&app, &admin_access, "sales").await;
    let admin_role = role_id(&app, &admin_access, "admin_cabang").await;
    let apj_role = role_id(&app, &admin_access, "apj").await;

    let (status, body) = create_user(
        &app,
        &admin_access,
        "it_sales_a",
        "SalesPass!123",
        vec![sales_role],
        vec![branch_a],
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "sales A: {body}");
    let sales_a_id = body["data"]["id"].as_str().expect("sales id").to_string();

    let (status, body) = create_user(
        &app,
        &admin_access,
        "it_sales_b",
        "SalesPass!123",
        vec![sales_role],
        vec![branch_b],
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "sales B: {body}");
    let sales_b_id = body["data"]["id"].as_str().expect("sales B id").to_string();

    let (status, body) = create_user(
        &app,
        &admin_access,
        "it_admin_a",
        "BranchAdmin!123",
        vec![admin_role],
        vec![branch_a],
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "admin A: {body}");

    let (status, body) = login(&app, "it_sales_a", "SalesPass!123").await;
    assert_eq!(status, StatusCode::OK, "sales login: {body}");
    let sales_access = body["data"]["access_token"]
        .as_str()
        .expect("sales access")
        .to_string();

    let (status, _) = call(
        &app,
        Method::GET,
        "/api/v1/users",
        Some(&sales_access),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "sales lacks users.read");

    let (status, body) = login(&app, "it_admin_a", "BranchAdmin!123").await;
    assert_eq!(status, StatusCode::OK, "admin A login: {body}");
    let admin_a_access = body["data"]["access_token"]
        .as_str()
        .expect("admin access")
        .to_string();

    let (status, body) = call(
        &app,
        Method::GET,
        "/api/v1/users?per_page=100",
        Some(&admin_a_access),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "scoped user list: {body}");
    assert!(
        body["data"]
            .as_array()
            .expect("users")
            .iter()
            .all(|user| user["id"].as_str() != Some(sales_b_id.as_str())),
        "branch admin must not see branch B users"
    );

    let (status, _) = call(
        &app,
        Method::GET,
        &format!("/api/v1/users/{sales_b_id}"),
        Some(&admin_a_access),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "cross-branch read rejected");

    let (status, _) = create_user(
        &app,
        &admin_a_access,
        "it_cross_branch",
        "CrossBranch!123",
        vec![sales_role],
        vec![branch_b],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "cross-branch create rejected"
    );

    let (status, _) = create_user(
        &app,
        &admin_a_access,
        "it_escalated_apj",
        "Escalated!123",
        vec![apj_role],
        vec![branch_a],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "branch admin cannot grant APJ"
    );

    // --- Refresh rotation and reuse detection ------------------------------
    let (status, body) = login(&app, "it_sales_a", "SalesPass!123").await;
    assert_eq!(status, StatusCode::OK);
    let refresh_1 = body["data"]["refresh_token"]
        .as_str()
        .expect("refresh 1")
        .to_string();
    let (status, body) = call(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(json!({ "refresh_token": refresh_1 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "first rotation: {body}");
    let refresh_2 = body["data"]["refresh_token"]
        .as_str()
        .expect("refresh 2")
        .to_string();

    let (status, _) = call(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(json!({ "refresh_token": refresh_1 })),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "reused token rejected");

    let (status, _) = call(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(json!({ "refresh_token": refresh_2 })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "reuse detection revokes the whole family"
    );

    // --- Logout revokes the family -----------------------------------------
    let (status, body) = login(&app, "it_sales_a", "SalesPass!123").await;
    assert_eq!(status, StatusCode::OK);
    let logout_access = body["data"]["access_token"].as_str().expect("access");
    let logout_refresh = body["data"]["refresh_token"].as_str().expect("refresh");
    let (status, _) = call(
        &app,
        Method::POST,
        "/api/v1/auth/logout",
        Some(logout_access),
        None,
        Some(json!({ "refresh_token": logout_refresh })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(json!({ "refresh_token": logout_refresh })),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "logout revokes refresh");

    // --- MFA and maker-checker for a high-risk APJ -------------------------
    let (status, body) = create_user(
        &app,
        &admin_access,
        "it_apj",
        "ApjPassword!123",
        vec![apj_role],
        vec![branch_a],
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "APJ: {body}");
    let apj_id = body["data"]["id"].as_str().expect("apj id").to_string();

    let (status, body) = login(&app, "it_apj", "ApjPassword!123").await;
    assert_eq!(status, StatusCode::OK, "APJ login without MFA: {body}");
    let apj_unverified_access = body["data"]["access_token"]
        .as_str()
        .expect("APJ access")
        .to_string();

    let (status, body) = call(
        &app,
        Method::POST,
        "/api/v1/approvals/check",
        Some(&apj_unverified_access),
        None,
        Some(json!({ "document_type": "purchase_order", "maker_user_id": sales_a_id })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "approval check: {body}");
    assert_eq!(
        body["data"]["allowed"], false,
        "high-risk approval requires MFA"
    );

    let (status, body) = call(
        &app,
        Method::POST,
        "/api/v1/auth/mfa/setup",
        Some(&apj_unverified_access),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "MFA setup: {body}");
    let secret = body["data"]["secret"].as_str().expect("MFA secret");
    let secret_bytes = base32_decode(secret).expect("valid base32 secret");
    let code = totp_code_at(&secret_bytes, Utc::now().timestamp());

    let (status, body) = call(
        &app,
        Method::POST,
        "/api/v1/auth/mfa/enable",
        Some(&apj_unverified_access),
        None,
        Some(json!({ "code": code })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "MFA enable: {body}");

    let (status, body) = login(&app, "it_apj", "ApjPassword!123").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["mfa_required"], true);
    let mfa_token = body["data"]["mfa_token"]
        .as_str()
        .expect("MFA challenge")
        .to_string();
    let (status, body) = call(
        &app,
        Method::POST,
        "/api/v1/auth/mfa/verify",
        None,
        None,
        Some(json!({ "mfa_token": mfa_token, "code": code })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "MFA verify: {body}");
    let apj_access = body["data"]["access_token"]
        .as_str()
        .expect("verified APJ access")
        .to_string();

    let (status, body) = call(
        &app,
        Method::POST,
        "/api/v1/approvals/check",
        Some(&apj_access),
        None,
        Some(json!({ "document_type": "purchase_order", "maker_user_id": sales_a_id })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["data"]["allowed"], true,
        "APJ with MFA may approve another user's document: {body}"
    );

    let (status, body) = call(
        &app,
        Method::POST,
        "/api/v1/approvals/check",
        Some(&apj_access),
        None,
        Some(json!({ "document_type": "purchase_order", "maker_user_id": apj_id })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["data"]["allowed"], false,
        "maker cannot approve their own document"
    );

    // --- Idempotency replay and payload conflict ---------------------------
    let idempotent_payload = json!({
        "username": "it_idempotent",
        "email": "it_idempotent@example.com",
        "password": "Idempotent!123",
        "full_name": "Idempotent User",
        "role_ids": [sales_role],
        "branch_scopes": [branch_a],
    });
    let (status, first) = call(
        &app,
        Method::POST,
        "/api/v1/users",
        Some(&admin_access),
        Some("it-idem-key-1"),
        Some(idempotent_payload.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "idempotent create: {first}");
    let (status, replay) = call(
        &app,
        Method::POST,
        "/api/v1/users",
        Some(&admin_access),
        Some("it-idem-key-1"),
        Some(idempotent_payload),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "replay: {replay}");
    assert_eq!(
        first["data"]["id"], replay["data"]["id"],
        "same key + payload returns the first result"
    );
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE username = 'it_idempotent'")
            .fetch_one(&pool)
            .await
            .expect("count");
    assert_eq!(count, 1, "replay must not duplicate the user");

    let (status, _) = call(
        &app,
        Method::POST,
        "/api/v1/users",
        Some(&admin_access),
        Some("it-idem-key-1"),
        Some(json!({
            "username": "it_idempotent_other",
            "email": "it_idempotent_other@example.com",
            "password": "Idempotent!123",
            "full_name": "Other",
        })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "same key with a different payload is rejected"
    );

    let failed_payload = json!({
        "username": "it_short_password",
        "email": "it_short_password@example.com",
        "password": "short",
        "full_name": "Short Password",
    });
    let (status, _) = call(
        &app,
        Method::POST,
        "/api/v1/users",
        Some(&admin_access),
        Some("it-idem-key-2"),
        Some(failed_payload.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "password policy enforced");
    let status_text: String = sqlx::query_scalar(
        "SELECT status FROM idempotency_records WHERE idempotency_key = 'it-idem-key-2'",
    )
    .fetch_one(&pool)
    .await
    .expect("idempotency status");
    assert_eq!(
        status_text, "failed",
        "failed attempts are not left in progress"
    );

    // --- Audit chain and tamper detection ----------------------------------
    let (status, body) = call(
        &app,
        Method::GET,
        "/api/v1/audit-logs?per_page=100",
        Some(&admin_access),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "audit list: {body}");
    assert!(
        !body["data"].as_array().expect("audit rows").is_empty(),
        "mutations must be audited"
    );

    let (status, body) = call(
        &app,
        Method::POST,
        "/api/v1/audit-logs/verify-chain",
        Some(&admin_access),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "verify chain: {body}");
    assert_eq!(body["data"]["valid"], true, "fresh chain is valid");
    assert!(
        body["data"]["checked_entries"].as_u64().unwrap_or(0) > 0,
        "chain has entries"
    );

    sqlx::query("UPDATE audit_logs SET reason = 'tampered' WHERE sequence_no = 1")
        .execute(&pool)
        .await
        .expect("simulate tampering");
    let (status, body) = call(
        &app,
        Method::POST,
        "/api/v1/audit-logs/verify-chain",
        Some(&admin_access),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "verify tampered chain: {body}");
    assert_eq!(body["data"]["valid"], false, "tampering is detected");
    assert_eq!(
        body["data"]["first_invalid_sequence"], 1,
        "first tampered sequence is reported"
    );

    // --- Password rotation revokes live refresh tokens ---------------------
    let (status, body) = login(&app, "it_sales_a", "SalesPass!123").await;
    assert_eq!(status, StatusCode::OK);
    let pre_rotation_refresh = body["data"]["refresh_token"]
        .as_str()
        .expect("pre-rotation refresh")
        .to_string();

    let (status, body) = call(
        &app,
        Method::PUT,
        &format!("/api/v1/users/{sales_a_id}"),
        Some(&admin_access),
        None,
        Some(json!({ "password": "RotatedSales!123" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "password update: {body}");
    let (status, _) = call(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(json!({ "refresh_token": pre_rotation_refresh })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "password change revokes refresh tokens"
    );
    let (status, _) = login(&app, "it_sales_a", "RotatedSales!123").await;
    assert_eq!(status, StatusCode::OK, "new password works");

    // --- Auth rate limiting returns 429 ------------------------------------
    let mut limited_auth = auth_config();
    limited_auth.auth_rate_limit_max_attempts = 2;
    let limited_app = build_app_router(AppState::with_auth_config(
        app_config(),
        pool.clone(),
        limited_auth,
    ));
    for _ in 0..2 {
        let (status, _) = login(&limited_app, "it_rate_limited", "wrong-password").await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    let (status, _) = login(&limited_app, "it_rate_limited", "wrong-password").await;
    assert_eq!(
        status,
        StatusCode::TOO_MANY_REQUESTS,
        "third attempt is rate limited"
    );
}
