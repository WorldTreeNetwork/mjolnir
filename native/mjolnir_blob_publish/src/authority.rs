//! Offline owner operations: keys, authority records, withdrawal and head
//! recovery.
//!
//! Nothing here opens a socket. Secrets come from protected files and are
//! never returned or printed. Every output file is created new, so a command
//! cannot replace a key or a signed record.
//!
//! The commands cannot know what the service has committed. Each one signs the
//! record after the state it was given, and the service refuses it if that
//! state is stale.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use mjolnir_blob_publication::{
    check_advance, check_head_target, check_pinned_release, check_withdrawal_target, Advance,
    AnySigned, Authority, Delegate, Head, NamespaceId, Operation, Policy, PublicKey,
    PublicationName, Reason, Record, RecordId, Release, Signed, SoftwareSigner, Verifier,
    Visibility, Withdrawal, MAX_ENVELOPE_BYTES,
};
use mjolnir_blob_resolver::{decode_resolve, MAX_RESOLVE_BODY};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use crate::decide::{ALERT_WINDOW, DAY, HEAD_LIFETIME};
use crate::run::open_signer;
use crate::DEFAULT_NAME;

const PUBLIC_FORMAT: &str = "mjolnir-blob-public-key/v1";
/// The only rights a CI key may have. Withdrawal stays with the owner.
const CI_OPS: [Operation; 3] = [Operation::Head, Operation::Release, Operation::Upload];

