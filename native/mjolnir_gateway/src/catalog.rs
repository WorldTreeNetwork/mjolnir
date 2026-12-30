//! Certificate selection for TLS and QUIC. One catalog is updated in place
//! and shared by both listeners.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use arc_swap::ArcSwap;
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls::ServerConfig;

use crate::config::{cert_host_covers, CertEntry};
use crate::tls::{build_certified_key, should_refuse_handshake, CertMetadata, TlsError};

#[derive(Clone)]
pub struct Material {
    pub key: Arc<CertifiedKey>,
    pub sans: Vec<String>,
    pub not_before: SystemTime,
    pub not_after: SystemTime,
    /// SHA-256 of the leaf, in lowercase hex.
    pub sha256: String,
    /// The CA's name in the leaf, as text.
    pub issuer_dn: String,
    /// What produced a stored certificate. `Unknown` for every other kind.
    pub produced_by: crate::store::ProducedBy,
}

#[derive(Clone, Default)]
pub struct Catalog {
    /// Exact `[[cert]]` entries, including a last-good copy when the files
    /// cannot be re-read.
    pub exact: HashMap<String, Material>,
    /// Stored per-name bundles, keyed by the single name (`*.apex` included).
    pub stored: HashMap<String, Material>,
    pub combined: Option<Material>,
    /// Static `[tls]` certificate. When ACME is off this is the default for
    /// every name an exact `[[cert]]` does not cover.
    pub static_cert: Option<Material>,
    /// Apex suffixes in declaration order.
    pub apexes: Vec<String>,
    pub fail_within: Duration,
    /// When false, stored bundles and the combined certificate are not served.
    pub acme_enabled: bool,
}

pub struct CatalogResolver {
    catalog: Arc<ArcSwap<Catalog>>,
}

impl CatalogResolver {
    pub fn new(catalog: Arc<ArcSwap<Catalog>>) -> Self {
        Self { catalog }
    }

    pub fn handle(&self) -> Arc<ArcSwap<Catalog>> {
        Arc::clone(&self.catalog)
    }

    pub fn certificate_for(&self, sni: Option<&str>, now: SystemTime) -> Option<Arc<CertifiedKey>> {
        select(&self.catalog.load(), sni, now).map(|m| Arc::clone(&m.key))
    }
}

impl ResolvesServerCert for CatalogResolver {
    fn resolve(&self, client_hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        self.certificate_for(client_hello.server_name(), SystemTime::now())
    }
}

impl std::fmt::Debug for CatalogResolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CatalogResolver").finish_non_exhaustive()
    }
}

/// TLS `ServerConfig` whose resolver is shared by cloning. QUIC takes a clone
/// of the same config the TCP acceptor holds.
pub fn server_config(resolver: Arc<CatalogResolver>, session_cache: usize) -> Arc<ServerConfig> {
    let mut config = ServerConfig::builder()
        .with_no_client_auth()
        .with_cert_resolver(resolver);
    config.session_storage = rustls::server::ServerSessionMemoryCache::new(session_cache);
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    config.max_early_data_size = 0;
    Arc::new(config)
}

pub fn select<'a>(
    catalog: &'a Catalog,
    sni: Option<&str>,
    now: SystemTime,
) -> Option<&'a Material> {
    sni.and_then(|name| named(catalog, name, now))
        .or_else(|| default_cert(catalog, now))
}

/// The certificate [`select`] finds for the name itself, without the default.
pub fn named<'a>(catalog: &'a Catalog, sni: &str, now: SystemTime) -> Option<&'a Material> {
    let name = sni.trim().trim_end_matches('.').to_ascii_lowercase();
    if name.is_empty() {
        return None;
    }
    exact_then_stored(catalog, &name, now)
}

fn exact_then_stored<'a>(
    catalog: &'a Catalog,
    name: &str,
    now: SystemTime,
) -> Option<&'a Material> {
    if let Some(cert) = catalog.exact.get(name) {
        if usable(cert, name, catalog.fail_within, now) {
            return Some(cert);
        }
    }
    if !catalog.acme_enabled {
        return None;
    }
    if let Some(cert) = catalog.stored.get(name) {
        if usable(cert, name, catalog.fail_within, now) {
            return Some(cert);
        }
    }
    if let Some(parent) = one_label_parent(name) {
        let wild = format!("*.{parent}");
        if let Some(cert) = catalog.stored.get(&wild) {
            if usable(cert, name, catalog.fail_within, now) {
                return Some(cert);
            }
        }
    }
    if let Some(cert) = catalog.combined.as_ref() {
        if usable(cert, name, catalog.fail_within, now) {
            return Some(cert);
        }
    }
    None
}

