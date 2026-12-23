//! The five record kinds: fields, field rules and canonical bytes.
//!
//! Rules here need no context. Time, authority and sequence checks that depend
//! on other records or on the clock are in `verify`.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::BTreeSet;

use dcbor::CBOR;

use crate::cbor::{array, as_bytes32, as_text, bytes, map, Fields};
use crate::error::{EnvelopeError, InvalidValue, VerifyError};
use crate::value::{
    Audience, BlobRoot, EncryptionScheme, FileName, MediaType, NamespaceId, Nonce, PublicKey,
    PublicationName, Reason, RecordId, ReleaseVersion, Role, Sha256Digest, SourceCommit,
};
use crate::Signed;

/// Record format version, the `v` field.
pub const VERSION: u64 = 1;
/// Artifacts in one release. The minimum is 1.
pub const MAX_ARTIFACTS: usize = 16;
/// Delegates in one authority.
pub const MAX_DELEGATES: usize = 16;
/// Exact publication names in one delegate entry. The minimum is 1.
pub const MAX_DELEGATE_NAMES: usize = 16;
/// Bytes of opaque encryption parameters per artifact.
pub const MAX_ENCRYPTION_PARAMS: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Authority,
    Release,
    Head,
    Withdrawal,
    /// An intent, not a publication. Never store it on B2 or serve it.
    Upload,
}

impl Kind {
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Authority => "authority",
            Self::Release => "release",
            Self::Head => "head",
            Self::Withdrawal => "withdrawal",
            Self::Upload => "upload",
        }
    }

    pub(crate) fn from_tag(tag: &str) -> Option<Self> {
        [
            Self::Authority,
            Self::Release,
            Self::Head,
            Self::Withdrawal,
            Self::Upload,
        ]
        .into_iter()
        .find(|kind| kind.tag() == tag)
    }
}

/// A right an owner can delegate. Signing authority records is not one.
///
/// Declared in the byte order of the tags, so a `BTreeSet` iterates in wire
/// order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Operation {
    Head,
    Release,
    Upload,
    Withdraw,
}

impl Operation {
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Head => "head",
            Self::Release => "release",
            Self::Upload => "upload",
            Self::Withdraw => "withdraw",
        }
    }

    fn from_tag(tag: &str) -> Option<Self> {
        [Self::Head, Self::Release, Self::Upload, Self::Withdraw]
            .into_iter()
            .find(|op| op.tag() == tag)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Visibility {
    Public,
    Restricted,
}

impl Visibility {
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Restricted => "restricted",
        }
    }
}

mod sealed {
    use super::*;

    pub trait Codec: Sized {
        fn body(&self) -> Vec<(&'static str, CBOR)>;
        fn from_fields(fields: &mut Fields) -> Result<Self, EnvelopeError>;
        fn check(&self) -> Result<(), InvalidValue>;
        /// Rules that tie the signer to the record without outside context.
        fn check_signer(&self, _signer: &PublicKey) -> Result<(), EnvelopeError> {
            Ok(())
        }
    }
}
pub(crate) use sealed::Codec;

/// One of the five record kinds. Sealed.
pub trait Record: Codec + Clone + std::fmt::Debug + PartialEq + Eq {
    const KIND: Kind;