/// Messages never contain input or key material.
#[derive(Debug, thiserror::Error)]
pub enum AuthorityError {
    #[error("{0}")]
    Input(&'static str),
    #[error("signing key file was refused")]
    Key,
    #[error("the system random source failed")]
    Random,
    #[error("output already exists; nothing was overwritten")]
    Exists,
    #[error("output could not be written")]
    Write,
    #[error("record was not signed: {0}")]
    Sign(#[from] mjolnir_blob_publication::SignError),
    #[error("record is not acceptable: {0}")]
    Verify(#[from] mjolnir_blob_publication::VerifyError),
    #[error("envelope is not acceptable: {0}")]
    Envelope(#[from] mjolnir_blob_publication::EnvelopeError),
}

type Result<T> = std::result::Result<T, AuthorityError>;

fn refuse<T>(why: &'static str) -> Result<T> {
    Err(AuthorityError::Input(why))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyRole {
    Owner,
    Ci,
}

impl KeyRole {
    const fn tag(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Ci => "ci",
        }
    }
}

// --- keys --------------------------------------------------------------------

/// Create one seed file, mode 0600, in a private directory. The result holds
/// only the public half.
pub fn keygen(role: KeyRole, out: &Path) -> Result<Value> {
    private_parent(out)?;
    let mut seed = Zeroizing::new([0u8; 32]);
    getrandom::getrandom(seed.as_mut_slice()).map_err(|_| AuthorityError::Random)?;
    let mut text = Zeroizing::new(Vec::with_capacity(78));
    text.extend_from_slice(b"ed25519-seed:");
    for byte in seed.iter() {
        for nibble in [byte >> 4, byte & 15] {
            text.push(b"0123456789abcdef"[usize::from(nibble)]);
        }
    }
    text.push(b'\n');
    write_new(out, &text, 0o600)?;
    // Read the file back, so the public key printed is the one that was stored.
    let (_, key) = open_key(out)?;
    Ok(public_json(role, &key))
}

/// Write the public half of a key file for transfer to another machine.
pub fn export_public(role: KeyRole, key_file: &Path, out: &Path) -> Result<Value> {
    let (_, key) = open_key(key_file)?;
    let body = public_json(role, &key);
    write_new(out, format!("{body}\n").as_bytes(), 0o644)?;
    Ok(body)
}

fn public_json(role: KeyRole, key: &PublicKey) -> Value {
    let mut body = json!({
        "format": PUBLIC_FORMAT,
        "role": role.tag(),
        "public_key": key.to_string(),
    });
    if role == KeyRole::Owner {
        body["namespace"] = json!(key.namespace().to_string());
    }
    body
}

fn read_ci_public(path: &Path) -> Result<PublicKey> {
    const BAD: AuthorityError = AuthorityError::Input("CI public key file is not valid");
    let body: Value = serde_json::from_slice(&read_file(path, 1024)?).map_err(|_| BAD)?;
    let field = |name: &str| body.get(name).and_then(Value::as_str);
    if field("format") != Some(PUBLIC_FORMAT) {
        return Err(BAD);
    }
    if field("role") != Some(KeyRole::Ci.tag()) {
        return refuse("public key file is not for a CI key");
    }
    field("public_key").ok_or(BAD)?.parse().map_err(|_| BAD)
}

fn open_key(path: &Path) -> Result<(SoftwareSigner, PublicKey)> {
    open_signer(path).map_err(|_| AuthorityError::Key)
}

// --- authority ---------------------------------------------------------------

/// The owner key, the namespace it must own, and where the record goes.
pub struct Owner<'a> {
    pub key_file: &'a Path,
    /// From the owner's public export, not from this key file.
    pub namespace: NamespaceId,
    pub now: u64,
    pub out: &'a Path,
}

impl Owner<'_> {
    fn signer(&self) -> Result<(SoftwareSigner, PublicKey)> {
        let (signer, key) = open_key(self.key_file)?;
        if key.namespace() != self.namespace {
            return refuse("this key does not own the namespace");
        }
        Ok((signer, key))
    }

    fn verifier(&self) -> Verifier {
        Verifier::new(self.namespace, Policy::default())
    }

    fn after(&self, days: u64) -> Result<u64> {
        days.checked_mul(DAY)
            .and_then(|span| self.now.checked_add(span))
            .ok_or(AuthorityError::Input("lifetime overflow"))
    }

    /// Open the authority to act under. It may have expired: only a new
    /// authority may follow an expired one, and other callers check again.
    fn current(&self, path: &Path) -> Result<Signed<Authority>> {
        let current: Signed<Authority> = open_record(path)?;
        if current.record().ns != self.namespace {
            return refuse("authority is for a different namespace");
        }
        if self.now < current.record().issued {
            return refuse("the clock is before the current authority was issued");
        }
        Ok(current)
    }

    fn ci_delegate(&self, public: &Path, days: u64) -> Result<Delegate> {
        let exp = self.after(days)?;
        if exp - self.now < ALERT_WINDOW {
            return refuse("a CI key needs at least 30 days, or it cannot sign a head");
        }
        Ok(Delegate {
            key: read_ci_public(public)?,
            names: [edgebox()].into(),
            ops: CI_OPS.into(),
            nbf: self.now,
            exp,
        })
    }

    /// Sign, check as the service would, then write.
    fn commit_authority(
        &self,
        current: Option<&Signed<Authority>>,
        next: &Authority,
        signer: &SoftwareSigner,
        snapshot: Option<&Snapshot>,
    ) -> Result<Value> {
        for delegate in &next.delegates {
            if delegate.ops != CI_OPS.into() || delegate.names != [edgebox()].into() {
                return refuse("a delegate is wider than edgebox-image upload, release and head");
            }
        }
        let signed = Signed::sign(next, signer)?;
        if check_advance(current, &signed)? != Advance::New {
            return refuse("the authority would not change");
        }
        let accepted = self.verifier().authority(signed.clone(), self.now)?;
        if let Some(snapshot) = snapshot {
            accepted
                .authorize_head(&snapshot.head, self.now)
                .map_err(|_| {
                    AuthorityError::Input(
                        "the current head would stop being valid; renew it with a remaining key first",
                    )
                })?;
        }
        write_new(self.out, signed.envelope(), 0o644)?;
        Ok(describe(&AnySigned::Authority(signed)))
    }

    /// The new expiry. An earlier one could invalidate a head already served.
    fn authority_expiry(&self, current: &Signed<Authority>, days: Option<u64>) -> Result<u64> {
        let held = current.record().expires;
        let expires = days.map_or(Ok(held), |days| self.after(days))?;
        if expires < held {
            return refuse("the new authority would expire before the current one");
        }
        if expires <= self.now {
            return refuse("the current authority has expired; set --authority-days");
        }
        Ok(expires)
    }
}

/// Sequence 1. The service accepts it only for a namespace with no authority.
pub fn first(owner: &Owner<'_>, ci: &Path, authority_days: u64, ci_days: u64) -> Result<Value> {
    if ci_days > authority_days {
        return refuse("the CI key would outlive the authority");
    }
    let (signer, key) = owner.signer()?;
    let next = Authority::first(
        &key,
        owner.now,
        owner.after(authority_days)?,
        vec![owner.ci_delegate(ci, ci_days)?],
    );
    owner.commit_authority(None, &next, &signer, None)
}

/// First half of a rotation: allow a new CI key and keep the present ones.
pub fn add_ci(
    owner: &Owner<'_>,
    current: &Path,
    ci: &Path,
    ci_days: u64,
    authority_days: Option<u64>,
) -> Result<Value> {
    let (signer, _) = owner.signer()?;
    let current = owner.current(current)?;
    let expires = owner.authority_expiry(&current, authority_days)?;
    let delegate = owner.ci_delegate(ci, ci_days)?;
    if delegate.exp > expires {
        return refuse("the CI key would outlive the authority; set --authority-days");
    }
    let mut delegates = current.record().delegates.clone();
    if delegates.iter().any(|item| item.key == delegate.key) {
        return refuse("this CI key is already listed; generate a new one");
    }
    delegates.push(delegate);
    let next = Authority::following(&current, owner.now, expires, delegates)?;
    owner.commit_authority(Some(&current), &next, &signer, None)
}

/// How a removal treats the head that readers have now.
pub enum Removal<'a> {
    /// A saved `resolve` body proves that a remaining key signed the head.
    Routine { resolve: &'a Path },
    /// Remove at once. The alias may answer 503 until a new head.
    Emergency,
}

/// Leave one CI key out of the next authority.
pub fn remove_ci(
    owner: &Owner<'_>,
    current: &Path,
    key: &PublicKey,
    removal: &Removal<'_>,
    authority_days: Option<u64>,
) -> Result<Value> {
    let (signer, _) = owner.signer()?;
    let current = owner.current(current)?;
    let expires = owner.authority_expiry(&current, authority_days)?;
    let mut delegates = current.record().delegates.clone();
    delegates.retain(|item| item.key != *key);
    if delegates.len() == current.record().delegates.len() {
        return refuse("this CI key is not in the current authority");
    }
    let snapshot = match removal {
        Removal::Emergency => None,
        Removal::Routine { resolve } => {
            let snapshot = read_snapshot(resolve, owner.namespace)?;
            if snapshot.authority.envelope() != current.envelope() {
                return refuse("the resolve file has a different authority");
            }
            Some(snapshot)
        }
    };
    let next = Authority::following(&current, owner.now, expires, delegates)?;
    owner.commit_authority(Some(&current), &next, &signer, snapshot.as_ref())
}

/// A later authority expiry with the same delegates.
pub fn extend(owner: &Owner<'_>, current: &Path, authority_days: u64) -> Result<Value> {
    let (signer, _) = owner.signer()?;
    let current = owner.current(current)?;
    let expires = owner.authority_expiry(&current, Some(authority_days))?;
    let delegates = current.record().delegates.clone();
    let next = Authority::following(&current, owner.now, expires, delegates)?;
    owner.commit_authority(Some(&current), &next, &signer, None)
}

// --- withdrawal and head recovery --------------------------------------------

/// The release an owner acts on. Anyone can sign a release envelope, so the ID
/// comes from the operator's own records and not from the file.
pub struct Target<'a> {
    pub file: &'a Path,
    pub id: RecordId,
}

impl Target<'_> {
    fn open(&self, namespace: NamespaceId) -> Result<Signed<Release>> {
        let release: Signed<Release> = open_record(self.file)?;
        check_pinned_release(&release, namespace, &edgebox(), self.id)?;
        Ok(release)
    }
}

