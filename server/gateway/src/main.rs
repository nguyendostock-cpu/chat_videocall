//! Entrypoint for the `chat-gateway` modular monolith binary (`WP-09`).

use std::process::ExitCode;
use std::time::Duration;

use sqlx::postgres::PgPoolOptions;
use tokio::net::TcpListener;
use tracing::error;

use chat_common::error::AppError;
use chat_gateway::app::{RunningGateway, init_tracing, run_migrations, wait_for_shutdown_signal};
use chat_gateway::state::{AppState, GatewayConfig};

#[tokio::main]
async fn main() -> ExitCode {
    init_tracing();
    match run_gateway().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            error!(
                service = "gateway",
                error_code = err.error_code().as_str(),
                "chat-gateway exited with fatal startup error"
            );
            ExitCode::FAILURE
        }
    }
}

async fn run_gateway() -> Result<(), AppError> {
    let cfg = GatewayConfig::from_env()?;
    let pool = PgPoolOptions::new()
        .max_connections(cfg.db_max_connections)
        .acquire_timeout(Duration::from_secs(5))
        .connect(cfg.database_url.expose())
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    if cfg.run_migrations {
        run_migrations(&pool).await?;
    }

    let state = AppState::build(pool, &cfg).await?;
    let http_listener = TcpListener::bind(cfg.http_bind_addr)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    let metrics_listener = TcpListener::bind(cfg.metrics_bind_addr)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    let running =
        RunningGateway::start(state, &cfg, http_listener, metrics_listener, true, true).await?;

    let reason = wait_for_shutdown_signal().await;
    let _summary = running.shutdown(reason).await;
    Ok(())
}