fn dates_ok(cert: &Material, fail_within: Duration, now: SystemTime) -> bool {
    now >= cert.not_before && !should_refuse_handshake(cert.not_after, fail_within, now)
}

/// The certificate for a client that names no host, or one nothing covers.
pub fn default_cert(catalog: &Catalog, now: SystemTime) -> Option<&Material> {
    if !catalog.acme_enabled {
        return catalog
            .static_cert
            .as_ref()
            .filter(|cert| dates_ok(cert, catalog.fail_within, now));
    }
    for apex in &catalog.apexes {
        if let Some(found) = exact_then_stored(catalog, apex, now) {
            return Some(found);
        }
    }
    // No apex matched. Keep the first usable certificate, combined included,
    // even when it has no apex SAN. DNS names are required only to index a name.
    if let Some(cert) = catalog.combined.as_ref() {
        if dates_ok(cert, catalog.fail_within, now) {
            return Some(cert);
        }
    }
    let mut stored: Vec<&String> = catalog.stored.keys().collect();
    stored.sort();
    for name in stored {
        if let Some(cert) = catalog.stored.get(name) {
            if dates_ok(cert, catalog.fail_within, now) {
                return Some(cert);
            }
        }
    }
    catalog
        .static_cert
        .as_ref()
        .filter(|cert| dates_ok(cert, catalog.fail_within, now))
}

fn usable(cert: &Material, name: &str, fail_within: Duration, now: SystemTime) -> bool {
    if now < cert.not_before {
        return false;
    }
    if should_refuse_handshake(cert.not_after, fail_within, now) {
        return false;
    }
    cert.sans.iter().any(|san| cert_host_covers(san, name))
}

fn one_label_parent(name: &str) -> Option<&str> {
    let (label, rest) = name.split_once('.')?;
    if label.is_empty() || rest.is_empty() || label.contains('*') || !rest.contains('.') {
        return None;
    }
    Some(rest)
}

/// The one certificate check. A key is accepted when rustls can build a
/// `CertifiedKey` from it and `keys_match` succeeds, which is every format
/// rustls itself accepts (PKCS#8, PKCS#1, SEC1).
pub fn material_from_pem(chain_and_or_separate: &[u8], key_pem: Option<&[u8]>) -> Option<Material> {
    let (chain, key) = split_pem(chain_and_or_separate, key_pem)?;
    let (certified, not_after) = build_certified_key(&chain, &key).ok()?;
    if certified.keys_match().is_err() {
        return None;
    }
    let meta = metadata_of(&chain).ok()?;
    if meta.not_after <= meta.not_before {
        return None;
    }
    let (sans, issuer_dn) = leaf_names(&chain).ok()?;
    Some(Material {
        key: certified,
        sans,
        not_before: meta.not_before,
        not_after,
        sha256: meta.fingerprint_sha256,
        issuer_dn,
        produced_by: Default::default(),
    })
}

/// Sole requested name, matching key, and dates that have already started and
/// are strictly newer than a valid incumbent.
pub fn acceptable_replacement(
    pem: &[u8],
    name: &str,
    incumbent_not_after: Option<SystemTime>,
    now: SystemTime,
) -> Option<Material> {
    let material = material_from_pem(pem, None)?;
    if !sole_san(&material, name) {
        return None;
    }
    if now < material.not_before || material.not_after <= now {
        return None;
    }
    if let Some(previous) = incumbent_not_after {
        if material.not_after <= previous {
            return None;
        }
    }
    Some(material)
}

pub fn sole_san(material: &Material, name: &str) -> bool {
    material.sans.len() == 1
        && material
            .sans
            .iter()
            .any(|san| san.eq_ignore_ascii_case(name))
}

/// `(not_before, not_after)` of a stored bundle, for scheduling and for
/// comparing with a replacement. A bundle for other names, or one that is not
/// valid yet, has none: it is treated as no certificate.
pub fn schedule_window(
    pem: &[u8],
    name: &str,
    now: SystemTime,
) -> Option<(SystemTime, SystemTime)> {
    let material = material_from_pem(pem, None)?;
    if !sole_san(&material, name) || now < material.not_before {
        return None;
    }
    Some((material.not_before, material.not_after))
}

