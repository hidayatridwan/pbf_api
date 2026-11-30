use std::error::Error;

use pbf_api::build_app_router;
use pbf_api::config::{AppConfig, AuthConfig};
use pbf_api::modules::iam::infrastructure::seed_super_admin;
use pbf_api::state::{AppState, connect_pg_pool};
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let _ = dotenvy::dotenv();

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("pbf_api=info,tower_http=info,sqlx=warn")),
        )
        .with_target(true)
        .init();

    let config = AppConfig::from_env()?;
    let addr = config.socket_addr()?;

    tracing::info!(
        environment = config.env.as_str(),
        address = %addr,
        "Starting PBF ERP API server"
    );

    let db_pool = connect_pg_pool(&config).await?;

    // Apply pending migrations through the privileged migrator role. The
    // runtime pool never owns the schema or the audit tables (Section 6.4 D).
    match &config.migrator_database_url {
        Some(migrator_url) => {
            let migrator_pool = sqlx::postgres::PgPoolOptions::new()
                .max_connections(2)
                .connect(migrator_url)
                .await?;
            sqlx::migrate!("./migrations").run(&migrator_pool).await?;
            migrator_pool.close().await;
        }
        None => {
            tracing::warn!(
                "MIGRATOR_DATABASE_URL is not set; applying migrations with the runtime role"
            );
            sqlx::migrate!("./migrations").run(&db_pool).await?;
        }
    }

    // Seed the initial super admin from the environment when configured (Q10).
    // Neither step logs any secret.
    let auth_config = AuthConfig::from_env(config.env)?;
    match seed_super_admin(
        &db_pool,
        auth_config.seed_admin_username.as_deref(),
        auth_config.seed_admin_email.as_deref(),
        auth_config.seed_admin_password.as_deref(),
    )
    .await
    {
        Ok(true) => tracing::info!("Seeded the initial super admin account"),
        Ok(false) => {}
        Err(error) => tracing::warn!(error = ?error, "Super admin seeding skipped"),
    }

    let state = AppState::with_auth_config(config, db_pool, auth_config);
    let app = build_app_router(state);

    let listener = TcpListener::bind(addr).await?;
    tracing::info!(address = %addr, "HTTP server listening");

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    tracing::info!("HTTP server shut down cleanly");
    Ok(())
}

async fn shutdown_signal() {
    if let Err(err) = tokio::signal::ctrl_c().await {
        tracing::error!(error = %err, "Failed to listen for shutdown signal");
    }
    tracing::info!("Shutdown signal received, draining in-flight requests");
}
