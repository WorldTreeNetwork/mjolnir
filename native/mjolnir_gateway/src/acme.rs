//! ACME: one order per name for the daemon, by DNS-01 or HTTP-01, and the `cert issue` command.

use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use tracing::info;

use crate::cloudflare::CloudflareError;
use crate::tls::extract_cert_metadata;

// ── Error type ────────────────────────────────────────────────────────────────

#[derive(Debug, Error)]
pub enum AcmeError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Cloudflare error: {0}")]
    Cf(#[from] CloudflareError),
    #[error("ACME error: {0}")]
    Acme(String),
    /// A request the CA refused or did not answer.
    #[error("ACME error: {1}")]
    Ca(FailKind, String),
    #[error("rcgen error: {0}")]
    Rcgen(String),
    #[error("cert metadata parse error: {0}")]
    Parse(String),
    #[error("timeout: {0}")]
    Timeout(&'static str),
    #[error("no domains configured")]
    NoDomains,
    #[error("task join error: {0}")]
    TaskJoin(String),
}

impl From<instant_acme::Error> for AcmeError {
    fn from(e: instant_acme::Error) -> Self {
        AcmeError::Ca(FailKind::of_error(&e), e.to_string())
    }
}

impl From<rcgen::Error> for AcmeError {
    fn from(e: rcgen::Error) -> Self {
        AcmeError::Rcgen(e.to_string())
    }
}

impl From<crate::tls::TlsError> for AcmeError {
    fn from(e: crate::tls::TlsError) -> Self {
        AcmeError::Parse(e.to_string())
    }
}

// ── Public types ──────────────────────────────────────────────────────────────

pub struct AcmeConfig {
    pub directory_url: String,
    pub email: String,
    pub domains: Vec<String>,
    pub state_dir: PathBuf,
    pub renew_before: Duration,
}

pub struct IssuedCert {
    pub chain_pem: String,
    pub key_pem: String,
    pub not_after: SystemTime,
    pub not_before: SystemTime,
    pub fingerprint_sha256: String,
}

// ── Persisted metadata ────────────────────────────────────────────────────────

#[derive(Debug, Serialize, Deserialize)]
struct CertMetadataFile {
    not_after_unix: u64,
    not_before_unix: u64,
    fingerprint_sha256: String,
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Strip wildcard prefix: `*.foo.bar` -> `foo.bar`, `foo.bar` -> `foo.bar`.
fn strip_wildcard(domain: &str) -> &str {
    domain.strip_prefix("*.").unwrap_or(domain)
}

/// Build the ACME DNS TXT record FQDN for a domain.
fn challenge_fqdn(domain: &str) -> String {
    format!("_acme-challenge.{}", strip_wildcard(domain))
}

/// The challenge of `kind` for `name`, or an error when it is missing or has
/// no token. An empty token must not become a TXT value or an HTTP-01 path:
/// `webroot.join("")` is the webroot directory itself.
fn challenge_of<'a>(
    name: &str,
    challenges: &'a [instant_acme::Challenge],
    kind: instant_acme::ChallengeType,
) -> Result<&'a instant_acme::Challenge, String> {
    let label = match kind {
        instant_acme::ChallengeType::Http01 => "http-01",
        instant_acme::ChallengeType::Dns01 => "dns-01",
        instant_acme::ChallengeType::TlsAlpn01 => "tls-alpn-01",
        instant_acme::ChallengeType::Unknown(_) => "unknown",
    };
    let challenge = challenges
        .iter()
        .find(|c| c.r#type == kind)
        .ok_or_else(|| format!("no {label} challenge found for {name}"))?;
    if challenge.token.is_empty() {
        return Err(format!("{label} challenge for {name} has an empty token"));
    }
    // RFC 8555 8.1: a token is base64url. It becomes a file name under the
    // HTTP-01 webroot, so nothing else may pass (no `/`, no `..`).
    if !challenge
        .token
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(format!(
            "{label} challenge for {name} has a token that is not base64url"
        ));
    }
    Ok(challenge)
}

fn authz_dns_name(authz: &instant_acme::Authorization) -> &str {
    match &authz.identifier {
        instant_acme::Identifier::Dns(name) => name,
    }
}