fn split_pem(bytes: &[u8], key_pem: Option<&[u8]>) -> Option<(Vec<u8>, Vec<u8>)> {
    if let Some(key) = key_pem {
        return Some((bytes.to_vec(), key.to_vec()));
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let key_start = text.find("-----BEGIN ")?;
    let cert_start = text.find("-----BEGIN CERTIFICATE-----")?;
    if key_start < cert_start {
        Some((
            text.as_bytes()[cert_start..].to_vec(),
            text.as_bytes()[..cert_start].to_vec(),
        ))
    } else {
        let key_at = text[cert_start + 1..]
            .find("-----BEGIN ")
            .map(|i| cert_start + 1 + i)?;
        Some((
            text.as_bytes()[..key_at].to_vec(),
            text.as_bytes()[key_at..].to_vec(),
        ))
    }
}

fn metadata_of(chain_pem: &[u8]) -> Result<CertMetadata, TlsError> {
    let certs = crate::tls::parse_cert_chain(chain_pem)?;
    crate::tls::extract_cert_metadata(certs[0].as_ref())
}

/// The DNS names of the leaf and the name of its CA.
fn leaf_names(chain_pem: &[u8]) -> Result<(Vec<String>, String), TlsError> {
    use x509_parser::prelude::*;
    let certs = crate::tls::parse_cert_chain(chain_pem)?;
    let (_, cert) = X509Certificate::from_der(certs[0].as_ref())
        .map_err(|e| TlsError::CertParse(e.to_string()))?;
    let mut sans = Vec::new();
    if let Ok(Some(san)) = cert.subject_alternative_name() {
        for name in &san.value.general_names {
            if let GeneralName::DNSName(dns) = name {
                sans.push(dns.to_ascii_lowercase());
            }
        }
    }
    Ok((sans, cert.issuer().to_string()))
}

/// How the static primary was read. `Failed` keeps the previous material when
/// the path is still configured.
#[derive(Clone, Copy)]
pub enum StaticLoad<'a> {
    Unconfigured,
    Loaded(&'a Material),
    Failed,
}

/// Rebuild the catalog. A `[[cert]]` whose files are unreadable, whose key
/// does not match, or whose SANs do not cover the declared host keeps the
/// previous entry. With ACME off, stored names and the combined certificate
/// are left out.
#[allow(clippy::too_many_arguments)]
pub fn rebuild(
    previous: &Catalog,
    extras: &[CertEntry],
    stored_pem: &[(String, Vec<u8>)],
    combined: Option<Material>,
    static_cert: StaticLoad<'_>,
    apexes: Vec<String>,
    fail_within: Duration,
    acme_enabled: bool,
) -> Catalog {
    let mut exact = HashMap::new();
    for entry in extras {
        match load_extra(entry) {
            Some(material) => {
                exact.insert(entry.host.clone(), material);
            }
            None => {
                if let Some(prev) = previous.exact.get(&entry.host) {
                    exact.insert(entry.host.clone(), prev.clone());
                }
            }
        }
    }
    let mut stored = HashMap::new();
    if acme_enabled {
        for (name, pem) in stored_pem {
            if let Some(material) = material_from_pem(pem, None) {
                if sole_san(&material, name) {
                    stored.insert(name.clone(), material);
                }
            }
        }
    }
    let static_cert = match static_cert {
        StaticLoad::Unconfigured => None,
        StaticLoad::Loaded(material) => Some(material.clone()),
        StaticLoad::Failed => previous.static_cert.clone(),
    };
    Catalog {
        exact,
        stored,
        combined: if acme_enabled { combined } else { None },
        static_cert,
        apexes,
        fail_within,
        acme_enabled,
    }
}

/// Insert one stored name into a copy of the catalog. The caller is the
/// serving loop; the issuer does not call this.
pub fn insert_material(catalog: &Catalog, name: &str, material: Material) -> Catalog {
    let mut next = catalog.clone();
    if next.acme_enabled {
        next.stored.insert(name.to_owned(), material);
    }
    next
}

fn load_extra(entry: &CertEntry) -> Option<Material> {
    let chain = crate::files::read_regular(&entry.cert_path, crate::files::MAX_PEM).ok()?;
    let key = crate::files::read_regular(&entry.key_path, crate::files::MAX_PEM).ok()?;
    let material = material_from_pem(&chain, Some(&key))?;
    if material
        .sans
        .iter()
        .any(|san| cert_host_covers(san, &entry.host))
    {
        Some(material)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rcgen::{CertificateParams, KeyPair};

    fn install() {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    }

    fn issued(
        names: &[&str],
        not_before: (i32, u8, u8),
        not_after: (i32, u8, u8),
    ) -> (String, Material) {
        install();
        let mut params =
            CertificateParams::new(names.iter().map(|s| (*s).to_string()).collect::<Vec<_>>())
                .unwrap();
        params.not_before = rcgen::date_time_ymd(not_before.0, not_before.1, not_before.2);
        params.not_after = rcgen::date_time_ymd(not_after.0, not_after.1, not_after.2);
        let key = KeyPair::generate().unwrap();
        let cert = params.self_signed(&key).unwrap();
        let pem = format!("{}{}", key.serialize_pem(), cert.pem());
        let material = material_from_pem(pem.as_bytes(), None).expect("material");
        (pem, material)
    }

    /// 2024-06-01T00:00:00Z. Cert fixtures use 2020 (already valid) and 2035.
    fn now() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_717_200_000)
    }

    const EARLY: (i32, u8, u8) = (2020, 1, 1);
    const LATE: (i32, u8, u8) = (2035, 1, 1);
    const EXPIRED: (i32, u8, u8) = (2021, 1, 1);
    const FUTURE: (i32, u8, u8) = (2030, 1, 1);

    #[test]
    fn upgrade_serves_the_combined_certificate_until_a_stored_name_exists() {
        let now = now();
        let (_pem, combined) = issued(&["a.example.com", "b.example.com"], EARLY, LATE);
        let mut catalog = Catalog {
            combined: Some(combined),
            apexes: vec!["example.com".into()],
            fail_within: Duration::from_secs(3600),
            acme_enabled: true,
            ..Catalog::default()
        };
        let served = select(&catalog, Some("a.example.com"), now).unwrap();
        assert!(served.sans.iter().any(|s| s == "a.example.com"));
        let (_pem, exact) = issued(&["a.example.com"], EARLY, LATE);
        catalog.stored.insert("a.example.com".into(), exact);
        let served = select(&catalog, Some("a.example.com"), now).unwrap();
        assert_eq!(served.sans, vec!["a.example.com".to_string()]);
        let other = select(&catalog, Some("b.example.com"), now).unwrap();
        assert!(other.sans.iter().any(|s| s == "b.example.com"));
    }

    #[test]
    fn unusable_exact_cert_falls_through_to_the_stored_wildcard() {
        let now = now();
        let (_pem, expired) = issued(&["a.example.com"], EARLY, EXPIRED);
        let (_pem, wild) = issued(&["*.example.com"], EARLY, LATE);
        let mut exact = HashMap::new();
        exact.insert("a.example.com".into(), expired);
        let mut stored = HashMap::new();
        stored.insert("*.example.com".into(), wild);
        let catalog = Catalog {
            exact,
            stored,
            fail_within: Duration::from_secs(3600),
            apexes: vec!["example.com".into()],
            acme_enabled: true,
            ..Catalog::default()
        };
        let served = select(&catalog, Some("a.example.com"), now).unwrap();
        assert!(served.sans.iter().any(|s| s == "*.example.com"));
    }

    #[test]
    fn not_yet_valid_and_mismatched_key_are_not_usable() {
        let now = now();
        let (_pem, future) = issued(&["a.example.com"], FUTURE, LATE);
        let catalog = Catalog {
            stored: HashMap::from([("a.example.com".into(), future)]),
            fail_within: Duration::from_secs(60),
            acme_enabled: true,
            ..Catalog::default()
        };
        assert!(select(&catalog, Some("a.example.com"), now).is_none());

        install();
        let mut params = CertificateParams::new(vec!["a.example.com".into()]).unwrap();
        params.not_before = rcgen::date_time_ymd(EARLY.0, EARLY.1, EARLY.2);
        params.not_after = rcgen::date_time_ymd(LATE.0, LATE.1, LATE.2);
        let key_a = KeyPair::generate().unwrap();
        let key_b = KeyPair::generate().unwrap();
        let cert = params.self_signed(&key_a).unwrap();
        let pem = format!("{}{}", key_b.serialize_pem(), cert.pem());
        assert!(material_from_pem(pem.as_bytes(), None).is_none());
    }

    #[test]
    fn cold_catalog_then_first_issuance_is_visible_to_both_clones() {
        install();
        let shared = Arc::new(ArcSwap::from_pointee(Catalog::default()));
        let resolver = Arc::new(CatalogResolver::new(Arc::clone(&shared)));
        let tcp = server_config(Arc::clone(&resolver), 16);
        let quic = tcp.clone();
        assert!(Arc::ptr_eq(&tcp.cert_resolver, &quic.cert_resolver));
        let now = now();
        assert!(resolver
            .certificate_for(Some("a.example.com"), now)
            .is_none());
        let (_pem, material) = issued(&["a.example.com"], EARLY, LATE);
        let mut stored = HashMap::new();
        stored.insert("a.example.com".into(), material);
        shared.store(Arc::new(Catalog {
            stored,
            fail_within: Duration::from_secs(60),
            acme_enabled: true,
            ..Catalog::default()
        }));
        assert!(resolver
            .certificate_for(Some("a.example.com"), now)
            .is_some());
        assert!(resolver
            .certificate_for(Some("a.example.com"), now)
            .is_some());
    }

    #[test]
    fn reload_keeps_the_last_good_exact_cert_when_the_file_is_unreadable() {
        let now = now();
        let (pem, material) = issued(&["a.example.com"], EARLY, LATE);
        let _ = pem;
        let previous = Catalog {
            exact: HashMap::from([("a.example.com".into(), material)]),
            ..Catalog::default()
        };
        let entry = CertEntry {
            host: "a.example.com".into(),
            cert_path: "/no/such/cert.pem".into(),
            key_path: "/no/such/key.pem".into(),
        };
        let rebuilt = rebuild(
            &previous,
            &[entry],
            &[],
            None,
            StaticLoad::Unconfigured,
            vec![],
            Duration::from_secs(60),
            true,
        );
        assert!(select(&rebuilt, Some("a.example.com"), now).is_some());
    }

    #[test]
    fn a_sec1_key_is_accepted_when_it_matches_the_certificate() {
        install();
        let key = "-----BEGIN EC PRIVATE KEY-----\n\
MHcCAQEEIHQk3ogplwr1NNKwa5f6U5zDthFqZ/SYySk6ry5tRRwioAoGCCqGSM49\n\
AwEHoUQDQgAEvHpLlT4z6LZNb/9JP9Dcr2xanAAaKVKUGqu5FgHuyiL7bzGrd3Ep\n\
F6igP5Ni+VHIntgu9NETVfCyCbiruB/HYw==\n\
-----END EC PRIVATE KEY-----\n";
        let cert = "-----BEGIN CERTIFICATE-----\n\
MIIBnjCCAUWgAwIBAgIUJHochrLBov8nZ5xOZZ2+Tj9NmrAwCgYIKoZIzj0EAwIw\n\
GDEWMBQGA1UEAwwNYS5leGFtcGxlLmNvbTAeFw0yNjEyMjgyMTIxMThaFw0zNjEy\n\
MjUyMTIxMThaMBgxFjAUBgNVBAMMDWEuZXhhbXBsZS5jb20wWTATBgcqhkjOPQIB\n\
BggqhkjOPQMBBwNCAAS8ekuVPjPotk1v/0k/0NyvbFqcABopUpQaq7kWAe7KIvtv\n\
Mat3cSkXqKA/k2L5Ucie2C700RNV8LIJuKu4H8djo20wazAdBgNVHQ4EFgQUITfy\n\
ygfhkCEsWLtEjV/mP4BKO3cwHwYDVR0jBBgwFoAUITfyygfhkCEsWLtEjV/mP4BK\n\
O3cwDwYDVR0TAQH/BAUwAwEB/zAYBgNVHREEETAPgg1hLmV4YW1wbGUuY29tMAoG\n\
CCqGSM49BAMCA0cAMEQCIAGgx2Kl6ncMBE7NKibcHOfQboJRJpEF/n98P4YQqxQQ\n\
AiAlRuwO3/iUYpjiRaei2E4n40FCTk1VclIfG483LPVQwA==\n\
-----END CERTIFICATE-----\n";
        let material = material_from_pem(cert.as_bytes(), Some(key.as_bytes()))
            .expect("SEC1 key matches the certificate");
        assert!(sole_san(&material, "a.example.com"));
    }

    #[test]
    fn no_apex_match_keeps_the_combined_certificate_as_the_default() {
        let now = now();
        let (_pem, combined) = issued(&["shop.example.com"], EARLY, LATE);
        let catalog = Catalog {
            combined: Some(combined),
            apexes: vec!["example.com".into()],
            fail_within: Duration::from_secs(3600),
            acme_enabled: true,
            ..Catalog::default()
        };
        let served = select(&catalog, None, now).unwrap();
        assert!(served.sans.iter().any(|san| san == "shop.example.com"));
    }
}