/// What the build record says about the release a head will name. A withdrawal
/// does not need it: a stolen key may have published without a commit.
pub struct Provenance<'a> {
    pub build: u64,
    pub commit: &'a str,
}

/// Permanently refuse one release.
pub fn withdraw(
    owner: &Owner<'_>,
    current: &Path,
    target: &Target<'_>,
    reason: &str,
) -> Result<Value> {
    let (signer, _) = owner.signer()?;
    let authority = owner
        .verifier()
        .authority(owner.current(current)?, owner.now)?;
    let release = target.open(owner.namespace)?;
    let record = Withdrawal {
        ns: owner.namespace,
        name: edgebox(),
        release: release.id(),
        issued: owner.now,
        reason: Reason::new(reason).map_err(|_| {
            AuthorityError::Input("reason must be 1 to 256 printable ASCII characters")
        })?,
    };
    let signed = Signed::sign(&record, &signer)?;
    authority.authorize_withdrawal(&signed, owner.now)?;
    check_withdrawal_target(&signed, &release)?;
    write_new(owner.out, signed.envelope(), 0o644)?;
    Ok(describe(&AnySigned::Withdrawal(signed)))
}

/// Where the current head's sequence and ID come from.
pub enum Previous<'a> {
    /// A `resolve` body saved while the alias still answered.
    Resolve(&'a Path),
    /// `current_seq` and `current_id` from the service's 409 answer. The
    /// service compares both again before it commits.
    Conflict { seq: u64, id: RecordId },
}

