//! Signed records for managed Mjolnir blob publications.
//!
//! Five record kinds, each a canonical dCBOR map signed with Ed25519 through
//! `identikey-auth`: [`Authority`], [`Release`], [`Head`], [`Withdrawal`] and
//! [`UploadIntent`]. The service and the CLI share this crate, so both accept
//! the same bytes and refuse the same bytes.
//!
//! There are two levels of trust, and the types keep them apart:
//!
//! 1. [`Signed<R>`] means the bytes are canonical, every field is valid and the
//!    signature matches the key **in the envelope**. Anyone can make one.
//! 2. [`Verifier`] and [`CurrentAuthority`] decide whether that key may do what
//!    the record says, in this namespace, for this name, at this time.
//!
//! Nothing here opens a socket, reads a clock, stores state or loads a key.
//! Callers pass `now` as epoch seconds.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

mod cbor;
mod envelope;
mod error;
mod record;
mod value;
mod verify;

pub use envelope::{AnySigned, Signed, CONTEXT, MAX_ENVELOPE_BYTES, MAX_RECORD_BYTES};
pub use error::{EnvelopeError, InvalidValue, SignError, VerifyError};
pub use identikey_auth::{Signer, SoftwareSigner};
pub use record::{
    Artifact, Authority, Delegate, Encryption, Head, Kind, Operation, Record, Release, Sequenced,
    UploadIntent, Visibility, Withdrawal, MAX_ARTIFACTS, MAX_DELEGATES, MAX_DELEGATE_NAMES,
    MAX_ENCRYPTION_PARAMS, VERSION,
};
pub use value::{
    Audience, BlobRoot, EncryptionScheme, FileName, MediaType, NamespaceId, Nonce, PublicKey,
    PublicationName, Reason, RecordId, ReleaseVersion, Role, Sha256Digest, SourceCommit,
};
pub use verify::{
    check_advance, check_head_target, check_pinned_release, check_remembered,
    check_withdrawal_target, Advance, Checkpoint, CurrentAuthority, Freshness, Permit, Policy,
    ResolveRequest, Resolved, SignerRole, UploadRequest, Verifier,
};

/// Compiles and runs the README example.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
