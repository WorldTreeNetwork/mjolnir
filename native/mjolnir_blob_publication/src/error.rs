//! Error types. Messages never echo untrusted input.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

use identikey_auth::AuthError;

use crate::record::{Kind, Operation};
use crate::value::RecordId;

/// A field value outside its v1 rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("invalid {field}: {rule}")]
pub struct InvalidValue {
    pub field: &'static str,
    pub rule: &'static str,
}

impl InvalidValue {
    pub(crate) const fn new(field: &'static str, rule: &'static str) -> Self {
        Self { field, rule }
    }
}

/// The bytes are not an acceptable signed envelope.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum EnvelopeError {
    #[error("record or envelope exceeds the size limit")]
    TooLarge,
    #[error("CBOR ends early")]
    Truncated,
    #[error("trailing bytes after the CBOR item")]
    TrailingBytes,
    #[error("CBOR nests too deeply")]
    TooDeep,
    #[error("CBOR item type is not used by these records")]
    UnsupportedItem,
    #[error("integer or length is not in shortest form")]
    NonMinimalInteger,
    #[error("map keys are out of canonical order")]
    MisorderedKey,
    #[error("duplicate map key")]
    DuplicateKey,
    #[error("text is not valid UTF-8 in NFC")]
    InvalidText,
    #[error("malformed CBOR")]
    Malformed,
    #[error("text form must be `b64:` followed by standard padded base64")]
    TextForm,
    #[error("missing field `{0}`")]
    MissingField(&'static str),
    #[error("unknown field")]
    UnknownField,
    #[error("field `{0}` has the wrong type")]
    WrongType(&'static str),
    #[error("unsupported record version")]
    UnsupportedVersion,
    #[error("unknown record kind")]
    UnknownKind,
    #[error("expected a {} record", .0.tag())]
    KindMismatch(Kind),
    #[error("unsupported signature algorithm")]
    UnsupportedAlgorithm,
    #[error(transparent)]
    Value(#[from] InvalidValue),
    #[error("signature verification failed")]
    BadSignature,
    #[error("authority is not signed by the namespace owner key")]
    NotOwner,
}

/// A record could not be signed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SignError {
    #[error(transparent)]
    Value(#[from] InvalidValue),
    #[error("signer is not an Ed25519 key")]
    UnsupportedAlgorithm,
    #[error("signer: {0}")]
    Signer(AuthError),
    /// The finished envelope did not pass the checks a verifier would run.
    #[error("signed output rejected: {0}")]
    Rejected(EnvelopeError),
}

/// A correctly signed record is not acceptable here and now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum VerifyError {
    #[error("record belongs to another namespace")]
    NamespaceMismatch,
    #[error("record belongs to another publication name")]
    NameMismatch,
    #[error("signer is not the owner or a current delegate")]
    NotDelegated,
    #[error("delegate has no `{}` right", .0.tag())]
    OperationNotGranted(Operation),
    #[error("delegate is not allowed this publication name")]
    NameNotGranted,
    #[error("delegate entry is not valid yet")]
    DelegateNotYetValid,
    #[error("delegate entry has expired")]
    DelegateExpired,
    #[error("authority has expired")]
    AuthorityExpired,
    #[error("record has expired")]
    Expired,
    #[error("record is dated in the future")]
    IssuedInFuture,
    #[error("record lifetime exceeds the configured maximum")]
    LifetimeTooLong,
    #[error("retention exceeds the configured maximum")]
    RetentionTooLong,
    #[error("head outlives the authority")]
    OutlivesAuthority,
    #[error("head outlives the delegate entry that signed it")]
    OutlivesDelegate,
    #[error("upload intent names another audience")]
    AudienceMismatch,
    #[error("upload intent names another root")]
    RootMismatch,
    #[error("upload intent names another length")]
    LengthMismatch,
    #[error("sequence must follow {current_seq}")]
    SequenceConflict {
        current_seq: u64,
        current_id: RecordId,
    },
    #[error("first record must have sequence 1")]
    NotFirst,
    #[error("predecessor is not the current record")]
    WrongPredecessor,
    #[error("record is committed with a different signature")]
    ReplacementSignature,
    #[error("sequence space is exhausted")]
    SequenceExhausted,
    #[error("rollback: sequence {received} is below the accepted {accepted}")]
    Rollback { accepted: u64, received: u64 },
    #[error("conflict: a different record was accepted at this point in the sequence")]
    Conflict,
    #[error("sequence {received} is below the required minimum {minimum}")]
    BelowMinimum { minimum: u64, received: u64 },
    #[error("release ID does not match")]
    ReleaseMismatch,
    #[error("release is not public")]
    NotPublic,
}