/// Sign the next head with the owner key, when no CI key can.
pub fn recover_head(
    owner: &Owner<'_>,
    current: &Path,
    previous: &Previous<'_>,
    target: &Target<'_>,
    provenance: &Provenance<'_>,
    head_days: u64,
) -> Result<Value> {
    let (signer, _) = owner.signer()?;
    let authority = owner
        .verifier()
        .authority(owner.current(current)?, owner.now)?;
    let release = target.open(owner.namespace)?;
    let commit = release.record().commit.as_ref().map(ToString::to_string);
    if release.record().build != provenance.build || commit.as_deref() != Some(provenance.commit) {
        return refuse("build or commit does not match the release");
    }
    if release.record().visibility != Visibility::Public {
        return refuse("the release is not public");
    }
    let lifetime = head_days.saturating_mul(DAY).min(HEAD_LIFETIME);
    let expires = owner
        .now
        .saturating_add(lifetime)
        .min(authority.authority().record().expires);
    if expires.saturating_sub(owner.now) < ALERT_WINDOW {
        return refuse("the head would expire within 30 days; extend the authority first");
    }
    let head = match previous {
        Previous::Resolve(path) => {
            let saved = read_snapshot(path, owner.namespace)?;
            if owner.now < saved.head.record().issued {
                return refuse("the clock is before the current head was issued");
            }
            Head::following(&saved.head, &release, owner.now, expires)?
        }
        Previous::Conflict { seq, id } => Head {
            seq: seq
                .checked_add(1)
                .filter(|next| *next > 1)
                .ok_or(AuthorityError::Input("head sequence is out of range"))?,
            prev: Some(*id),
            ..Head::first(&release, owner.now, expires)
        },
    };
    let signed = Signed::sign(&head, &signer)?;
    authority.authorize_head(&signed, owner.now)?;
    check_head_target(&signed, &release)?;
    write_new(owner.out, signed.envelope(), 0o644)?;
    Ok(describe(&AnySigned::Head(signed)))
}

// --- inspection --------------------------------------------------------------

/// Describe a signed record. Needs no key. With `authority`, also check that
/// the signer may do this now.
pub fn inspect(
    file: &Path,
    namespace: NamespaceId,
    authority: Option<&Path>,
    now: u64,
) -> Result<Value> {
    let record = AnySigned::open(&read_file(file, MAX_ENVELOPE_BYTES)?)?;
    let ns = match &record {
        AnySigned::Authority(signed) => signed.record().ns,
        AnySigned::Release(signed) => signed.record().ns,
        AnySigned::Head(signed) => signed.record().ns,
        AnySigned::Withdrawal(signed) => signed.record().ns,
        AnySigned::Upload(_) => return refuse("an upload intent is not a publication record"),
    };
    if ns != namespace {
        return refuse("record is for a different namespace");
    }
    let verifier = Verifier::new(namespace, Policy::default());
    let mut body = describe(&record);
    body["checked_against_authority"] = json!(authority.is_some());
    if let AnySigned::Authority(signed) = &record {
        if let Some(path) = authority {
            check_advance(Some(&open_record::<Authority>(path)?), signed)?;
        }
        verifier.authority(signed.clone(), now)?;
    } else if let Some(path) = authority {
        let current = verifier.authority(open_record(path)?, now)?;
        match &record {
            AnySigned::Release(signed) => current.authorize_release(signed, now)?,
            AnySigned::Head(signed) => current.authorize_head(signed, now)?,
            AnySigned::Withdrawal(signed) => current.authorize_withdrawal(signed, now)?,
            AnySigned::Authority(_) | AnySigned::Upload(_) => unreachable!("handled above"),
        };
    }
    Ok(body)
}

