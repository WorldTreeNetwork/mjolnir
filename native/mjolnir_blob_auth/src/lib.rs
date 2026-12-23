// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! Verification core for the proposed `mjolnir/blob-use/v1` profile.
//!
//! It checks a holder's proof of possession, a Biscuit from a configured
//! issuer, and the one interval a response would disclose. It opens no socket,
//! holds no private key and touches no object storage.
//!
//! The profile is not adopted. [`Adoption`] defaults to denial, and only the
//! `qualification` feature can construct anything else.
//!
//! That feature also adds the issuer side of a regrant. Without it, this crate
//! contains no code that mints.
//!
//! A [`VerifiedRead`] is not permission to send bytes. The host must still
//! check revocation and ancestry, and reserve bytes, in the shared ledger.

#![cfg_attr(
    not(feature = "qualification"),
    doc = "\n```compile_fail,E0432\nuse mjolnir_blob_auth::RegrantRequest;\n```"
)]

mod cbor;
mod challenge;
mod error;
mod grant;
mod proof;
#[cfg(any(test, feature = "qualification"))]
mod regrant;
mod scope;
mod transport;
mod verifier;

#[cfg(test)]
mod tests;

pub use challenge::{IssuedChallenge, SessionBinding};
pub use error::{ConfigError, Denial};
pub use proof::{token_identity, Method, ReadProof, Representation};
#[cfg(any(test, feature = "qualification"))]
pub use regrant::{
    ChildRegistration, ParentPresentation, Regrant, RegrantHost, RegrantProof, RegrantRequest,
};
pub use scope::{Manifest, Member, Resource, Scope};
pub use transport::Presentation;
pub use verifier::{Adoption, Config, Host, ReadRequest, TrustedIssuer, VerifiedRead, Verifier};

/// Profile string, and the domain of the token identity hash.
pub const PROFILE: &str = "mjolnir/blob-use/v1";
/// The only audience this crate serves. Share handles are a separate path.
pub const HOLDER_AUDIENCE: &str = "mjolnir-blob-holder";
/// Verification group of `bao-g16-v1`.
pub const GROUP: u64 = 16 * 1024;
/// Largest interval in one proof response.
pub const MAX_PROOF_INTERVAL: u64 = 16 * 1024 * 1024;
/// Members in a manifest, and intervals across one grant.
pub const MAX_ITEMS: usize = 128;
