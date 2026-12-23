// SPDX-License-Identifier: AGPL-3.0-or-later

//! Errors. Messages contain no receipt IDs, nonces, paths or input text.

use mjolnir_blob_publication::{EnvelopeError, VerifyError};

/// A well-formed request that is not acceptable. Nothing was published.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Refusal {
    #[error("not an acceptable envelope: {0}")]
    Envelope(#[from] EnvelopeError),
    #[error(transparent)]
    Verify(#[from] VerifyError),
    #[error("an upload intent is not a publication record")]
    NotARecord,
    #[error("the namespace has no authority")]
    NoAuthority,
    #[error("the release is not committed under this name")]
    UnknownRelease,
    #[error("the release is withdrawn")]
    Withdrawn,
    #[error("the release is no longer pinned")]
    NotLive,
    #[error("`retain_until` has already passed")]
    RetentionElapsed,
    #[error("restricted publication is disabled")]
    Restricted,
    #[error("no receipt or live release under this name covers an artifact")]
    NoReceipt,
    #[error("an artifact differs from the uploaded object")]
    EvidenceMismatch,
    #[error("the upload intent was already used")]
    IntentUsed,
    #[error("the receipt lifetime is not acceptable")]
    ReceiptLifetime,
    #[error("the upload was not admitted, or was admitted for another intent")]
    NotAdmitted,
    #[error("the object is too large to account for")]
    TooLarge,
    #[error("namespace byte quota exceeded")]
    ByteQuota,
    #[error("too many live releases under this name")]
    ReleaseQuota,
    #[error("too many names in this namespace")]
    NameQuota,
}

/// Why the catalog is not taking requests.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Unready {
    #[error("the journal has not been reconciled since start")]
    Starting,
    /// Mutations only. Reads still return the last confirmed state.
    #[error("a commit marker has an unknown outcome")]
    Uncertain,
    #[error("the journal is ahead of local state")]
    Stale,
    #[error("another writer has taken over")]
    Fenced,
    #[error("quarantined: {0}")]
    Quarantined(Quarantine),
}

/// The journal contradicts itself or the local checkpoint. An operator must act:
/// the catalog never picks a side.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Quarantine {
    #[error("unexpected key in the journal")]
    ForeignKey,
    #[error("commit {0} is missing")]
    Gap(u64),
    #[error("the journal ends at {found}, before the local checkpoint {local}")]
    Rollback { local: u64, found: u64 },
    #[error("commit {0} differs from the local checkpoint")]
    Diverged(u64),
    #[error("commit {0} is not a valid marker for its position")]
    BadMarker(u64),
    #[error("the envelope of commit {0} is missing")]
    MissingEnvelope(u64),
    #[error("the envelope of commit {0} does not match its marker")]
    BadEnvelope(u64),
    #[error("commit {index} was never acceptable: {refusal}")]
    InvalidHistory { index: u64, refusal: Refusal },
    #[error("commit {0} repeats an earlier record")]
    Repeated(u64),
    #[error("the store reports conflicting content for one key")]
    ConflictingContent,
}

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error(transparent)]
    Refused(#[from] Refusal),
    #[error("catalog not ready: {0}")]
    Unready(#[from] Unready),
    /// Nothing was published. An identical retry is safe.
    #[error("the journal store is unavailable")]
    StoreUnavailable,
    /// The record may or may not be published. An identical retry finds out.
    #[error("the outcome of the commit is unknown")]
    OutcomeUnknown,
    #[error("the clock is behind recorded history")]
    ClockBehind,
    #[error("another process holds this catalog")]
    Locked,
    #[error("invalid configuration: {0}")]
    Config(&'static str),
    #[error("catalog schema version {0} is not supported")]
    UnsupportedSchema(i32),
    #[error("the catalog belongs to another namespace")]
    WrongNamespace,
    #[error("local catalog state is inconsistent: {0}")]
    Corrupt(&'static str),
    #[error("catalog database failed")]
    Database(#[from] rusqlite::Error),
    #[error("catalog file access failed")]
    Io(#[from] std::io::Error),
}

impl From<Quarantine> for Error {
    fn from(reason: Quarantine) -> Self {
        Self::Unready(Unready::Quarantined(reason))
    }
}

impl From<VerifyError> for Error {
    fn from(error: VerifyError) -> Self {
        Self::Refused(error.into())
    }
}

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ReadError {
    /// `404`.
    #[error("no such publication")]
    NotFound,
    /// `410`.
    #[error("the release is withdrawn")]
    Withdrawn,
    /// `410`.
    #[error("the release is no longer retained")]
    Ended,
    /// `503`. The head expired or its signer lost the right to sign it.
    #[error("the current head is not valid now: {0}")]
    NotCurrent(VerifyError),
    /// `503`.
    #[error(transparent)]
    Unavailable(Error),
}

impl<E: Into<Error>> From<E> for ReadError {
    fn from(error: E) -> Self {
        Self::Unavailable(error.into())
    }
}
