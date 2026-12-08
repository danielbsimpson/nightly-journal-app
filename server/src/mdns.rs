//! Cross-platform mDNS `.local` discovery behind a thin adapter over `mdns-sd` (ADR-0006).

use std::io;
use std::time::Duration;

use mdns_sd::{ServiceDaemon, ServiceInfo};
use tracing::{info, warn};

use crate::tls::normalize_local_hostname;

/// Configuration for advertising the Nightly Journal server over mDNS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdnsServiceConfig {
    hostname: String,
    service_name: String,
    port: u16,
    tls_enabled: bool,
}

impl MdnsServiceConfig {
    pub fn new(
        hostname: &str,
        service_name: &str,
        port: u16,
        tls_enabled: bool,
    ) -> io::Result<Self> {
        let normalized = normalize_local_hostname(hostname)?;
        let trimmed_name = service_name.trim();
        if trimmed_name.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "mDNS service name must not be empty.",
            ));
        }

        Ok(Self {
            hostname: normalized,
            service_name: trimmed_name.to_string(),
            port,
            tls_enabled,
        })
    }

    /// Normalized `.local` hostname without a trailing dot (e.g., `nightly-journal.local`).
    pub fn hostname(&self) -> &str {
        &self.hostname
    }

    /// Fully-qualified mDNS host name with trailing dot (e.g., `nightly-journal.local.`).
    pub fn host_fqdn(&self) -> String {
        format!("{}.", self.hostname)
    }

    /// Service type advertised over DNS-SD (`_https._tcp.local.` or `_http._tcp.local.`).
    pub fn service_type(&self) -> &'static str {
        if self.tls_enabled {
            "_https._tcp.local."
        } else {
            "_http._tcp.local."
        }
    }

    pub fn service_name(&self) -> &str {
        &self.service_name
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

/// Active mDNS advertisement handle. Call `shutdown` to unregister cleanly.
pub trait MdnsRegistration: Send {
    fn shutdown(self: Box<Self>);
}

/// Thin adapter trait for mDNS service advertisement so lifecycle logic stays testable.
pub trait MdnsAdvertiser: Send + Sync {
    fn advertise(&self, config: &MdnsServiceConfig) -> io::Result<Box<dyn MdnsRegistration>>;
}

/// Cross-platform mDNS advertiser backed by `mdns-sd`.
#[derive(Debug, Default, Clone, Copy)]
pub struct MdnsSdAdvertiser;

impl MdnsSdAdvertiser {
    pub fn new() -> Self {
        Self
    }
}

struct MdnsSdRegistration {
    daemon: ServiceDaemon,
    fullname: String,
}

impl MdnsRegistration for MdnsSdRegistration {
    fn shutdown(self: Box<Self>) {
        match self.daemon.unregister(&self.fullname) {
            Ok(receiver) => {
                let _ = receiver.recv_timeout(Duration::from_millis(500));
            }
            Err(err) => {
                warn!("Failed to unregister mDNS service {}: {err}", self.fullname);
            }
        }
        if let Err(err) = self.daemon.shutdown() {
            warn!("Failed to shut down mDNS daemon cleanly: {err}");
        }
    }
}

impl MdnsAdvertiser for MdnsSdAdvertiser {
    fn advertise(&self, config: &MdnsServiceConfig) -> io::Result<Box<dyn MdnsRegistration>> {
        let daemon = ServiceDaemon::new()
            .map_err(|err| io::Error::other(format!("Failed to start mDNS daemon: {err}")))?;

        let properties = [("path", "/")];
        let service_info = ServiceInfo::new(
            config.service_type(),
            config.service_name(),
            &config.host_fqdn(),
            "",
            config.port(),
            &properties[..],
        )
        .map_err(|err| io::Error::other(format!("Failed to build mDNS service info: {err}")))?
        .enable_addr_auto();

        let fullname = service_info.get_fullname().to_string();
        daemon
            .register(service_info)
            .map_err(|err| io::Error::other(format!("Failed to register mDNS service: {err}")))?;

        info!(
            "Advertising mDNS service '{}' at {}:{}",
            fullname,
            config.hostname(),
            config.port()
        );

        Ok(Box::new(MdnsSdRegistration { daemon, fullname }))
    }
}
