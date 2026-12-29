//! PEM parsing, certificate metadata and the expiry rule shared by the catalog.

use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::sign::CertifiedKey;
use sha2::{Digest, Sha256};
use std::fmt;
use std::io;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

// ── Error type ──────────────────────────────────────────────────────────────

/// Errors that can occur while loading or resolving TLS certificates.
#[derive(Debug)]
pub enum TlsError {
    Io(io::Error),
    CertParse(String),
    KeyParse(String),
    NoValidCerts,
    NoPrivateKey,
    KeyMismatch(String),
}

impl fmt::Display for TlsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TlsError::Io(e) => write!(f, "I/O error: {e}"),
            TlsError::CertParse(msg) => write!(f, "certificate parse error: {msg}"),
            TlsError::KeyParse(msg) => write!(f, "private key parse error: {msg}"),
            TlsError::NoValidCerts => write!(f, "no valid certificates found in PEM"),
            TlsError::NoPrivateKey => write!(f, "no private key found in PEM"),
            TlsError::KeyMismatch(msg) => write!(f, "certificate/key mismatch: {msg}"),
        }
    }
}

impl std::error::Error for TlsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            TlsError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for TlsError {
    fn from(e: io::Error) -> Self {
        TlsError::Io(e)
    }
}

// ── Cert metadata ────────────────────────────────────────────────────────────

/// Metadata extracted from an X.509 end-entity certificate.
pub struct CertMetadata {
    pub fingerprint_sha256: String,
    pub not_before: SystemTime,
    pub not_after: SystemTime,
    pub issuer_cn: String,
}

// ── Parsing helpers ──────────────────────────────────────────────────────────

/// Parse a PEM-encoded certificate chain. Returns all certs found (at least one required).
pub fn parse_cert_chain(pem_bytes: &[u8]) -> Result<Vec<CertificateDer<'static>>, TlsError> {
    let mut reader = io::Cursor::new(pem_bytes);
    let certs: Vec<CertificateDer<'static>> = rustls_pemfile::certs(&mut reader)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| TlsError::CertParse(e.to_string()))?;

    if certs.is_empty() {
        return Err(TlsError::NoValidCerts);
    }
    Ok(certs)
}

/// Parse a PEM-encoded private key. Accepts PKCS#8, RSA, and SEC1/EC formats.
pub fn parse_private_key(pem_bytes: &[u8]) -> Result<PrivateKeyDer<'static>, TlsError> {
    let mut reader = io::Cursor::new(pem_bytes);
    rustls_pemfile::private_key(&mut reader)
        .map_err(|e| TlsError::KeyParse(e.to_string()))?
        .ok_or(TlsError::NoPrivateKey)
}

/// Extract metadata from a DER-encoded X.509 certificate.
pub fn extract_cert_metadata(cert_der: &[u8]) -> Result<CertMetadata, TlsError> {
    use x509_parser::prelude::*;

    // SHA-256 fingerprint of the raw DER bytes.
    let mut hasher = Sha256::new();
    hasher.update(cert_der);
    let digest = hasher.finalize();
    let fingerprint_sha256 = hex::encode(digest);

    let (_, cert) = X509Certificate::from_der(cert_der)
        .map_err(|e| TlsError::CertParse(format!("x509 parse: {e}")))?;

    // Convert ASN.1 GeneralizedTime -> SystemTime via unix timestamp.
    let not_before = asn1_time_to_system_time(cert.validity().not_before.timestamp())
        .ok_or_else(|| TlsError::CertParse("invalid not_before timestamp".into()))?;
    let not_after = asn1_time_to_system_time(cert.validity().not_after.timestamp())
        .ok_or_else(|| TlsError::CertParse("invalid not_after timestamp".into()))?;

    // Pull the issuer CN (first CN value found, or empty string).
    let issuer_cn = cert
        .issuer()
        .iter_common_name()
        .next()
        .and_then(|attr| attr.as_str().ok())
        .unwrap_or("")
        .to_owned();

    Ok(CertMetadata {
        fingerprint_sha256,
        not_before,
        not_after,
        issuer_cn,
    })
}

fn asn1_time_to_system_time(unix_secs: i64) -> Option<SystemTime> {
    if unix_secs >= 0 {
        SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(unix_secs as u64))
    } else {
        SystemTime::UNIX_EPOCH.checked_sub(Duration::from_secs(unix_secs.unsigned_abs()))
    }
}

// ── Expiry rule ──────────────────────────────────────────────────────────────

/// Returns `true` when the certificate is within `fail_within` of `not_after`
/// (or already expired). Extracted as a pure function for testability.
pub(crate) fn should_refuse_handshake(
    not_after: SystemTime,
    fail_within: Duration,
    now: SystemTime,
) -> bool {
    match not_after.duration_since(now) {
        Ok(remaining) => remaining < fail_within,
        Err(_) => true, // already expired
    }
}