    /// Check every context-free field rule. Signing and opening both do this.
    fn validate(&self) -> Result<(), InvalidValue> {
        self.check()
    }
}

/// Records that form a numbered chain: [`Authority`] and [`Head`].
pub trait Sequenced: Record {
    fn seq(&self) -> u64;
    fn prev(&self) -> Option<RecordId>;
    /// Error unless both records number the same chain.
    fn same_chain(&self, other: &Self) -> Result<(), VerifyError>;
}

/// Canonical `record_bytes`.
pub(crate) fn encode<R: Record>(record: &R) -> Vec<u8> {
    let mut entries = record.body();
    entries.push(("v", VERSION.into()));
    entries.push(("kind", R::KIND.tag().into()));
    map(entries).to_cbor_data()
}

/// Read the version and kind of a decoded record.
pub(crate) fn header(value: CBOR) -> Result<(Kind, Fields), EnvelopeError> {
    let mut fields = Fields::new(value, "rec")?;
    if fields.uint("v")? != VERSION {
        return Err(EnvelopeError::UnsupportedVersion);
    }
    let kind = Kind::from_tag(&fields.text("kind")?).ok_or(EnvelopeError::UnknownKind)?;
    Ok((kind, fields))
}

pub(crate) fn from_fields<R: Record>(mut fields: Fields) -> Result<R, EnvelopeError> {
    let record = R::from_fields(&mut fields)?;
    fields.finish()?;
    record.validate()?;
    Ok(record)
}

fn ensure(ok: bool, field: &'static str, rule: &'static str) -> Result<(), InvalidValue> {
    if ok {
        Ok(())
    } else {
        Err(InvalidValue::new(field, rule))
    }
}

fn check_link(seq: u64, prev: Option<RecordId>) -> Result<(), InvalidValue> {
    ensure(seq >= 1, "seq", "starts at 1")?;
    ensure(
        (seq == 1) == prev.is_none(),
        "prev",
        "must be absent at sequence 1 and present after it",
    )
}

fn check_window(issued: u64, expires: u64) -> Result<(), InvalidValue> {
    ensure(issued < expires, "expires", "must be after `issued`")
}

fn push_id(entries: &mut Vec<(&'static str, CBOR)>, key: &'static str, id: Option<RecordId>) {
    if let Some(id) = id {
        entries.push((key, bytes(id.as_bytes())));
    }
}

fn take_id(fields: &mut Fields, key: &'static str) -> Result<Option<RecordId>, EnvelopeError> {
    fields
        .take_opt(key)
        .map(|value| as_bytes32(value, key).map(RecordId::from_bytes))
        .transpose()
}

fn take_ns(fields: &mut Fields) -> Result<NamespaceId, EnvelopeError> {
    fields.bytes32("ns").map(NamespaceId::from_bytes)
}

fn take_name(fields: &mut Fields) -> Result<PublicationName, EnvelopeError> {
    Ok(PublicationName::new(fields.text("name")?)?)
}

/// Decode a wire array that represents a set: strictly ascending, no repeats.
fn ascending<T: Ord>(
    items: Vec<CBOR>,
    field: &'static str,
    parse: impl Fn(String) -> Result<T, InvalidValue>,
) -> Result<BTreeSet<T>, EnvelopeError> {
    let mut set = BTreeSet::new();
    for item in items {
        let item = parse(as_text(item, field)?)?;
        if set.last().is_some_and(|last| *last >= item) {
            return Err(InvalidValue::new(field, "must be ascending without repeats").into());
        }
        set.insert(item);
    }
    Ok(set)
}

// --- authority ---------------------------------------------------------------

/// The owner's complete list of who may act in the namespace.
///
/// Each authority replaces the previous one. A delegate is removed by leaving it
/// out of the next record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Authority {
    pub ns: NamespaceId,
    pub seq: u64,
    pub prev: Option<RecordId>,
    pub issued: u64,
    pub expires: u64,
    /// May be empty: then only the owner key can sign.
    pub delegates: Vec<Delegate>,
}

/// Every operation applies to every name in the entry. A key that needs
/// different rights for different names needs to be two keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delegate {
    pub key: PublicKey,
    pub names: BTreeSet<PublicationName>,
    pub ops: BTreeSet<Operation>,
    /// Valid from this second.
    pub nbf: u64,
    /// Invalid from this second.
    pub exp: u64,
}

impl Delegate {
    fn to_cbor(&self) -> CBOR {
        map([
            ("key", bytes(self.key.as_bytes())),
            (
                "names",
                array(self.names.iter().map(|n| n.as_str().into()).collect()),
            ),
            (
                "ops",
                array(self.ops.iter().map(|op| op.tag().into()).collect()),
            ),
            ("nbf", self.nbf.into()),
            ("exp", self.exp.into()),
        ])
    }

