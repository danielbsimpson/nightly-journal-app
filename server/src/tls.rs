//! Local Root CA, leaf certificate persistence, iOS configuration profile export,
//! and `rustls` HTTPS serving for the Nightly Journal server (ADR-0006).

use std::fs;
use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use axum::Router;
use axum::extract::{ConnectInfo, Request};
use base64::Engine;
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose,
    Ia5String, IsCa, KeyPair, KeyUsagePurpose, PKCS_ECDSA_P256_SHA256, SanType,
};
use rustls::ServerConfig;
use rustls::pki_types::CertificateDer;
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tower::ServiceExt;
use tracing::{debug, warn};

const CA_CERT_FILE: &str = "ca-cert.pem";
const CA_KEY_FILE: &str = "ca-key.pem";
const LEAF_CERT_FILE: &str = "server-cert.pem";
const LEAF_KEY_FILE: &str = "server-key.pem";
const LEAF_HOSTNAME_FILE: &str = "server-hostname.txt";

/// Root CA validity window: 10 years.
const CA_VALIDITY_SECS: u64 = 10 * 365 * 24 * 3600;
/// Leaf certificate validity window: 390 days (within Apple's 398-day / 825-day iOS limits).
const LEAF_VALIDITY_SECS: u64 = 390 * 24 * 3600;
/// Clock-skew cushion for `not_before`: 1 hour in the past.
const NOT_BEFORE_SKEW_SECS: u64 = 3600;

#[derive(Debug, Clone)]
pub struct TlsMaterial {
    hostname: String,
    ca_cert_pem: String,
    ca_cert_der: Vec<u8>,
    leaf_cert_pem: String,
    leaf_key_pem: String,
}

impl TlsMaterial {
    /// Load persisted Root CA and leaf certificate from `cert_dir`, generating them on first run.
    ///
    /// If the Root CA already exists but the configured `.local` hostname changed (or the leaf
    /// certificate is missing), only the leaf certificate is re-issued using the existing Root CA
    /// so iOS devices do not need to re-trust the Root CA.
    pub fn load_or_generate(cert_dir: &Path, hostname: &str) -> io::Result<Self> {
        let normalized_hostname = normalize_local_hostname(hostname)?;
        fs::create_dir_all(cert_dir)?;

        let ca_cert_path = cert_dir.join(CA_CERT_FILE);
        let ca_key_path = cert_dir.join(CA_KEY_FILE);
        let leaf_cert_path = cert_dir.join(LEAF_CERT_FILE);
        let leaf_key_path = cert_dir.join(LEAF_KEY_FILE);
        let leaf_hostname_path = cert_dir.join(LEAF_HOSTNAME_FILE);

        let (ca_cert_pem, ca_key_pem, ca_was_generated) =
            if ca_cert_path.exists() && ca_key_path.exists() {
                (
                    fs::read_to_string(&ca_cert_path)?,
                    fs::read_to_string(&ca_key_path)?,
                    false,
                )
            } else {
                let (cert_pem, key_pem) = generate_root_ca()?;
                write_file_atomic(&ca_cert_path, cert_pem.as_bytes())?;
                write_file_atomic(&ca_key_path, key_pem.as_bytes())?;
                (cert_pem, key_pem, true)
            };

        let ca_cert_der = extract_first_cert_der(&ca_cert_pem)?;

        let persisted_hostname = fs::read_to_string(&leaf_hostname_path)
            .ok()
            .map(|s| s.trim().to_string());

        let can_reuse_leaf = !ca_was_generated
            && leaf_cert_path.exists()
            && leaf_key_path.exists()
            && persisted_hostname.as_deref() == Some(normalized_hostname.as_str());

        let (leaf_cert_pem, leaf_key_pem) = if can_reuse_leaf {
            (
                fs::read_to_string(&leaf_cert_path)?,
                fs::read_to_string(&leaf_key_path)?,
            )
        } else {
            let (cert_pem, key_pem) =
                generate_leaf_cert(&normalized_hostname, &ca_cert_pem, &ca_key_pem)?;
            write_file_atomic(&leaf_cert_path, cert_pem.as_bytes())?;
            write_file_atomic(&leaf_key_path, key_pem.as_bytes())?;
            write_file_atomic(&leaf_hostname_path, normalized_hostname.as_bytes())?;
            (cert_pem, key_pem)
        };

        Ok(Self {
            hostname: normalized_hostname,
            ca_cert_pem,
            ca_cert_der,
            leaf_cert_pem,
            leaf_key_pem,
        })
    }

    pub fn hostname(&self) -> &str {
        &self.hostname
    }