fn system_time_to_unix(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

/// Atomically write bytes to `path` via a sibling `.tmp` file + rename.
fn atomic_write(path: &std::path::Path, data: &[u8]) -> Result<(), AcmeError> {
    let parent = path.parent().ok_or_else(|| {
        AcmeError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "no parent",
        ))
    })?;
    let tmp_path = parent.join(format!(
        ".{}.{}.tmp",
        path.file_name().and_then(|s| s.to_str()).unwrap_or("blob"),
        std::process::id()
    ));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let write = (|| -> Result<(), AcmeError> {
        let mut f = options.open(&tmp_path)?;
        f.write_all(data)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    let dir = fs::File::open(parent)?;
    dir.sync_all()?;
    Ok(())
}

/// The saved account, or `None` when there is no file. A file that is there
/// and cannot be read is an error: registering again would not replace it.
fn read_saved_account(path: &std::path::Path) -> Result<Option<Vec<u8>>, AcmeError> {
    match crate::files::read_regular(path, crate::files::MAX_PEM) {
        Ok(data) => Ok(Some(data)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// `true` when `not_after` is inside `threshold` of `now`, or already past.
/// The ACME renewal loop does not renew `[[cert]]` entries or one-shot
/// `cert issue --manual` files; callers log a warning when this is true.
pub fn expiry_reminder_due(not_after: SystemTime, threshold: Duration, now: SystemTime) -> bool {
    match not_after.duration_since(now) {
        Ok(remaining) => remaining <= threshold,
        Err(_) => true,
    }
}

/// Point the issued files at `user` so the gateway (`User=mjolnir`) can read
/// them. Private key stays mode `0600`. The chain and metadata are `0640`.
/// The directory is `0750`. Other-access bits are never set.
pub fn install_cert_owner(state_dir: &std::path::Path, user: &str) -> Result<(), AcmeError> {
    if user.is_empty()
        || user
            .chars()
            .any(|c| c == '\0' || c == '/' || c.is_whitespace())
    {
        return Err(AcmeError::Acme(format!("invalid --owner {user:?}")));
    }
    let (uid, gid) = lookup_unix_user(user)?;
    apply_owner_and_modes(state_dir, uid, gid)
}

fn lookup_unix_user(name: &str) -> Result<(u32, u32), AcmeError> {
    fn id_flag(flag: &str, name: &str) -> Result<u32, AcmeError> {
        let output = std::process::Command::new("id")
            .args([flag, name])
            .output()?;
        if !output.status.success() {
            return Err(AcmeError::Acme(format!(
                "unknown user {name}: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse::<u32>()
            .map_err(|e| AcmeError::Acme(format!("id {flag} {name}: {e}")))
    }
    Ok((id_flag("-u", name)?, id_flag("-g", name)?))
}

fn apply_owner_and_modes(state_dir: &std::path::Path, uid: u32, gid: u32) -> Result<(), AcmeError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{chown, PermissionsExt};
        chown(state_dir, Some(uid), Some(gid))?;
        let mut dir_perms = fs::metadata(state_dir)?.permissions();
        dir_perms.set_mode(0o750);
        fs::set_permissions(state_dir, dir_perms)?;

        // Key material is owner-read only. The chain is group-readable and
        // never world-readable.
        const FILES: &[(&str, u32)] = &[
            ("fullchain.pem", 0o640),
            ("privkey.pem", 0o600),
            ("metadata.json", 0o640),
            ("account.json", 0o600),
        ];
        for (name, mode) in FILES {
            let path = state_dir.join(name);
            if !path.exists() {
                continue;
            }
            chown(&path, Some(uid), Some(gid))?;
            let mut perms = fs::metadata(&path)?.permissions();
            perms.set_mode(*mode);
            fs::set_permissions(&path, perms)?;
            let got = fs::metadata(&path)?.permissions().mode() & 0o777;
            if got & 0o007 != 0 {
                return Err(AcmeError::Acme(format!(
                    "{name} is world-accessible (mode {got:o})"
                )));
            }
            if *name == "privkey.pem" && got != 0o600 {
                return Err(AcmeError::Acme(format!(
                    "privkey.pem mode is {got:o}; expected 0600"
                )));
            }
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = (state_dir, uid, gid);
        Err(AcmeError::Acme("--owner is only supported on unix".into()))
    }
}

// ── Public API ────────────────────────────────────────────────────────────────

/// Parse the issued chain, persist `fullchain.pem` / `privkey.pem` /
/// `metadata.json` to `cfg.state_dir`, emit the `acme.cert_issued` event, and
/// return the resulting [`IssuedCert`]. Shared by [`issue_manual`] and
/// [`issue_http01`].
fn finalize_issued_cert(
    cfg: &AcmeConfig,
    chain_pem: String,
    key_pem: String,
) -> Result<IssuedCert, AcmeError> {
    // Parse metadata from first cert in chain.
    let certs = crate::tls::parse_cert_chain(chain_pem.as_bytes())
        .map_err(|e| AcmeError::Parse(e.to_string()))?;
    let meta = extract_cert_metadata(certs[0].as_ref())?;

    // Persist.
    let chain_path = cfg.state_dir.join("fullchain.pem");
    let key_path = cfg.state_dir.join("privkey.pem");
    let meta_path = cfg.state_dir.join("metadata.json");

    atomic_write(&chain_path, chain_pem.as_bytes())?;
    atomic_write(&key_path, key_pem.as_bytes())?;

    // Set privkey mode to 0600 on Unix.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&key_path, fs::Permissions::from_mode(0o600));
    }

    let meta_file = CertMetadataFile {
        not_after_unix: system_time_to_unix(meta.not_after),
        not_before_unix: system_time_to_unix(meta.not_before),
        fingerprint_sha256: meta.fingerprint_sha256.clone(),
    };
    let meta_json = serde_json::to_vec(&meta_file)
        .map_err(|e| AcmeError::Acme(format!("serialize metadata: {e}")))?;
    atomic_write(&meta_path, &meta_json)?;

    let not_after_str = humantime::format_rfc3339_seconds(meta.not_after).to_string();
    info!(
        event = "acme.cert_issued",
        fingerprint_sha256 = %meta.fingerprint_sha256,
        domains = ?cfg.domains,
        not_after = %not_after_str,
        "ACME certificate issued"
    );

    Ok(IssuedCert {
        chain_pem,
        key_pem,
        not_after: meta.not_after,
        not_before: meta.not_before,
        fingerprint_sha256: meta.fingerprint_sha256,
    })
}

/// Format an operator-facing block listing the DNS TXT records that must be
/// created before a manual DNS-01 issuance can proceed. Pure (no I/O) so it can
/// be unit-tested directly.
pub fn manual_dns_instructions(records: &[(String, String)]) -> String {
    let mut s = String::from("Create these DNS TXT records, then press Enter:\n");
    for (fqdn, value) in records {
        s.push_str(&format!("  {}  TXT  \"{}\"\n", fqdn, value));
    }
    s
}

/// Run the ACME DNS-01 flow in *manual* mode: no Cloudflare token is used.
/// Instead, the required `(challenge_fqdn, dns_value)` records are collected and
/// passed to `confirm`, which is expected to display them and block until the
/// operator has created them (e.g. by reading a line from stdin). After
/// `confirm` returns `Ok`, the challenges are marked ready and the flow
/// completes exactly like [`issue`], persisting to `cfg.state_dir`.
pub async fn issue_manual(
    cfg: &AcmeConfig,
    confirm: impl FnOnce(&[(String, String)]) -> std::io::Result<()>,
) -> Result<IssuedCert, AcmeError> {
    use instant_acme::{
        Account, AccountCredentials, AuthorizationStatus, ChallengeType, Identifier, NewAccount,
        NewOrder, OrderStatus,
    };

    if cfg.domains.is_empty() {
        return Err(AcmeError::NoDomains);
    }

    // ── Step 1: Load or create ACME account ───────────────────────────────────
    fs::create_dir_all(&cfg.state_dir)?;
    let account_path = cfg.state_dir.join("account.json");

    let account = if let Some(data) = read_saved_account(&account_path)? {
        let creds: AccountCredentials = serde_json::from_slice(&data)
            .map_err(|e| AcmeError::Acme(format!("account.json parse: {e}")))?;
        Account::from_credentials(creds).await?
    } else {
        let contact = format!("mailto:{}", cfg.email);
        let (account, credentials) = Account::create(
            &NewAccount {
                contact: &[contact.as_str()],
                terms_of_service_agreed: true,
                only_return_existing: false,
            },
            &cfg.directory_url,
            None,
        )
        .await?;
        let creds_json = serde_json::to_vec(&credentials)
            .map_err(|e| AcmeError::Acme(format!("serialize credentials: {e}")))?;
        atomic_write(&account_path, &creds_json)?;
        info!(event = "acme.account_created", email = %cfg.email, "ACME account created");
        account
    };

    // ── Step 2: Create order ──────────────────────────────────────────────────
    let identifiers: Vec<Identifier> = cfg
        .domains
        .iter()
        .map(|d| Identifier::Dns(d.clone()))
        .collect();
    let mut order = account
        .new_order(&NewOrder {
            identifiers: &identifiers,
        })
        .await?;

    // ── Step 3 (manual): collect TXT records, ask operator to create them ─────
    let authorizations = order.authorizations().await?;

    let mut records: Vec<(String, String)> = Vec::new();
    for authz in &authorizations {
        if authz.status == AuthorizationStatus::Valid {
            continue;
        }
        let Identifier::Dns(domain) = &authz.identifier;
        let challenge = challenge_of(domain, &authz.challenges, ChallengeType::Dns01)
            .map_err(AcmeError::Acme)?;
        let fqdn = challenge_fqdn(domain);
        let dns_value = order.key_authorization(challenge).dns_value();
        records.push((fqdn, dns_value));
    }

    // Block on the operator: they print the records and confirm DNS is set.
    confirm(&records)?;

    // ── Step 5: Mark challenges ready ────────────────────────────────────────
    for authz in &authorizations {
        if authz.status == AuthorizationStatus::Valid {
            continue;
        }
        let Identifier::Dns(domain) = &authz.identifier;
        let challenge = challenge_of(domain, &authz.challenges, ChallengeType::Dns01)
            .map_err(AcmeError::Acme)?;
        order.set_challenge_ready(&challenge.url).await?;
    }

    // ── Step 6: Poll for order Ready/Invalid ─────────────────────────────────
    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    loop {
        if tokio::time::Instant::now() >= deadline {
            return Err(AcmeError::Timeout("order did not become ready"));
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
        let state = order.refresh().await?;
        match state.status {
            OrderStatus::Ready => break,
            OrderStatus::Invalid => {
                let desc = state
                    .error
                    .as_ref()
                    .and_then(|e| e.detail.clone())
                    .unwrap_or_else(|| "order invalid".into());
                return Err(AcmeError::Acme(desc));
            }
            _ => {}
        }
    }

    // ── Step 7: Generate CSR ──────────────────────────────────────────────────
    let mut params = rcgen::CertificateParams::new(cfg.domains.clone())?;
    params.distinguished_name = rcgen::DistinguishedName::new();
    let key_pair = rcgen::KeyPair::generate()?;
    let csr = params.serialize_request(&key_pair)?;
    let key_pem = key_pair.serialize_pem();

    // ── Step 8: Finalize ──────────────────────────────────────────────────────
    order.finalize(csr.der()).await?;

    // ── Step 9: Poll for certificate ─────────────────────────────────────────
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    let chain_pem = loop {
        if tokio::time::Instant::now() >= deadline {
            return Err(AcmeError::Timeout("certificate not available"));
        }
        match order.certificate().await? {
            Some(chain) => break chain,
            None => tokio::time::sleep(Duration::from_secs(2)).await,
        }
    };

    // ── Steps 11-13: parse meta, persist, emit event ─────────────────────────
    finalize_issued_cert(cfg, chain_pem, key_pem)
}

/// HTTP-01 issuance for a name that already reaches this gateway (CNAME or A).
/// Wildcards are rejected — HTTP-01 cannot prove `*.example.com`.
pub async fn issue_http01(
    cfg: &AcmeConfig,
    webroot: &std::path::Path,
) -> Result<IssuedCert, AcmeError> {
    use instant_acme::{
        Account, AccountCredentials, AuthorizationStatus, ChallengeType, Identifier, NewAccount,
        NewOrder, OrderStatus,
    };

    if cfg.domains.is_empty() {
        return Err(AcmeError::NoDomains);
    }
    if cfg.domains.iter().any(|d| d.starts_with("*.")) {
        return Err(AcmeError::Acme(
            "HTTP-01 cannot issue wildcards (v1)".into(),
        ));
    }

    fs::create_dir_all(&cfg.state_dir)?;
    fs::create_dir_all(webroot)?;
    let account_path = cfg.state_dir.join("account.json");

    // The same client the daemon uses, so one run cannot wait on the CA forever.
    let http = Box::new(
        RetryClient::new(Duration::from_secs(30), Heard::default())
            .map_err(|e| AcmeError::Acme(e.to_string()))?,
    );
    let account = if let Some(data) = read_saved_account(&account_path)? {
        let creds: AccountCredentials = serde_json::from_slice(&data)
            .map_err(|e| AcmeError::Acme(format!("account.json parse: {e}")))?;
        Account::from_credentials_and_http(creds, http).await?
    } else {
        let contact = format!("mailto:{}", cfg.email);
        let (account, credentials) = Account::create_with_http(
            &NewAccount {
                contact: &[contact.as_str()],
                terms_of_service_agreed: true,
                only_return_existing: false,
            },
            &cfg.directory_url,
            None,
            http,
        )
        .await?;
        let creds_json = serde_json::to_vec(&credentials)
            .map_err(|e| AcmeError::Acme(format!("serialize credentials: {e}")))?;
        atomic_write(&account_path, &creds_json)?;
        info!(event = "acme.account_created", email = %cfg.email, "ACME account created");
        account
    };

    let identifiers: Vec<Identifier> = cfg
        .domains
        .iter()
        .map(|d| Identifier::Dns(d.clone()))
        .collect();
    let mut order = account
        .new_order(&NewOrder {
            identifiers: &identifiers,
        })
        .await?;

    let authorizations = order.authorizations().await?;
    // Challenge files go when this function returns, on every path.
    struct Planted(Vec<std::path::PathBuf>);
    impl Drop for Planted {
        fn drop(&mut self) {
            for path in &self.0 {
                let _ = fs::remove_file(path);
            }
        }
    }
    let mut planted = Planted(Vec::new());

    // Every challenge is checked before the first file is written, so a bad
    // one in a later authorization leaves nothing in the webroot.
    for authz in &authorizations {
        if authz.status != AuthorizationStatus::Valid {
            challenge_of(
                authz_dns_name(authz),
                &authz.challenges,
                ChallengeType::Http01,
            )
            .map_err(AcmeError::Acme)?;
        }
    }

    for authz in &authorizations {
        if authz.status == AuthorizationStatus::Valid {
            continue;
        }
        let name = authz_dns_name(authz);
        let challenge = challenge_of(name, &authz.challenges, ChallengeType::Http01)
            .map_err(AcmeError::Acme)?;
        let body = order.key_authorization(challenge).as_str().to_string();
        let path = webroot.join(&challenge.token);
        atomic_write(&path, body.as_bytes())?;
        planted.0.push(path);
    }

    for authz in &authorizations {
        if authz.status == AuthorizationStatus::Valid {
            continue;
        }
        let name = authz_dns_name(authz);
        let challenge = challenge_of(name, &authz.challenges, ChallengeType::Http01)
            .map_err(AcmeError::Acme)?;
        order.set_challenge_ready(&challenge.url).await?;
    }

    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    let ready = loop {
        if tokio::time::Instant::now() >= deadline {
            return Err(AcmeError::Timeout("order did not become ready"));
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
        let state = order.refresh().await?;
        match state.status {
            OrderStatus::Ready => break true,
            OrderStatus::Invalid => {
                let desc = state
                    .error
                    .as_ref()
                    .and_then(|e| e.detail.clone())
                    .unwrap_or_else(|| "order invalid".into());
                return Err(AcmeError::Acme(desc));
            }
            _ => {}
        }
    };
    let _ = ready;

    let mut params = rcgen::CertificateParams::new(cfg.domains.clone())?;
    params.distinguished_name = rcgen::DistinguishedName::new();
    let key_pair = rcgen::KeyPair::generate()?;
    let csr = params.serialize_request(&key_pair)?;
    let key_pem = key_pair.serialize_pem();
    order.finalize(csr.der()).await?;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    let chain_pem = loop {
        if tokio::time::Instant::now() >= deadline {
            return Err(AcmeError::Timeout("certificate not available"));
        }
        match order.certificate().await? {
            Some(chain) => break chain,
            None => tokio::time::sleep(Duration::from_secs(2)).await,
        }
    };

    drop(planted);
    finalize_issued_cert(cfg, chain_pem, key_pem)
}

/// Why an attempt failed, as one word. The messages beside it can quote what
/// a tenant's server answered, so they go to the journal and nowhere else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailKind {
    Validation,
    RateLimited,
    RejectedName,
    CaError,
    CaUnreachable,
    Timeout,
    Dns,
    Store,
    Internal,
}

impl FailKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Validation => "validation",
            Self::RateLimited => "rate_limited",
            Self::RejectedName => "rejected_name",
            Self::CaError => "ca_error",
            Self::CaUnreachable => "ca_unreachable",
            Self::Timeout => "timeout",
            Self::Dns => "dns",
            Self::Store => "store",
            Self::Internal => "internal",
        }
    }

    /// A problem document of the CA. Anything not listed is `ca_error`.
    fn of_problem(problem: &instant_acme::Problem) -> Self {
        let kind = problem
            .r#type
            .as_deref()
            .and_then(|kind| kind.strip_prefix("urn:ietf:params:acme:error:"))
            .unwrap_or_default();
        match kind {
            "rateLimited" => Self::RateLimited,
            "rejectedIdentifier" | "unsupportedIdentifier" | "caa" => Self::RejectedName,
            "unauthorized" | "connection" | "dns" | "incorrectResponse" | "tls" => Self::Validation,
            _ => Self::CaError,
        }
    }

    fn of_error(error: &instant_acme::Error) -> Self {
        use instant_acme::Error;
        match error {
            // Only a challenge or an order can fail its validation. The same
            // words on another request are about the account or the request.
            Error::Api(problem) => match Self::of_problem(problem) {
                Self::Validation => Self::CaError,
                kind => kind,
            },
            Error::Other(inner) if inner.is::<AnswerTooLong>() => Self::CaError,
            Error::Other(_) => Self::CaUnreachable,
            Error::Json(_) | Error::Base64(_) | Error::Str(_) | Error::InvalidUri(_) => {
                Self::CaError
            }
            _ => Self::Internal,
        }
    }
}

pub struct AccountFail {
    pub message: String,
    pub kind: FailKind,
    pub retry_after: Option<std::time::Duration>,
    /// A request that can register an account was sent. The CA may hold a
    /// registration even though no answer came back.
    pub reached_ca: bool,
}

/// One account and the orders it opens. Calls are async on the issuer thread.
pub struct CaSession {
    account: instant_acme::Account,
    heard: Heard,
    wildcard: WildcardSeen,
    pending_creds: Option<(std::path::PathBuf, Vec<u8>)>,
}

pub struct OrderFail {
    pub message: String,
    pub kind: FailKind,
    pub retry_after: Option<std::time::Duration>,
}

/// How a name is proved to the CA.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Dns01,
    Http01,
}

/// What the CA has to find before the challenge is marked ready.
enum Proof {
    /// The name is already authorized.
    None,
    Txt(String),
    /// Token and key authorization.
    Http {
        token: String,
        answer: String,
    },
}

pub struct NameOrder {
    name: String,
    method: Method,
    order: instant_acme::Order,
    challenge_url: Option<String>,
    proof: Proof,
    heard: Heard,
}

impl NameOrder {
    /// The TXT value of a DNS-01 order that still has to be proved.
    pub fn txt_value(&self) -> Option<&str> {
        match &self.proof {
            Proof::Txt(value) => Some(value),
            _ => None,
        }
    }

    /// The token and key authorization of an HTTP-01 order, likewise.
    pub fn http_answer(&self) -> Option<(&str, &str)> {
        match &self.proof {
            Proof::Http { token, answer } => Some((token, answer)),
            _ => None,
        }
    }

    pub async fn finish(mut self, poll: std::time::Duration) -> Result<Vec<u8>, OrderFail> {
        use instant_acme::OrderStatus;
        if let Some(url) = self.challenge_url.clone() {
            self.order
                .set_challenge_ready(&url)
                .await
                .map_err(|e| self.fail_with(&e))?;
        }
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            if tokio::time::Instant::now() >= deadline {
                return Err(self.fail(FailKind::Timeout, "order did not become ready".into()));
            }
            let refreshed = self.order.refresh().await;
            let state = match refreshed {
                Ok(state) => state,
                Err(err) => return Err(self.fail_with(&err)),
            };
            let status = state.status;
            let problem = state.error.clone();
            match status {
                OrderStatus::Ready | OrderStatus::Valid => break,
                OrderStatus::Invalid => return Err(self.invalid(problem).await),
                _ => tokio::time::sleep(poll).await,
            }
        }
        if self.order.state().status == OrderStatus::Valid {
            return Err(self.fail(
                FailKind::CaError,
                "order was already valid before the key was created".into(),
            ));
        }
        let internal =
            |order: &Self, e: rcgen::Error| order.fail(FailKind::Internal, e.to_string());
        let mut params = rcgen::CertificateParams::new(vec![self.name.clone()])
            .map_err(|e| internal(&self, e))?;
        params.distinguished_name = rcgen::DistinguishedName::new();
        let key_pair = rcgen::KeyPair::generate().map_err(|e| internal(&self, e))?;
        let csr = params
            .serialize_request(&key_pair)
            .map_err(|e| internal(&self, e))?;
        let key_pem = key_pair.serialize_pem();
        self.order
            .finalize(csr.der())
            .await
            .map_err(|e| self.fail_with(&e))?;
        let chain = self.poll_certificate(poll).await?;
        Ok(format!("{key_pem}{chain}").into_bytes())
    }

    /// The failure of an order the CA turned invalid. The order often does not
    /// say why. The challenge does, and for HTTP-01 it is asked, so that a CAA
    /// refusal is not reported as a failed validation.
    async fn invalid(&mut self, problem: Option<instant_acme::Problem>) -> OrderFail {
        let mut problem = problem;
        if self.method == Method::Http01 && problem.is_none() {
            if let Ok(authorizations) = self.order.authorizations().await {
                problem = authorizations
                    .into_iter()
                    .flat_map(|authz| authz.challenges)
                    .find_map(|challenge| challenge.error);
            }
        }
        let kind = match problem.as_ref().map(FailKind::of_problem) {
            Some(kind @ (FailKind::RateLimited | FailKind::RejectedName)) => kind,
            _ => FailKind::Validation,
        };
        let message = problem
            .and_then(|problem| problem.detail)
            .unwrap_or_else(|| "order invalid".into());
        self.fail(kind, message)
    }

    async fn poll_certificate(&mut self, poll: std::time::Duration) -> Result<String, OrderFail> {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            if tokio::time::Instant::now() >= deadline {
                return Err(self.fail(FailKind::Timeout, "certificate not available".into()));
            }
            match self
                .order
                .certificate()
                .await
                .map_err(|e| self.fail_with(&e))?
            {
                Some(chain) => return Ok(chain),
                None => tokio::time::sleep(poll).await,
            }
        }
    }

    fn fail_with(&self, error: &instant_acme::Error) -> OrderFail {
        self.fail(FailKind::of_error(error), error.to_string())
    }

    fn fail(&self, kind: FailKind, message: String) -> OrderFail {
        OrderFail {
            message,
            kind,
            retry_after: self.heard.left(),
        }
    }
}

/// The challenge an authorization leaves to do, or `None` when it is already
/// valid. For HTTP-01 the authorization has to be the one that was ordered:
/// `wildcard` says that the CA gave one for the names below it instead.
fn proof_for<'a>(
    name: &str,
    method: Method,
    authorizations: &'a [instant_acme::Authorization],
    wildcard: bool,
) -> Result<Option<(&'a instant_acme::Challenge, Method)>, String> {
    use instant_acme::{AuthorizationStatus, ChallengeType};
    if method == Method::Dns01 {
        let Some(authz) = authorizations
            .iter()
            .find(|authz| authz.status != AuthorizationStatus::Valid)
        else {
            return Ok(None);
        };
        let challenge = challenge_of(
            authz_dns_name(authz),
            &authz.challenges,
            ChallengeType::Dns01,
        )?;
        return Ok(Some((challenge, method)));
    }
    let [authz] = authorizations else {
        return Err(format!(
            "the order for {name} has {} authorizations instead of one",
            authorizations.len()
        ));
    };
    if !authz_dns_name(authz).eq_ignore_ascii_case(name) {
        return Err(format!("the order for {name} authorizes another name"));
    }
    if wildcard {
        return Err(format!("the authorization for {name} is for a wildcard"));
    }
    match authz.status {
        AuthorizationStatus::Valid => return Ok(None),
        AuthorizationStatus::Pending => {}
        other => return Err(format!("the authorization for {name} is {other:?}")),
    }
    let challenge = challenge_of(name, &authz.challenges, ChallengeType::Http01)?;
    if !crate::challenge::is_token(&challenge.token) {
        return Err(format!(
            "http-01 challenge for {name} has a token that is too long"
        ));
    }
    Ok(Some((challenge, method)))
}

