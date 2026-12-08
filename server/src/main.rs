//! Nightly Journal cross-platform Rust server binary.

use std::sync::Arc;

use nightly_journal_server::config::Settings;
use nightly_journal_server::mdns::{MdnsAdvertiser, MdnsSdAdvertiser, MdnsServiceConfig};
use nightly_journal_server::router::build_app_with_supervisor_and_tls;
use nightly_journal_server::tls::{TlsMaterial, serve_https};
use tokio::net::TcpListener;
use tracing::{info, warn};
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

    let tls_material = if settings.tls_enabled {
        let material = Arc::new(TlsMaterial::load_or_generate(
            &settings.tls_cert_dir,
            &settings.mdns_hostname,
        )?);
        info!(
            "Loaded local Root CA and leaf certificate for {} from {}",
            material.hostname(),
            settings.tls_cert_dir.display()
        );
        Some(material)
    } else {
        None
    };

    let (app, supervisor) =
        build_app_with_supervisor_and_tls(settings.clone(), tls_material.clone())?;

    let listener = TcpListener::bind(bind_target).await?;
    let bound_addr = listener.local_addr()?;

    let mdns_registration = if settings.mdns_enabled {
        match MdnsServiceConfig::new(
            &settings.mdns_hostname,
            &settings.mdns_service_name,
            bound_addr.port(),
            settings.tls_enabled,
        )
        .and_then(|cfg| MdnsSdAdvertiser::new().advertise(&cfg))
        {
            Ok(reg) => Some(reg),
            Err(err) => {
                warn!("mDNS advertisement disabled due to startup error: {err}");
                None
            }
        }
    } else {
        None
    };

    if let Some(material) = tls_material {
        let server_config = material.server_config()?;
        info!(
            "Nightly Journal Rust server listening on https://{bound_addr} (mDNS: https://{}:{})",
            material.hostname(),
            bound_addr.port()
        );
        serve_https(listener, app, server_config, shutdown_signal()).await?;
    } else {
        info!("Nightly Journal Rust server listening on http://{bound_addr}");
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    }

    if let Some(reg) = mdns_registration {
        reg.shutdown();
    }
    supervisor.shutdown().await;

    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    info!("Shutdown signal received; stopping Nightly Journal server.");
}