fn describe(record: &AnySigned) -> Value {
    let id = |id: Option<RecordId>| id.map(|id| id.to_string());
    let (record_id, signer, mut body) = match record {
        AnySigned::Authority(signed) => {
            let item = signed.record();
            let delegates: Vec<Value> = item
                .delegates
                .iter()
                .map(|delegate| {
                    json!({
                        "public_key": delegate.key.to_string(),
                        "names": delegate.names.iter().map(|n| n.as_str()).collect::<Vec<_>>(),
                        "ops": delegate.ops.iter().map(|op| op.tag()).collect::<Vec<_>>(),
                        "nbf": delegate.nbf,
                        "exp": delegate.exp,
                    })
                })
                .collect();
            let body = json!({
                "namespace": item.ns.to_string(), "seq": item.seq, "prev": id(item.prev),
                "issued": item.issued, "expires": item.expires, "delegates": delegates,
            });
            (signed.id(), signed.signer(), body)
        }
        AnySigned::Release(signed) => {
            let item = signed.record();
            let body = json!({
                "namespace": item.ns.to_string(), "name": item.name.as_str(),
                "version": item.version.as_str(), "build": item.build,
                "commit": item.commit.as_ref().map(ToString::to_string),
                "created": item.created, "retain_until": item.retain_until,
                "visibility": item.visibility.tag(),
            });
            (signed.id(), signed.signer(), body)
        }
        AnySigned::Head(signed) => {
            let item = signed.record();
            let body = json!({
                "namespace": item.ns.to_string(), "name": item.name.as_str(),
                "seq": item.seq, "prev": id(item.prev), "release": item.release.to_string(),
                "issued": item.issued, "expires": item.expires,
            });
            (signed.id(), signed.signer(), body)
        }
        AnySigned::Withdrawal(signed) => {
            let item = signed.record();
            let body = json!({
                "namespace": item.ns.to_string(), "name": item.name.as_str(),
                "release": item.release.to_string(), "issued": item.issued,
                "reason": item.reason.as_str(),
            });
            (signed.id(), signed.signer(), body)
        }
        AnySigned::Upload(signed) => (signed.id(), signed.signer(), json!({})),
    };
    body["kind"] = json!(record.kind().tag());
    body["id"] = json!(record_id.to_string());
    body["signer"] = json!(signer.to_string());
    body
}

// --- files -------------------------------------------------------------------

fn edgebox() -> PublicationName {
    PublicationName::new(DEFAULT_NAME).expect("fixed name")
}

struct Snapshot {
    authority: Signed<Authority>,
    head: Signed<Head>,
}

/// A saved `resolve` body, internally consistent. It may be stale or expired.
fn read_snapshot(path: &Path, namespace: NamespaceId) -> Result<Snapshot> {
    let [authority, head, release] = decode_resolve(&read_file(path, MAX_RESOLVE_BODY)?)
        .map_err(|_| AuthorityError::Input("resolve file is not valid"))?;
    let authority = Signed::<Authority>::open(&authority)?;
    let head = Signed::<Head>::open(&head)?;
    let release = Signed::<Release>::open(&release)?;
    if authority.record().ns != namespace || head.record().ns != namespace {
        return refuse("resolve file is for a different namespace");
    }
    if head.record().name != edgebox() {
        return refuse("resolve file is for a different name");
    }
    check_head_target(&head, &release)?;
    Ok(Snapshot { authority, head })
}

fn open_record<R: Record>(path: &Path) -> Result<Signed<R>> {
    Ok(Signed::open(&read_file(path, MAX_ENVELOPE_BYTES)?)?)
}

/// Read one public input file, bounded.
fn read_file(path: &Path, max: usize) -> Result<Vec<u8>> {
    const BAD: AuthorityError = AuthorityError::Input("input file could not be read");
    let nonblock = rustix::fs::OFlags::NONBLOCK.bits();
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(nonblock.try_into().map_err(|_| BAD)?)
        .open(path)
        .map_err(|_| BAD)?;
    if !file.metadata().map_err(|_| BAD)?.is_file() {
        return refuse("input must be a regular file");
    }
    let mut bytes = Vec::new();
    file.take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| BAD)?;
    if bytes.len() > max {
        return refuse("input file is too large");
    }
    Ok(bytes)
}

fn parent(path: &Path) -> &Path {
    match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    }
}

fn private_parent(path: &Path) -> Result<()> {
    let meta = std::fs::metadata(parent(path))
        .map_err(|_| AuthorityError::Input("key directory is missing"))?;
    if !meta.is_dir()
        || meta.mode() & 0o077 != 0
        || meta.uid() != rustix::process::geteuid().as_raw()
    {
        return refuse("key directory must be yours and mode 0700");
    }
    Ok(())
}

/// Create `path`, write it and sync it. Never replaces anything: `create_new`
/// fails if the name exists in any form, including a dangling symlink. A failed
/// write removes only the file this call created.
fn write_new(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::AlreadyExists => AuthorityError::Exists,
            _ => AuthorityError::Write,
        })?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| File::open(parent(path))?.sync_all())
        .map_err(|_| {
            let _ = std::fs::remove_file(path);
            AuthorityError::Write
        })
}