impl CaSession {
    /// Retry storing credentials that were registered but not yet on disk.
    pub fn flush_pending(&mut self) -> Result<(), AcmeError> {
        let Some((path, bytes)) = self.pending_creds.clone() else {
            return Ok(());
        };
        atomic_write(&path, &bytes)?;
        self.pending_creds = None;
        Ok(())
    }

    pub async fn begin(&self, name: &str, method: Method) -> Result<NameOrder, OrderFail> {
        use instant_acme::{Identifier, NewOrder};
        let fail = |e: instant_acme::Error| OrderFail {
            message: e.to_string(),
            kind: FailKind::of_error(&e),
            retry_after: self.heard.left(),
        };
        let mut order = self
            .account
            .new_order(&NewOrder {
                identifiers: &[Identifier::Dns(name.to_owned())],
            })
            .await
            .map_err(fail)?;
        // An HTTP-01 order alone looks at the member the library leaves out.
        self.wildcard.look(method == Method::Http01);
        let authorizations = order.authorizations().await.map_err(fail)?;
        let wildcard = self.wildcard.found();
        let challenge =
            proof_for(name, method, &authorizations, wildcard).map_err(|message| OrderFail {
                message,
                kind: FailKind::CaError,
                retry_after: self.heard.left(),
            })?;
        let (challenge_url, proof) = match challenge {
            None => (None, Proof::None),
            Some((challenge, method)) => {
                let key = order.key_authorization(challenge);
                let proof = match method {
                    Method::Dns01 => Proof::Txt(key.dns_value()),
                    Method::Http01 => Proof::Http {
                        token: challenge.token.clone(),
                        answer: key.as_str().to_owned(),
                    },
                };
                (Some(challenge.url.clone()), proof)
            }
        };
        Ok(NameOrder {
            name: name.to_owned(),
            method,
            order,
            challenge_url,
            proof,
            heard: self.heard.clone(),
        })
    }
}

