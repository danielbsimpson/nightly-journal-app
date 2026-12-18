#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Nightly Journal cross-platform Rust server and native system tray binary (ADR-0007).
//!
//! Runs the Axum HTTP/HTTPS server, mDNS advertiser, and managed AI sidecars on a
//! background multi-threaded Tokio runtime while running the native `tray-icon` / `tao`
//! event loop on the main thread (required on macOS and Windows). Pass `--no-tray` or
//! `--headless` (or set `TRAY_ENABLED=false`) to run in headless mode.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use nightly_journal_server::config::Settings;
use nightly_journal_server::mdns::{MdnsAdvertiser, MdnsSdAdvertiser, MdnsServiceConfig};
use nightly_journal_server::router::build_app_with_state_and_tls;
use nightly_journal_server::sleep::{OsSleepObserver, wire_sleep_lock};
use nightly_journal_server::tls::{TlsMaterial, serve_https};
use nightly_journal_server::tray::{SystemBrowserOpener, TrayController, run_tray_event_loop};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let headless_flag = std::env::args()
        .skip(1)
        .any(|arg| arg == "--no-tray" || arg == "--headless");

    let mut settings = Settings::from_env().map_err(std::io::Error::other)?;
    if headless_flag {
        settings.tray_enabled = false;
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    let (app, state, tls_material, listener, bound_addr, mdns_registration) =
        runtime.block_on(async {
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

            let (app, state) =
                build_app_with_state_and_tls(settings.clone(), tls_material.clone())?;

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

            Ok::<_, Box<dyn std::error::Error>>((
                app,
                state,
                tls_material,
                listener,
                bound_addr,
                mdns_registration,
            ))
        })?;

    let sleep_subscription = match wire_sleep_lock(&OsSleepObserver::new(), Arc::clone(&state)) {
        Ok(sub) => Some(sub),
        Err(err) => {
            warn!(
                "OS sleep/suspend lock observer unavailable ({err}); relying on wall-clock jump fallback."
            );
            None
        }
    };

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let server_running = Arc::new(AtomicBool::new(true));

    // Trigger clean shutdown on Ctrl+C in both tray and headless modes.
    let ctrl_c_tx = shutdown_tx.clone();
    runtime.spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            info!("Ctrl+C received; stopping Nightly Journal server.");
            let _ = ctrl_c_tx.send(true);
        }
    });

    // Run HTTP/HTTPS server on the background Tokio runtime.
    let server_shutdown_rx = shutdown_rx.clone();
    let server_running_flag = Arc::clone(&server_running);
    let server_error_shutdown_tx = shutdown_tx.clone();
    let server_task = runtime.spawn(async move {
        let result = if let Some(material) = tls_material {
            match material.server_config() {
                Ok(server_config) => {
                    info!(
                        "Nightly Journal Rust server listening on https://{bound_addr} (mDNS: https://{}:{})",
                        material.hostname(),
                        bound_addr.port()
                    );
                    serve_https(
                        listener,
                        app,
                        server_config,
                        wait_for_shutdown(server_shutdown_rx),
                    )
                    .await
                    .map_err(|err| std::io::Error::other(err.to_string()))
                }
                Err(err) => {
                    error!("Failed to build TLS server config: {err}");
                    Err(std::io::Error::other(err.to_string()))
                }
            }
        } else {
            info!("Nightly Journal Rust server listening on http://{bound_addr}");
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .with_graceful_shutdown(wait_for_shutdown(server_shutdown_rx))
            .await
        };

        server_running_flag.store(false, Ordering::Release);
        if result.is_err() {
            let _ = server_error_shutdown_tx.send(true);
        }
        result
    });

    if settings.tray_enabled {
        let controller = Arc::new(TrayController::new(
            Arc::clone(&state),
            bound_addr.port(),
            Arc::clone(&server_running),
            Arc::new(SystemBrowserOpener),
            shutdown_tx.clone(),
        ));
        if let Err(err) =
            run_tray_event_loop(controller, shutdown_rx.clone(), runtime.handle().clone())
        {
            warn!("Native system tray unavailable ({err}); continuing in headless mode.");
            runtime.block_on(wait_for_shutdown(shutdown_rx.clone()));
        }
    } else {
        info!("System tray disabled (--no-tray / TRAY_ENABLED=false); running headless.");
        runtime.block_on(wait_for_shutdown(shutdown_rx.clone()));
    }

    // Ensure graceful shutdown of HTTP server, sleep observer, mDNS, and managed AI sidecars.
    let _ = shutdown_tx.send(true);
    match runtime.block_on(server_task) {
        Ok(Ok(())) => {}
        Ok(Err(err)) => error!("Server exited with error: {err}"),
        Err(err) => error!("Server task panicked or was cancelled: {err}"),
    }

    drop(sleep_subscription);
    if let Some(reg) = mdns_registration {
        reg.shutdown();
    }
    runtime.block_on(state.supervisor.shutdown());
    info!("Nightly Journal shut down cleanly.");

    Ok(())
}

async fn wait_for_shutdown(mut shutdown_rx: watch::Receiver<bool>) {
    if *shutdown_rx.borrow() {
        return;
    }
    while shutdown_rx.changed().await.is_ok() {
        if *shutdown_rx.borrow() {
            break;
        }
    }
}