    fn from_cbor(value: CBOR) -> Result<Self, EnvelopeError> {
        let mut fields = Fields::new(value, "delegates")?;
        let delegate = Self {
            key: PublicKey::from_bytes(fields.bytes32("key")?),
            names: ascending(fields.array("names")?, "names", PublicationName::new)?,
            ops: ascending(fields.array("ops")?, "ops", |tag| {
                Operation::from_tag(&tag).ok_or(InvalidValue::new("ops", "unknown operation"))
            })?,
            nbf: fields.uint("nbf")?,
            exp: fields.uint("exp")?,
        };
        fields.finish()?;
        Ok(delegate)
    }
}

impl Codec for Authority {
    fn body(&self) -> Vec<(&'static str, CBOR)> {
        let mut entries = vec![
            ("ns", bytes(self.ns.as_bytes())),
            ("seq", self.seq.into()),
            ("issued", self.issued.into()),
            ("expires", self.expires.into()),
            (
                "delegates",
                array(self.delegates.iter().map(Delegate::to_cbor).collect()),
            ),
        ];
        push_id(&mut entries, "prev", self.prev);
        entries
    }

    fn from_fields(fields: &mut Fields) -> Result<Self, EnvelopeError> {
        Ok(Self {
            ns: take_ns(fields)?,
            seq: fields.uint("seq")?,
            prev: take_id(fields, "prev")?,
            issued: fields.uint("issued")?,
            expires: fields.uint("expires")?,
            delegates: fields
                .array("delegates")?
                .into_iter()
                .map(Delegate::from_cbor)
                .collect::<Result<_, _>>()?,
        })
    }

    fn check(&self) -> Result<(), InvalidValue> {
        check_link(self.seq, self.prev)?;
        check_window(self.issued, self.expires)?;
        ensure(
            self.delegates.len() <= MAX_DELEGATES,
            "delegates",
            "at most 16",
        )?;
        let mut keys = BTreeSet::new();
        for delegate in &self.delegates {
            ensure(
                (1..=MAX_DELEGATE_NAMES).contains(&delegate.names.len()),
                "names",
                "1 to 16 per delegate",
            )?;
            ensure(!delegate.ops.is_empty(), "ops", "at least one per delegate")?;
            ensure(delegate.nbf < delegate.exp, "exp", "must be after `nbf`")?;
            ensure(
                keys.insert(delegate.key),
                "delegates",
                "one entry per delegate key",
            )?;
            ensure(
                delegate.key.namespace() != self.ns,
                "delegates",
                "must not list the owner key",
            )?;
        }
        Ok(())
    }

    fn check_signer(&self, signer: &PublicKey) -> Result<(), EnvelopeError> {
        if signer.namespace() == self.ns {
            Ok(())
        } else {
            Err(EnvelopeError::NotOwner)
        }
    }
}

impl Record for Authority {
    const KIND: Kind = Kind::Authority;
}

impl Sequenced for Authority {
    fn seq(&self) -> u64 {
        self.seq
    }

    fn prev(&self) -> Option<RecordId> {
        self.prev
    }

    fn same_chain(&self, other: &Self) -> Result<(), VerifyError> {
        same_ns(self.ns, other.ns)
    }
}

impl Authority {
    /// The first authority of a namespace. The owner key fixes the namespace.
    pub fn first(owner: &PublicKey, issued: u64, expires: u64, delegates: Vec<Delegate>) -> Self {
        Self {
            ns: owner.namespace(),
            seq: 1,
            prev: None,
            issued,
            expires,
            delegates,
        }
    }

    /// The authority after `current`. `delegates` is the complete new list.
    pub fn following(
        current: &Signed<Self>,
        issued: u64,
        expires: u64,
        delegates: Vec<Delegate>,
    ) -> Result<Self, VerifyError> {
        Ok(Self {
            ns: current.record().ns,
            seq: next_seq(current.record().seq)?,
            prev: Some(current.id()),
            issued,
            expires,
            delegates,
        })
    }
}

// --- release -----------------------------------------------------------------