/// `heard` takes every `Retry-After` of the account's answers, of this call
/// and of the orders that follow.
pub async fn open_account(
    directory: &str,
    email: &str,
    account_dir: &std::path::Path,
    timeout: std::time::Duration,
    heard: &Heard,
) -> Result<CaSession, AccountFail> {
    let http = match RetryClient::new(timeout, heard.clone()) {
        Ok(http) => http,
        Err(err) => {
            return Err(AccountFail {
                message: err.to_string(),
                kind: FailKind::Internal,
                retry_after: None,
                reached_ca: false,
            });
        }
    };
    let posted = std::sync::Arc::clone(&http.posted);
    let wildcard = http.wildcard.clone();
    match load_or_create_account(directory, email, account_dir, Box::new(http)).await {
        Ok((account, pending_creds)) => Ok(CaSession {
            account,
            heard: heard.clone(),
            wildcard,
            pending_creds,
        }),
        Err(err) => Err(AccountFail {
            message: err.to_string(),
            kind: match &err {
                AcmeError::Ca(kind, _) => *kind,
                _ => FailKind::Internal,
            },
            retry_after: heard.left(),
            reached_ca: posted.load(std::sync::atomic::Ordering::Relaxed),
        }),
    }
}

/// The furthest instant the CA asked to be left alone until, over every answer
/// since the last [`Self::clear`]. The issuer keeps it, so it outlives a
/// request that is cut off after its headers.
#[derive(Clone, Default)]
pub struct Heard(
    std::sync::Arc<std::sync::Mutex<Option<(std::time::Duration, tokio::time::Instant)>>>,
);