/// Build a `CertifiedKey` from PEM chain + key bytes, returning the key together
/// with the end-entity cert's `not_after`.
pub fn build_certified_key(
    chain_pem: &[u8],
    key_pem: &[u8],
) -> Result<(Arc<CertifiedKey>, SystemTime), TlsError> {
    let cert_chain = parse_cert_chain(chain_pem)?;
    let key_der = parse_private_key(key_pem)?;
    let meta = extract_cert_metadata(cert_chain[0].as_ref())?;
    let signing_key = rustls::crypto::ring::sign::any_supported_type(&key_der)
        .map_err(|e| TlsError::KeyMismatch(e.to_string()))?;
    let certified_key = Arc::new(CertifiedKey::new(cert_chain, signing_key));
    Ok((certified_key, meta.not_after))
}

// ── Tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    // ── helpers ──────────────────────────────────────────────────────────────

    fn generate_self_signed(cn: &str) -> (Vec<u8>, Vec<u8>) {
        use rcgen::{CertificateParams, DistinguishedName, DnType, KeyPair};

        let mut params = CertificateParams::default();
        let mut dn = DistinguishedName::new();
        dn.push(DnType::CommonName, cn);
        params.distinguished_name = dn;
        params.not_before = rcgen::date_time_ymd(2024, 1, 1);
        params.not_after = rcgen::date_time_ymd(2026, 1, 1);

        let kp = KeyPair::generate().expect("keygen");
        let cert = params.self_signed(&kp).expect("self-sign");
        (cert.pem().into_bytes(), kp.serialize_pem().into_bytes())
    }

    fn install_provider() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }

    #[test]
    fn builds_a_key_from_a_valid_chain_and_key() {
        install_provider();
        let (cert_pem, key_pem) = generate_self_signed("test-gateway");
        let (_key, not_after) = build_certified_key(&cert_pem, &key_pem).expect("key");
        assert!(not_after > SystemTime::UNIX_EPOCH);
    }

    #[test]
    fn rejects_malformed_cert() {
        install_provider();
        let result = build_certified_key(b"this is not a valid PEM cert", b"");
        assert!(
            matches!(
                result,
                Err(TlsError::NoValidCerts) | Err(TlsError::CertParse(_))
            ),
            "expected CertParse or NoValidCerts, got: {:?}",
            result.err()
        );
    }

    #[test]
    fn rejects_missing_key() {
        install_provider();
        let (cert_pem, _) = generate_self_signed("test-no-key");
        // A certificate where the key belongs: no private key block.
        let result = build_certified_key(&cert_pem, &cert_pem);
        assert!(
            matches!(result, Err(TlsError::NoPrivateKey)),
            "expected NoPrivateKey, got: {:?}",
            result.err()
        );
    }

    // ── Test 4: expiry_policy_returns_none_when_within_fail_window ────────

    #[test]
    fn expiry_policy_returns_none_when_within_fail_window() {
        let now = SystemTime::now();
        let not_after = now + Duration::from_secs(3600); // expires in 1h
        let fail_within = Duration::from_secs(7200); // refuse if < 2h remaining

        assert!(
            should_refuse_handshake(not_after, fail_within, now),
            "should refuse when cert expires in 1h but fail_within=2h"
        );
    }

    // ── Test 5: expiry_policy_serves_when_cert_fresh ──────────────────────

    #[test]
    fn expiry_policy_serves_when_cert_fresh() {
        let now = SystemTime::now();
        let not_after = now + Duration::from_secs(365 * 24 * 3600); // 1 year out
        let fail_within = Duration::from_secs(24 * 3600); // refuse if < 1d remaining

        assert!(
            !should_refuse_handshake(not_after, fail_within, now),
            "should serve when cert is fresh"
        );
    }

    // ── Test 6: extract_cert_metadata_computes_sha256_fingerprint ─────────

    #[test]
    fn extract_cert_metadata_computes_sha256_fingerprint() {
        install_provider();
        let (cert_pem, _) = generate_self_signed("fingerprint-test");
        let certs = parse_cert_chain(&cert_pem).expect("parse chain");
        let meta = extract_cert_metadata(certs[0].as_ref()).expect("metadata");

        assert_eq!(
            meta.fingerprint_sha256.len(),
            64,
            "SHA-256 fingerprint should be 64 hex chars"
        );
        assert!(
            meta.fingerprint_sha256
                .chars()
                .all(|c| c.is_ascii_hexdigit()),
            "fingerprint should be lowercase hex"
        );
    }
}