/// An immutable set of objects published under a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub ns: NamespaceId,
    pub name: PublicationName,
    pub version: ReleaseVersion,
    pub build: u64,
    pub created: u64,
    pub commit: Option<SourceCommit>,
    pub visibility: Visibility,
    pub retain_until: u64,
    pub artifacts: Vec<Artifact>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    pub role: Role,
    pub root: BlobRoot,
    pub length: u64,
    pub sha256: Sha256Digest,
    pub media: MediaType,
    pub filename: FileName,
    /// Required on every artifact of a restricted release.
    pub encryption: Option<Encryption>,
}

/// The publisher's claim about how an object was encrypted. It is not evidence
/// that the bytes are ciphertext.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Encryption {
    pub scheme: EncryptionScheme,
    /// Opaque parameters for the scheme. Never put a key here.
    pub params: Option<Vec<u8>>,
}

impl Encryption {
    fn to_cbor(&self) -> CBOR {
        let mut entries = vec![("scheme", self.scheme.as_str().into())];
        if let Some(params) = &self.params {
            entries.push(("params", bytes(params)));
        }
        map(entries)
    }

    fn from_cbor(value: CBOR) -> Result<Self, EnvelopeError> {
        let mut fields = Fields::new(value, "encryption")?;
        let encryption = Self {
            scheme: EncryptionScheme::new(fields.text("scheme")?)?,
            params: fields
                .take_opt("params")
                .map(|value| crate::cbor::as_bytes(value, "params"))
                .transpose()?,
        };
        fields.finish()?;
        Ok(encryption)
    }
}

impl Artifact {
    fn to_cbor(&self) -> CBOR {
        let mut entries = vec![
            ("role", self.role.as_str().into()),
            ("root", bytes(self.root.as_bytes())),
            ("length", self.length.into()),
            ("sha256", bytes(self.sha256.as_bytes())),
            ("media", self.media.as_str().into()),
            ("filename", self.filename.as_str().into()),
        ];
        if let Some(encryption) = &self.encryption {
            entries.push(("encryption", encryption.to_cbor()));
        }
        map(entries)
    }

    fn from_cbor(value: CBOR) -> Result<Self, EnvelopeError> {
        let mut fields = Fields::new(value, "artifacts")?;
        let artifact = Self {
            role: Role::new(fields.text("role")?)?,
            root: BlobRoot::from_bytes(fields.bytes32("root")?),
            length: fields.uint("length")?,
            sha256: Sha256Digest::from_bytes(fields.bytes32("sha256")?),
            media: MediaType::new(fields.text("media")?)?,
            filename: FileName::new(fields.text("filename")?)?,
            encryption: fields
                .take_opt("encryption")
                .map(Encryption::from_cbor)
                .transpose()?,
        };
        fields.finish()?;
        Ok(artifact)
    }
}

impl Codec for Release {
    fn body(&self) -> Vec<(&'static str, CBOR)> {
        let mut entries = vec![
            ("ns", bytes(self.ns.as_bytes())),
            ("name", self.name.as_str().into()),
            ("version", self.version.as_str().into()),
            ("build", self.build.into()),
            ("created", self.created.into()),
            ("visibility", self.visibility.tag().into()),
            ("retain_until", self.retain_until.into()),
            (
                "artifacts",
                array(self.artifacts.iter().map(Artifact::to_cbor).collect()),
            ),
        ];
        if let Some(commit) = &self.commit {
            entries.push(("commit", bytes(commit.as_bytes())));
        }
        entries
    }

    fn from_fields(fields: &mut Fields) -> Result<Self, EnvelopeError> {
        Ok(Self {
            ns: take_ns(fields)?,
            name: take_name(fields)?,
            version: ReleaseVersion::new(fields.text("version")?)?,
            build: fields.uint("build")?,
            created: fields.uint("created")?,
            commit: match fields.take_opt("commit") {
                Some(value) => Some(SourceCommit::from_bytes(crate::cbor::as_bytes(
                    value, "commit",
                )?)?),
                None => None,
            },
            visibility: match fields.text("visibility")?.as_str() {
                "public" => Visibility::Public,
                "restricted" => Visibility::Restricted,
                _ => {
                    return Err(
                        InvalidValue::new("visibility", "must be public or restricted").into(),
                    )
                }
            },
            retain_until: fields.uint("retain_until")?,
            artifacts: fields
                .array("artifacts")?
                .into_iter()
                .map(Artifact::from_cbor)
                .collect::<Result<_, _>>()?,
        })
    }

