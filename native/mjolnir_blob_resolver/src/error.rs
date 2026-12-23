//! Errors. Messages never include response bodies or record text.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

use mjolnir_blob_publication::{EnvelopeError, VerifyError};

/// A resolve, resume or confirm call failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("publication checkpoint directory already in use")]
    Busy,
    #[error("invalid publication origin")]
    Origin,
    #[error("timeout must be positive and representable")]
    InvalidTimeout,
    #[error("redirects are not followed")]
    Redirect,
    #[error("publication was not found")]
    NotFound,
    /// Withdrawn or no longer pinned. The local pin is left in place.
    #[error("publication is gone")]
    Gone,
    #[error("unexpected HTTP status {0}")]
    Status(u16),
    #[error("HTTP transport failed")]
    Transport,
    #[error("HTTP request timed out")]
    Timeout,
    #[error("response framing is not acceptable")]
    Framing,
    #[error("response exceeds the size limit")]
    OverLimit,
    #[error(transparent)]
    Envelope(#[from] EnvelopeError),
    #[error(transparent)]
    Verify(#[from] VerifyError),
    #[error("release has no matching public artifact")]
    ArtifactMissing,
    /// A download is already pinned to another release. Resume that pin or
    /// abandon it. This call did not change either record.
    #[error("a different release is already pinned")]
    PinnedDiffers,
    #[error("saved state is corrupt")]
    Corrupt,
    #[error("no pinned release")]
    NoPin,
    #[error("saved state could not be updated")]
    Store,
}