    pub fn ca_cert_pem(&self) -> &str {
        &self.ca_cert_pem
    }

    pub fn ca_cert_der(&self) -> &[u8] {
        &self.ca_cert_der
    }

    pub fn leaf_cert_pem(&self) -> &str {
        &self.leaf_cert_pem
    }

    pub fn leaf_key_pem(&self) -> &str {
        &self.leaf_key_pem
    }

    /// Build a one-tap downloadable iOS `.mobileconfig` XML profile embedding the Root CA.
    pub fn ios_mobileconfig(&self) -> String {
        let cert_b64 = base64::engine::general_purpose::STANDARD.encode(&self.ca_cert_der);
        let root_uuid = uuid::Uuid::new_v4().to_string().to_uppercase();
        let profile_uuid = uuid::Uuid::new_v4().to_string().to_uppercase();
        let hostname = xml_escape(&self.hostname);

        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>PayloadContent</key>
  <array>
    <dict>
      <key>PayloadCertificateFileName</key>
      <string>nightly-journal-ca.crt</string>
      <key>PayloadContent</key>
      <data>{cert_b64}</data>
      <key>PayloadDescription</key>
      <string>Adds the Nightly Journal local Root CA for {hostname}.</string>
      <key>PayloadDisplayName</key>
      <string>Nightly Journal Local Root CA</string>
      <key>PayloadIdentifier</key>
      <string>com.nightlyjournal.local-ca.root</string>
      <key>PayloadType</key>
      <string>com.apple.security.root</string>
      <key>PayloadUUID</key>
      <string>{root_uuid}</string>
      <key>PayloadVersion</key>
      <integer>1</integer>
    </dict>
  </array>
  <key>PayloadDescription</key>
  <string>Installs the local Root CA so Safari and the Nightly Journal PWA trust HTTPS on {hostname}.</string>
  <key>PayloadDisplayName</key>
  <string>Nightly Journal Local Root CA</string>
  <key>PayloadIdentifier</key>
  <string>com.nightlyjournal.local-ca</string>
  <key>PayloadOrganization</key>
  <string>Nightly Journal</string>
  <key>PayloadRemovalDisallowed</key>
  <false/>
  <key>PayloadType</key>
  <string>Configuration</string>
  <key>PayloadUUID</key>
  <string>{profile_uuid}</string>
  <key>PayloadVersion</key>
  <integer>1</integer>
</dict>
</plist>
"#
        )
    }

    /// Build a `rustls::ServerConfig` presenting the leaf certificate and local Root CA chain.
    pub fn server_config(&self) -> io::Result<Arc<ServerConfig>> {
        let mut chain_cursor = io::Cursor::new(self.leaf_cert_pem.as_bytes());
        let mut cert_chain: Vec<CertificateDer<'static>> = rustls_pemfile::certs(&mut chain_cursor)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;

        cert_chain.push(CertificateDer::from(self.ca_cert_der.clone()));

        let mut key_cursor = io::Cursor::new(self.leaf_key_pem.as_bytes());
        let private_key = rustls_pemfile::private_key(&mut key_cursor)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Leaf private key PEM contains no private key.",
                )
            })?;

        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());

        let mut config = ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|err| io::Error::other(format!("Failed to configure TLS versions: {err}")))?
            .with_no_client_auth()
            .with_single_cert(cert_chain, private_key)
            .map_err(|err| {
                io::Error::other(format!("Failed to configure TLS cert chain: {err}"))
            })?;

        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Arc::new(config))
    }
}

/// Serve an Axum `Router` over HTTPS using `tokio-rustls` until `shutdown` resolves.
pub async fn serve_https<F>(
    listener: TcpListener,
    app: Router,
    server_config: Arc<ServerConfig>,
    shutdown: F,
) -> io::Result<()>
where
    F: Future<Output = ()> + Send,
{
    let acceptor = TlsAcceptor::from(server_config);
    tokio::pin!(shutdown);

    loop {
        tokio::select! {
            _ = &mut shutdown => {
                break;
            }
            accepted = listener.accept() => {
                let (tcp_stream, peer_addr) = match accepted {
                    Ok(pair) => pair,
                    Err(err) => {
                        warn!("TLS listener accept error: {err}");
                        continue;
                    }
                };

                let acceptor = acceptor.clone();
                let app = app.clone();
                tokio::spawn(async move {
                    let tls_stream = match acceptor.accept(tcp_stream).await {
                        Ok(stream) => stream,
                        Err(err) => {
                            debug!("TLS handshake failed from {peer_addr}: {err}");
                            return;
                        }
                    };

                    let io = TokioIo::new(tls_stream);
                    let service = service_fn(move |mut req: Request<Incoming>| {
                        req.extensions_mut().insert(ConnectInfo(peer_addr));
                        let router = app.clone();
                        async move { router.oneshot(req).await }
                    });

                    if let Err(err) = http1::Builder::new().serve_connection(io, service).await {
                        debug!("HTTPS connection error from {peer_addr}: {err}");
                    }
                });
            }
        }
    }

    Ok(())
}