impl Heard {
    fn lock(
        &self,
    ) -> std::sync::MutexGuard<'_, Option<(std::time::Duration, tokio::time::Instant)>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// An answer that just arrived asks for `wait`. A shorter one does not
    /// take back what an earlier one said.
    pub fn note(&self, wait: std::time::Duration) {
        let mut slot = self.lock();
        if slot.is_none_or(|(asked, at)| asked.saturating_sub(at.elapsed()) < wait) {
            *slot = Some((wait, tokio::time::Instant::now()));
        }
    }

    /// What is left of it, counted from its answer. `None` when it is over.
    pub fn left(&self) -> Option<std::time::Duration> {
        let (asked, at) = (*self.lock())?;
        Some(asked.saturating_sub(at.elapsed())).filter(|left| !left.is_zero())
    }

    pub fn clear(&self) {
        *self.lock() = None;
    }
}

/// Whether an authorization among the answers says `"wildcard": true`. The
/// library's type has no such member, so it is read before the library sees
/// the answer, and only while somebody looks.
#[derive(Clone, Default)]
struct WildcardSeen(std::sync::Arc<std::sync::Mutex<Option<bool>>>);

impl WildcardSeen {
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<bool>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Forget what was found, and look at the answers from here on, or not.
    fn look(&self, look: bool) {
        *self.lock() = look.then_some(false);
    }

    /// Stop looking.
    fn found(&self) -> bool {
        self.lock().take().unwrap_or(false)
    }

    fn note(&self, answer: &[u8]) {
        if let Some(found) = self.lock().as_mut() {
            *found |= is_wildcard(answer);
        }
    }
}

