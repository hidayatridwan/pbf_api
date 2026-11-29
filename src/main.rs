use std::error::Error;

use pbf_api::build_app_router;
use pbf_api::config::AppConfig;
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
    let state = AppState::new(config, db_pool);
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
