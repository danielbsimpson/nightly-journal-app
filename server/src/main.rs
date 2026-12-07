//! Nightly Journal cross-platform Rust server binary.

use nightly_journal_server::config::Settings;
use nightly_journal_server::router::build_app_with_supervisor;
use tokio::net::TcpListener;
use tracing::info;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let settings = Settings::from_env().map_err(std::io::Error::other)?;
    let bind_target = (settings.host.clone(), settings.port);
    let (app, supervisor) = build_app_with_supervisor(settings)?;

    let listener = TcpListener::bind(bind_target).await?;
    let bound_addr = listener.local_addr()?;
    info!("Nightly Journal Rust server listening on http://{bound_addr}");

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    supervisor.shutdown().await;

    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    info!("Shutdown signal received; stopping Nightly Journal server.");
}