/// Normalize a hostname to a clean lowercase `.local` DNS name (without trailing dot).
pub fn normalize_local_hostname(raw: &str) -> io::Result<String> {
    let trimmed = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    if trimmed.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "mDNS hostname must not be empty.",
        ));
    }
    let with_suffix = if trimmed.ends_with(".local") {
        trimmed
    } else {
        format!("{trimmed}.local")
    };

    let labels: Vec<&str> = with_suffix.split('.').collect();
    if labels.len() < 2
        || labels.iter().any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Invalid mDNS .local hostname: '{raw}'"),
        ));
    }

    Ok(with_suffix)
}

fn generate_root_ca() -> io::Result<(String, String)> {
    let key_pair = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)
        .map_err(|err| io::Error::other(format!("Failed to generate Root CA key pair: {err}")))?;

    let mut params = CertificateParams::default();
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, "Nightly Journal Local Root CA");
    dn.push(DnType::OrganizationName, "Nightly Journal");
    params.distinguished_name = dn;
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];

    let now = SystemTime::now();
    params.not_before = (now - Duration::from_secs(NOT_BEFORE_SKEW_SECS)).into();
    params.not_after = (now + Duration::from_secs(CA_VALIDITY_SECS)).into();

    let cert = params
        .self_signed(&key_pair)
        .map_err(|err| io::Error::other(format!("Failed to self-sign Root CA: {err}")))?;

    Ok((cert.pem(), key_pair.serialize_pem()))
}

fn generate_leaf_cert(
    hostname: &str,
    ca_cert_pem: &str,
    ca_key_pem: &str,
) -> io::Result<(String, String)> {
    let ca_key = KeyPair::from_pem(ca_key_pem)
        .map_err(|err| io::Error::other(format!("Failed to load Root CA private key: {err}")))?;
    let ca_params = CertificateParams::from_ca_cert_pem(ca_cert_pem)
        .map_err(|err| io::Error::other(format!("Failed to parse Root CA certificate: {err}")))?;
    let ca_cert = ca_params
        .self_signed(&ca_key)
        .map_err(|err| io::Error::other(format!("Failed to reconstruct Root CA signer: {err}")))?;

    let leaf_key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)
        .map_err(|err| io::Error::other(format!("Failed to generate leaf key pair: {err}")))?;

    let mut params = CertificateParams::default();
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, hostname);
    dn.push(DnType::OrganizationName, "Nightly Journal");
    params.distinguished_name = dn;
    params.is_ca = IsCa::NoCa;
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];

    params.subject_alt_names = vec![
        SanType::DnsName(
            Ia5String::try_from(hostname.to_string())
                .map_err(|err| io::Error::new(io::ErrorKind::InvalidInput, err.to_string()))?,
        ),
        SanType::DnsName(
            Ia5String::try_from("localhost".to_string())
                .map_err(|err| io::Error::new(io::ErrorKind::InvalidInput, err.to_string()))?,
        ),
        SanType::IpAddress(IpAddr::V4(Ipv4Addr::LOCALHOST)),
        SanType::IpAddress(IpAddr::V6(Ipv6Addr::LOCALHOST)),
    ];

    let now = SystemTime::now();
    params.not_before = (now - Duration::from_secs(NOT_BEFORE_SKEW_SECS)).into();
    params.not_after = (now + Duration::from_secs(LEAF_VALIDITY_SECS)).into();

    let cert = params
        .signed_by(&leaf_key, &ca_cert, &ca_key)
        .map_err(|err| io::Error::other(format!("Failed to sign leaf certificate: {err}")))?;

    Ok((cert.pem(), leaf_key.serialize_pem()))
}

fn extract_first_cert_der(pem: &str) -> io::Result<Vec<u8>> {
    let mut cursor = io::Cursor::new(pem.as_bytes());
    let cert = rustls_pemfile::certs(&mut cursor)
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "PEM contains no certificate."))?
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    Ok(cert.as_ref().to_vec())
}

fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn write_file_atomic(path: &Path, content: &[u8]) -> io::Result<()> {
    let tmp_path: PathBuf = path.with_extension("tmp");
    fs::write(&tmp_path, content)?;
    fs::rename(&tmp_path, path)?;
    Ok(())
}