    fn check(&self) -> Result<(), InvalidValue> {
        ensure(
            self.retain_until >= self.created,
            "retain_until",
            "must not be before `created`",
        )?;
        ensure(
            (1..=MAX_ARTIFACTS).contains(&self.artifacts.len()),
            "artifacts",
            "1 to 16",
        )?;
        for (i, artifact) in self.artifacts.iter().enumerate() {
            for earlier in &self.artifacts[..i] {
                ensure(earlier.role != artifact.role, "role", "must be unique")?;
                ensure(
                    earlier.filename != artifact.filename,
                    "filename",
                    "must be unique",
                )?;
                ensure(
                    earlier.root != artifact.root
                        || (earlier.length, earlier.sha256) == (artifact.length, artifact.sha256),
                    "artifacts",
                    "one root cannot have two lengths or SHA-256 values",
                )?;
            }
            match &artifact.encryption {
                Some(encryption) => ensure(
                    encryption
                        .params
                        .as_ref()
                        .is_none_or(|p| (1..=MAX_ENCRYPTION_PARAMS).contains(&p.len())),
                    "encryption",
                    "params must be 1 to 1024 bytes when present",
                )?,
                None => ensure(
                    self.visibility == Visibility::Public,
                    "encryption",
                    "required on every artifact of a restricted release",
                )?,
            }
        }
        Ok(())
    }
}

impl Record for Release {
    const KIND: Kind = Kind::Release;
}

impl Release {
    pub fn artifact(&self, role: &Role) -> Option<&Artifact> {
        self.artifacts.iter().find(|a| a.role == *role)
    }
}

// --- head --------------------------------------------------------------------

/// What a name points at now. Rollback and renewal are both a new head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    pub ns: NamespaceId,
    pub name: PublicationName,
    pub seq: u64,
    pub prev: Option<RecordId>,
    pub release: RecordId,
    pub issued: u64,
    pub expires: u64,
}

impl Codec for Head {
    fn body(&self) -> Vec<(&'static str, CBOR)> {
        let mut entries = vec![
            ("ns", bytes(self.ns.as_bytes())),
            ("name", self.name.as_str().into()),
            ("seq", self.seq.into()),
            ("release", bytes(self.release.as_bytes())),
            ("issued", self.issued.into()),
            ("expires", self.expires.into()),
        ];
        push_id(&mut entries, "prev", self.prev);
        entries
    }

    fn from_fields(fields: &mut Fields) -> Result<Self, EnvelopeError> {
        Ok(Self {
            ns: take_ns(fields)?,
            name: take_name(fields)?,
            seq: fields.uint("seq")?,
            prev: take_id(fields, "prev")?,
            release: RecordId::from_bytes(fields.bytes32("release")?),
            issued: fields.uint("issued")?,
            expires: fields.uint("expires")?,
        })
    }

    fn check(&self) -> Result<(), InvalidValue> {
        check_link(self.seq, self.prev)?;
        check_window(self.issued, self.expires)
    }
}

impl Record for Head {
    const KIND: Kind = Kind::Head;
}

impl Sequenced for Head {
    fn seq(&self) -> u64 {
        self.seq
    }

    fn prev(&self) -> Option<RecordId> {
        self.prev
    }

    fn same_chain(&self, other: &Self) -> Result<(), VerifyError> {
        same_ns(self.ns, other.ns)?;
        same_name(&self.name, &other.name)
    }
}

