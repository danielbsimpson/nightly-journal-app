use std::io;
use std::sync::{Arc, Mutex};

use nightly_journal_server::mdns::{
    MdnsAdvertiser, MdnsRegistration, MdnsSdAdvertiser, MdnsServiceConfig,
};

struct RecordingAdvertiser {
    registered: Arc<Mutex<Vec<MdnsServiceConfig>>>,
    unregistered: Arc<Mutex<Vec<String>>>,
}

struct RecordingRegistration {
    hostname: String,
    unregistered: Arc<Mutex<Vec<String>>>,
}

impl MdnsRegistration for RecordingRegistration {
    fn shutdown(self: Box<Self>) {
        self.unregistered.lock().unwrap().push(self.hostname);
    }
}

impl MdnsAdvertiser for RecordingAdvertiser {
    fn advertise(&self, config: &MdnsServiceConfig) -> io::Result<Box<dyn MdnsRegistration>> {
        self.registered.lock().unwrap().push(config.clone());
        Ok(Box::new(RecordingRegistration {
            hostname: config.hostname().to_string(),
            unregistered: Arc::clone(&self.unregistered),
        }))
    }
}

#[test]
fn mdns_service_config_normalizes_local_hostname_and_selects_service_type() {
    let https = MdnsServiceConfig::new("Nightly-Journal", "Nightly Journal", 8443, true).unwrap();
    assert_eq!(https.hostname(), "nightly-journal.local");
    assert_eq!(https.host_fqdn(), "nightly-journal.local.");
    assert_eq!(https.service_type(), "_https._tcp.local.");
    assert_eq!(https.service_name(), "Nightly Journal");
    assert_eq!(https.port(), 8443);

    let http = MdnsServiceConfig::new("studio.local.", "Studio Journal", 8000, false).unwrap();
    assert_eq!(http.hostname(), "studio.local");
    assert_eq!(http.host_fqdn(), "studio.local.");
    assert_eq!(http.service_type(), "_http._tcp.local.");

    assert!(MdnsServiceConfig::new("   ", "Nightly Journal", 8000, true).is_err());
    assert!(MdnsServiceConfig::new("bad host!.local", "Nightly Journal", 8000, true).is_err());
}

#[test]
fn mdns_advertiser_trait_registers_and_cleanly_shuts_down() {
    let registered = Arc::new(Mutex::new(Vec::new()));
    let unregistered = Arc::new(Mutex::new(Vec::new()));
    let advertiser = RecordingAdvertiser {
        registered: Arc::clone(&registered),
        unregistered: Arc::clone(&unregistered),
    };

    let config =
        MdnsServiceConfig::new("nightly-journal.local", "Nightly Journal", 8000, true).unwrap();
    let registration = advertiser.advertise(&config).unwrap();
    assert_eq!(registered.lock().unwrap().len(), 1);
    assert_eq!(
        registered.lock().unwrap()[0].hostname(),
        "nightly-journal.local"
    );
    assert!(unregistered.lock().unwrap().is_empty());

    registration.shutdown();
    assert_eq!(*unregistered.lock().unwrap(), vec!["nightly-journal.local"]);

    // Verify the concrete mdns-sd adapter is constructible
    let _real = MdnsSdAdvertiser::new();
}