/// An answer that does not say it clearly, with another type or twice, counts
/// as one for a wildcard.
fn is_wildcard(authorization: &[u8]) -> bool {
    #[derive(serde::Deserialize)]
    struct Member {
        wildcard: Option<bool>,
    }
    serde_json::from_slice::<Member>(authorization)
        .map_or(true, |member| member.wildcard == Some(true))
}

/// The HTTP client every ACME call goes through. It has a timeout, notes each
/// `Retry-After` as soon as the headers are in, and notes whether a POST was sent. Before the account
/// exists the only POST is the registration.
struct RetryClient {
    inner: reqwest::Client,
    heard: Heard,
    wildcard: WildcardSeen,
    posted: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl RetryClient {
    fn new(timeout: std::time::Duration, heard: Heard) -> Result<Self, reqwest::Error> {
        Ok(Self {
            inner: reqwest::ClientBuilder::new().timeout(timeout).build()?,
            heard,
            wildcard: Default::default(),
            posted: Default::default(),
        })
    }
}

impl instant_acme::HttpClient for RetryClient {
    fn request(
        &self,
        req: http::Request<http_body_util::Full<bytes::Bytes>>,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<instant_acme::BytesResponse, instant_acme::Error>,
                > + Send,
        >,
    > {
        let client = self.inner.clone();
        let heard = self.heard.clone();
        let wildcard = self.wildcard.clone();
        let posted = std::sync::Arc::clone(&self.posted);
        Box::pin(async move {
            use http_body_util::BodyExt;
            let (parts, body) = req.into_parts();
            if parts.method == http::Method::POST {
                posted.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            let data = body
                .collect()
                .await
                .map_err(|e| instant_acme::Error::Other(Box::new(e)))?
                .to_bytes();
            let method = reqwest::Method::from_bytes(parts.method.as_str().as_bytes())
                .map_err(|e| instant_acme::Error::Other(e.into()))?;
            let mut builder = client.request(method, parts.uri.to_string()).body(data);
            for (name, value) in parts.headers.iter() {
                builder = builder.header(name, value);
            }
            let resp = builder
                .send()
                .await
                .map_err(|e| instant_acme::Error::Other(e.into()))?;
            let value = resp.headers().get(http::header::RETRY_AFTER);
            let text = value.and_then(|value| value.to_str().ok());
            if let Some(wait) = text.and_then(parse_retry_after) {
                heard.note(wait);
            }
            let status = resp.status();
            let headers = resp.headers().clone();
            let bytes = read_bounded(resp).await?;
            // An error is not an authorization, and nor is a nonce.
            if status.is_success() && parts.method == http::Method::POST {
                wildcard.note(&bytes);
            }
            let mut out = http::Response::builder().status(status);
            for (name, value) in headers.iter() {
                out = out.header(name, value);
            }
            let response = out
                .body(http_body_util::Full::new(bytes))
                .map_err(instant_acme::Error::Http)?;
            Ok(instant_acme::BytesResponse::from(response))
        })
    }
}

/// Longest answer of the CA that is read. A chain has to fit in a bundle, and
/// everything else is far smaller.
const ANSWER_MAX: usize = 2 * crate::files::MAX_PEM as usize;

#[derive(Debug, Error)]
#[error("the CA's answer is longer than {ANSWER_MAX} bytes")]
struct AnswerTooLong;

async fn read_bounded(mut resp: reqwest::Response) -> Result<bytes::Bytes, instant_acme::Error> {
    let mut body = bytes::BytesMut::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| instant_acme::Error::Other(e.into()))?
    {
        if body.len() + chunk.len() > ANSWER_MAX {
            return Err(instant_acme::Error::Other(Box::new(AnswerTooLong)));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body.freeze())
}

fn parse_retry_after(text: &str) -> Option<std::time::Duration> {
    let text = text.trim();
    if let Ok(secs) = text.parse::<u64>() {
        return Some(std::time::Duration::from_secs(secs));
    }
    let date = httpdate::parse_http_date(text).ok()?;
    let wait = date.duration_since(std::time::SystemTime::now()).ok()?;
    let secs = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
    Some(std::time::Duration::from_secs(secs))
}

async fn load_or_create_account(
    directory: &str,
    email: &str,
    account_dir: &std::path::Path,
    http: Box<dyn instant_acme::HttpClient>,
) -> Result<(instant_acme::Account, Option<(std::path::PathBuf, Vec<u8>)>), AcmeError> {
    use instant_acme::{Account, AccountCredentials, NewAccount};
    fs::create_dir_all(account_dir)?;
    let account_path = account_dir.join("account.json");
    if let Some(data) = read_saved_account(&account_path)? {
        #[derive(serde::Deserialize)]
        struct SavedDirectory {
            directory: Option<String>,
        }
        let saved: SavedDirectory = serde_json::from_slice(&data)
            .map_err(|e| AcmeError::Acme(format!("account.json parse: {e}")))?;
        if saved.directory.as_deref() != Some(directory) {
            tracing::error!(
                saved = ?saved.directory,
                configured = directory,
                "account file is for a different ACME directory; leaving the file in place"
            );
            return Err(AcmeError::Acme(
                "saved ACME directory does not match the configured directory".into(),
            ));
        }
        let creds: AccountCredentials = serde_json::from_slice(&data)
            .map_err(|e| AcmeError::Acme(format!("account.json parse: {e}")))?;
        return Ok((Account::from_credentials_and_http(creds, http).await?, None));
    }
    // Before the CA registers a key, the directory that will hold it and the
    // state root above are synced, on every try: that they exist does not
    // show an earlier sync succeeded. Then prove the directory takes a file.
    if let Some(state_root) = account_dir.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::File::open(state_root)?.sync_all()?;
    }
    fs::File::open(account_dir)?.sync_all()?;
    let probe = account_dir.join(format!(".account-probe-{}", std::process::id()));
    {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(&probe)?;
        fs::remove_file(&probe)?;
    }
    let contact = format!("mailto:{email}");
    let (account, credentials) = Account::create_with_http(
        &NewAccount {
            contact: &[contact.as_str()],
            terms_of_service_agreed: true,
            only_return_existing: false,
        },
        directory,
        None,
        http,
    )
    .await?;
    let creds_json = serde_json::to_vec(&credentials)
        .map_err(|e| AcmeError::Acme(format!("serialize credentials: {e}")))?;
    if let Err(err) = atomic_write(&account_path, &creds_json) {
        // The key is already registered. Keep it and retry the write.
        tracing::error!(error = %err, "account credentials could not be stored; retrying the write");
        return Ok((account, Some((account_path, creds_json))));
    }
    Ok((account, None))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tempfile::TempDir;

    fn make_config(state_dir: &std::path::Path) -> AcmeConfig {
        AcmeConfig {
            directory_url: "https://acme-staging-v02.api.letsencrypt.org/directory".into(),
            email: "test@example.com".into(),
            domains: vec![
                "*.vm.worldtree.network".into(),
                "vm.worldtree.network".into(),
            ],
            state_dir: state_dir.to_owned(),
            renew_before: Duration::from_secs(30 * 24 * 3600),
        }
    }

    // 5. strip_wildcard_gives_base_fqdn
    #[test]
    fn strip_wildcard_gives_base_fqdn() {
        assert_eq!(
            strip_wildcard("*.vm.worldtree.network"),
            "vm.worldtree.network"
        );
        assert_eq!(
            strip_wildcard("vm.worldtree.network"),
            "vm.worldtree.network"
        );
        assert_eq!(strip_wildcard("*.example.com"), "example.com");
        assert_eq!(strip_wildcard("example.com"), "example.com");
    }

    // 7. manual_dns_instructions formats fqdn + value correctly
    #[test]
    fn manual_dns_instructions_formats_records() {
        let records = vec![
            (
                "_acme-challenge.zine.identikey.io".to_string(),
                "abc123value".to_string(),
            ),
            (
                "_acme-challenge.identikey.io".to_string(),
                "def456value".to_string(),
            ),
        ];
        let out = manual_dns_instructions(&records);
        assert!(out.contains("Create these DNS TXT records, then press Enter:"));
        assert!(out.contains("_acme-challenge.zine.identikey.io  TXT  \"abc123value\""));
        assert!(out.contains("_acme-challenge.identikey.io  TXT  \"def456value\""));
        // Each record on its own line.
        assert_eq!(out.lines().count(), 3);
    }

    #[tokio::test]
    async fn issue_http01_rejects_wildcard() {
        let dir = TempDir::new().unwrap();
        let mut cfg = make_config(dir.path());
        cfg.domains = vec!["*.example.com".into()];
        let err = match issue_http01(&cfg, dir.path()).await {
            Err(e) => e,
            Ok(_) => panic!("wildcard must be rejected"),
        };
        assert!(err.to_string().contains("wildcard"), "got {err}");
    }

    // 6. challenge_fqdn_is_prefixed_with_underscore_acme_challenge
    #[test]
    fn authorization_with_dns_persist_01_selects_dns01() {
        let json = r#"{
            "status": "pending",
            "identifier": {"type": "dns", "value": "example.com"},
            "challenges": [
                {"type": "http-01", "status": "pending", "token": "http-tok", "url": "https://ca.example/http"},
                {"type": "dns-01", "status": "pending", "token": "dns-tok", "url": "https://ca.example/dns"},
                {"type": "tls-alpn-01", "status": "pending", "token": "tls-tok", "url": "https://ca.example/tls"},
                {"type": "dns-persist-01", "status": "pending", "url": "https://ca.example/persist", "issuer-domain-names": ["example.com"]}
            ]
        }"#;
        let authz: instant_acme::Authorization =
            serde_json::from_str(json).expect("authorization with dns-persist-01 parses");
        let persist = authz
            .challenges
            .iter()
            .find(|c| matches!(c.r#type, instant_acme::ChallengeType::Unknown(ref t) if t == "dns-persist-01"))
            .expect("dns-persist-01 is present");
        assert!(persist.token.is_empty(), "persist challenge has no token");
        let selected = challenge_of(
            "example.com",
            &authz.challenges,
            instant_acme::ChallengeType::Dns01,
        )
        .expect("dns-01 is selected");
        assert_eq!(selected.token, "dns-tok");
        assert_eq!(selected.url, "https://ca.example/dns");
    }

    #[test]
    fn empty_token_challenge_is_refused() {
        let json = r#"{
            "status": "pending",
            "identifier": {"type": "dns", "value": "example.com"},
            "challenges": [
                {"type": "dns-01", "status": "pending", "token": "", "url": "https://ca.example/dns"},
                {"type": "http-01", "status": "pending", "url": "https://ca.example/http"}
            ]
        }"#;
        let authz: instant_acme::Authorization = serde_json::from_str(json).expect("parses");
        let dns = challenge_of(
            "example.com",
            &authz.challenges,
            instant_acme::ChallengeType::Dns01,
        )
        .expect_err("empty dns-01 token");
        assert!(
            dns.contains("example.com") && dns.contains("empty token"),
            "{dns}"
        );
        let http = challenge_of(
            "example.com",
            &authz.challenges,
            instant_acme::ChallengeType::Http01,
        )
        .expect_err("missing http-01 token");
        assert!(
            http.contains("example.com") && http.contains("empty token"),
            "{http}"
        );
    }

    fn problem(kind: &str) -> instant_acme::Problem {
        serde_json::from_value(serde_json::json!({
            "type": format!("urn:ietf:params:acme:error:{kind}"),
            "detail": "a detail",
            "status": 400,
        }))
        .unwrap()
    }

    #[test]
    fn each_answer_of_the_ca_has_its_word() {
        use instant_acme::Error;
        // On a challenge or an order, and on any other request.
        for (kind, proof, request) in [
            ("unauthorized", "validation", "ca_error"),
            ("connection", "validation", "ca_error"),
            ("dns", "validation", "ca_error"),
            ("incorrectResponse", "validation", "ca_error"),
            ("tls", "validation", "ca_error"),
            ("rateLimited", "rate_limited", "rate_limited"),
            ("rejectedIdentifier", "rejected_name", "rejected_name"),
            ("unsupportedIdentifier", "rejected_name", "rejected_name"),
            ("caa", "rejected_name", "rejected_name"),
            ("serverInternal", "ca_error", "ca_error"),
            ("malformed", "ca_error", "ca_error"),
            ("never-heard-of", "ca_error", "ca_error"),
        ] {
            assert_eq!(FailKind::of_problem(&problem(kind)).as_str(), proof);
            let error = Error::Api(problem(kind));
            assert_eq!(FailKind::of_error(&error).as_str(), request, "{kind}");
        }
        let mut other = problem("caa");
        other.r#type = Some("https://ca.example/caa".into());
        assert_eq!(FailKind::of_problem(&other), FailKind::CaError);
        let json = serde_json::from_str::<u8>("x").unwrap_err();
        assert_eq!(FailKind::of_error(&Error::Json(json)), FailKind::CaError);
        let gone = std::io::Error::other("no route");
        assert_eq!(
            FailKind::of_error(&Error::Other(Box::new(gone))),
            FailKind::CaUnreachable
        );
    }

    #[test]
    fn a_token_that_is_not_base64url_is_refused() {
        for token in ["../x", "/etc/x", "a/b", "a.b", "a b", "é"] {
            let json = format!(
                r#"{{"status":"pending","identifier":{{"type":"dns","value":"example.com"}},
                "challenges":[{{"type":"http-01","status":"pending","token":"{token}","url":"https://ca.example/h"}}]}}"#
            );
            let authz: instant_acme::Authorization = serde_json::from_str(&json).unwrap();
            let err = challenge_of(
                "example.com",
                &authz.challenges,
                instant_acme::ChallengeType::Http01,
            )
            .expect_err(token);
            assert!(err.contains("not base64url"), "{err}");
        }
        let json = r#"{"status":"pending","identifier":{"type":"dns","value":"example.com"},
            "challenges":[{"type":"http-01","status":"pending","token":"Ab0-_z","url":"https://ca.example/h"}]}"#;
        let authz: instant_acme::Authorization = serde_json::from_str(json).unwrap();
        assert!(challenge_of(
            "example.com",
            &authz.challenges,
            instant_acme::ChallengeType::Http01
        )
        .is_ok());
    }

    fn authorization(name: &str, status: &str, challenge: &str) -> instant_acme::Authorization {
        serde_json::from_str(&format!(
            r#"{{"status":"{status}","identifier":{{"type":"dns","value":"{name}"}},
            "challenges":[{challenge}]}}"#
        ))
        .unwrap()
    }

    fn http_challenge(token: &str) -> String {
        format!(
            r#"{{"type":"http-01","status":"pending","token":"{token}","url":"https://ca.example/h"}}"#
        )
    }

    #[test]
    fn an_http01_order_is_proved_by_its_own_authorization_only() {
        let name = "a.example.com";
        let proof = |authorizations: &[instant_acme::Authorization]| {
            proof_for(name, Method::Http01, authorizations, false)
                .map(|found| found.map(|(challenge, method)| (challenge.token.clone(), method)))
        };
        let pending = |token: &str| authorization(name, "pending", &http_challenge(token));
        assert_eq!(
            proof(&[pending("tok")]),
            Ok(Some(("tok".into(), Method::Http01)))
        );
        // Already proved: nothing is left to do, whatever it lists.
        assert_eq!(proof(&[authorization(name, "valid", "")]), Ok(None));
        // The CA's answer to our lowercase name may differ in case.
        let upper = authorization("A.Example.com", "pending", &http_challenge("tok"));
        assert!(proof(&[upper]).is_ok());

        assert!(proof(&[]).is_err());
        assert!(proof(&[pending("tok"), pending("tok")]).is_err());
        let other = |status| authorization("b.example.com", status, &http_challenge("tok"));
        assert!(proof(&[other("pending")]).is_err());
        assert!(proof(&[other("valid")]).is_err());
        for status in ["invalid", "expired", "revoked"] {
            let authz = authorization(name, status, &http_challenge("tok"));
            assert!(proof(&[authz]).is_err(), "{status}");
        }
        let dns =
            r#"{"type":"dns-01","status":"pending","token":"t","url":"https://ca.example/d"}"#;
        assert!(proof(&[authorization(name, "pending", dns)]).is_err());
        assert!(proof(&[pending("")]).is_err());
        assert!(proof(&[pending("../x")]).is_err());
        assert!(proof(&[pending(&"a".repeat(128))]).is_ok());
        assert!(proof(&[pending(&"a".repeat(129))]).is_err());
    }

    /// RFC 8555, section 7.1.4: the identifier is the bare name, and only this
    /// member says that the names below it are meant.
    #[test]
    fn tg38_an_authorization_of_a_wildcard_proves_no_http01_order() {
        let name = "a.example.com";
        for status in ["valid", "pending"] {
            let authz = [authorization(name, status, &http_challenge("tok"))];
            assert!(proof_for(name, Method::Http01, &authz, false).is_ok());
            let refused = proof_for(name, Method::Http01, &authz, true).unwrap_err();
            assert!(refused.contains("wildcard"), "{status}: {refused}");
        }
        for (member, wildcard) in [
            ("", false),
            (r#", "wildcard": false"#, false),
            (r#", "wildcard": null"#, false),
            (r#", "wildcard": true"#, true),
            (r#", "wildcard": "true""#, true),
            (r#", "wildcard": false, "wildcard": true"#, true),
        ] {
            let answer = format!(r#"{{"status": "valid", "challenges": []{member}}}"#);
            assert_eq!(is_wildcard(answer.as_bytes()), wildcard, "{member}");
        }
        // Nothing is kept from one order to the next, or read for DNS-01.
        let seen = WildcardSeen::default();
        let answer = br#"{"wildcard": true}"#;
        seen.look(true);
        seen.note(answer);
        seen.note(b"{}");
        assert!(seen.found());
        assert!(!seen.found());
        seen.note(answer);
        assert!(!seen.found());
        seen.look(true);
        seen.note(answer);
        seen.look(false);
        seen.note(answer);
        assert!(!seen.found());
    }

    #[test]
    fn challenge_fqdn_is_prefixed_with_underscore_acme_challenge() {
        assert_eq!(
            challenge_fqdn("*.vm.worldtree.network"),
            "_acme-challenge.vm.worldtree.network"
        );
        assert_eq!(
            challenge_fqdn("vm.worldtree.network"),
            "_acme-challenge.vm.worldtree.network"
        );
        assert_eq!(challenge_fqdn("example.com"), "_acme-challenge.example.com");
    }

    #[test]
    fn expiry_reminder_due_inside_threshold_and_past() {
        let now = UNIX_EPOCH + Duration::from_secs(1_000_000);
        let threshold = Duration::from_secs(30 * 24 * 3600);
        assert!(expiry_reminder_due(
            now + Duration::from_secs(24 * 3600),
            threshold,
            now
        ));
        assert!(expiry_reminder_due(
            now - Duration::from_secs(5),
            threshold,
            now
        ));
        assert!(!expiry_reminder_due(
            now + Duration::from_secs(31 * 24 * 3600),
            threshold,
            now
        ));
        // Exactly on the threshold counts: the renewal window has opened.
        assert!(expiry_reminder_due(now + threshold, threshold, now));
    }

    #[test]
    fn install_cert_owner_sets_modes_for_current_user() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("fullchain.pem"), b"cert").unwrap();
        fs::write(dir.path().join("privkey.pem"), b"key").unwrap();
        fs::write(dir.path().join("metadata.json"), b"{}").unwrap();
        let user = std::process::Command::new("id")
            .arg("-un")
            .output()
            .unwrap();
        assert!(user.status.success());
        let name = String::from_utf8_lossy(&user.stdout).trim().to_owned();
        install_cert_owner(dir.path(), &name).expect("chown to self");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |n: &str| {
                fs::metadata(dir.path().join(n))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777
            };
            assert_eq!(mode("privkey.pem"), 0o600);
            assert_eq!(mode("fullchain.pem"), 0o640);
            assert_eq!(mode("metadata.json"), 0o640);
            assert_eq!(
                fs::metadata(dir.path()).unwrap().permissions().mode() & 0o777,
                0o750
            );
            let uid = std::process::Command::new("id").arg("-u").output().unwrap();
            let expect: u32 = String::from_utf8_lossy(&uid.stdout).trim().parse().unwrap();
            let got = fs::metadata(dir.path().join("privkey.pem")).unwrap();
            assert_eq!(file_uid(&got), expect);
        }
    }

    #[cfg(unix)]
    fn file_uid(meta: &fs::Metadata) -> u32 {
        use std::os::unix::fs::MetadataExt;
        meta.uid()
    }

    #[test]
    fn install_cert_owner_rejects_blank_user() {
        let dir = TempDir::new().unwrap();
        assert!(install_cert_owner(dir.path(), "").is_err());
        assert!(install_cert_owner(dir.path(), "no such user").is_err());
    }
}