impl Head {
    /// The first head of a name.
    pub fn first(release: &Signed<Release>, issued: u64, expires: u64) -> Self {
        Self {
            ns: release.record().ns,
            name: release.record().name.clone(),
            seq: 1,
            prev: None,
            release: release.id(),
            issued,
            expires,
        }
    }

    /// The head after `current`, for an update, a renewal or a rollback.
    pub fn following(
        current: &Signed<Self>,
        release: &Signed<Release>,
        issued: u64,
        expires: u64,
    ) -> Result<Self, VerifyError> {
        same_ns(current.record().ns, release.record().ns)?;
        same_name(&current.record().name, &release.record().name)?;
        Ok(Self {
            seq: next_seq(current.record().seq)?,
            prev: Some(current.id()),
            ..Self::first(release, issued, expires)
        })
    }
}

// --- withdrawal --------------------------------------------------------------

/// Permanent refusal of one release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Withdrawal {
    pub ns: NamespaceId,
    pub name: PublicationName,
    pub release: RecordId,
    pub issued: u64,
    /// Public.
    pub reason: Reason,
}

impl Codec for Withdrawal {
    fn body(&self) -> Vec<(&'static str, CBOR)> {
        vec![
            ("ns", bytes(self.ns.as_bytes())),
            ("name", self.name.as_str().into()),
            ("release", bytes(self.release.as_bytes())),
            ("issued", self.issued.into()),
            ("reason", self.reason.as_str().into()),
        ]
    }

    fn from_fields(fields: &mut Fields) -> Result<Self, EnvelopeError> {
        Ok(Self {
            ns: take_ns(fields)?,
            name: take_name(fields)?,
            release: RecordId::from_bytes(fields.bytes32("release")?),
            issued: fields.uint("issued")?,
            reason: Reason::new(fields.text("reason")?)?,
        })
    }

    fn check(&self) -> Result<(), InvalidValue> {
        Ok(())
    }
}

impl Record for Withdrawal {
    const KIND: Kind = Kind::Withdrawal;
}

// --- upload ------------------------------------------------------------------

/// Permission to upload one object, once, to one service, for one name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadIntent {
    pub ns: NamespaceId,
    pub name: PublicationName,
    pub aud: Audience,
    pub nonce: Nonce,
    pub root: BlobRoot,
    pub length: u64,
    pub expires: u64,
}

impl Codec for UploadIntent {
    fn body(&self) -> Vec<(&'static str, CBOR)> {
        vec![
            ("ns", bytes(self.ns.as_bytes())),
            ("name", self.name.as_str().into()),
            ("aud", self.aud.as_str().into()),
            ("nonce", bytes(self.nonce.as_bytes())),
            ("root", bytes(self.root.as_bytes())),
            ("length", self.length.into()),
            ("expires", self.expires.into()),
        ]
    }

    fn from_fields(fields: &mut Fields) -> Result<Self, EnvelopeError> {
        Ok(Self {
            ns: take_ns(fields)?,
            name: take_name(fields)?,
            aud: Audience::new(fields.text("aud")?)?,
            nonce: Nonce::from_bytes(fields.bytes32("nonce")?),
            root: BlobRoot::from_bytes(fields.bytes32("root")?),
            length: fields.uint("length")?,
            expires: fields.uint("expires")?,
        })
    }

    fn check(&self) -> Result<(), InvalidValue> {
        Ok(())
    }
}

impl Record for UploadIntent {
    const KIND: Kind = Kind::Upload;
}

// --- shared ------------------------------------------------------------------

pub(crate) fn same_ns(a: NamespaceId, b: NamespaceId) -> Result<(), VerifyError> {
    if a == b {
        Ok(())
    } else {
        Err(VerifyError::NamespaceMismatch)
    }
}

pub(crate) fn same_name(a: &PublicationName, b: &PublicationName) -> Result<(), VerifyError> {
    if a == b {
        Ok(())
    } else {
        Err(VerifyError::NameMismatch)
    }
}

fn next_seq(seq: u64) -> Result<u64, VerifyError> {
    seq.checked_add(1).ok_or(VerifyError::SequenceExhausted)
}
