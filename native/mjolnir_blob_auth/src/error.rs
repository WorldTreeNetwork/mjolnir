// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! Decision categories. None of them carries a token, key, name or target.

/// Why a request was refused. For audit only: every variant must look like a
/// missing object to the client.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub enum Denial {
    #[error("the blob-use profile is not adopted")]
    Unadopted,
    #[error("too many outstanding challenges")]
    ChallengeCapacity,
    #[error("no system entropy")]
    Entropy,
    #[error("clock value out of range")]
    Clock,
    #[error("authorization field refused")]
    Authorization,
    #[error("proof field refused")]
    ProofField,
    #[error("challenge unknown, expired or already used")]
    Challenge,
    #[error("challenge belongs to another transport session")]
    Session,
    #[error("holder key is not Ed25519")]
    HolderKey,
    #[error("challenge response did not verify")]
    Response,
    #[error("no configured issuer signed this token")]
    Issuer,
    #[error("token is not a blob-use grant this verifier understands")]
    Grant,
    #[error("token carries a restriction this verifier does not support")]
    UnsupportedRestriction,
    #[error("token names another service or namespace")]
    Realm,
    #[error("token is bound to another holder")]
    Holder,
    #[error("operation is not permitted")]
    Operation,
    #[error("policy epoch is stale or unavailable")]
    Epoch,
    #[error("grant expired")]
    Expired,
    #[error("manifest snapshot is unavailable or does not match")]
    Manifest,
    #[error("target or interval is outside the grant")]
    Scope,
    #[error("regrant recipient is the current holder")]
    Recipient,
    #[error("ledger refused the child grant")]
    Lineage,
    #[error("profile signature did not verify")]
    Signature,
    #[error("policy evaluation refused the token")]
    Policy,
    #[error("internal state unavailable")]
    Internal,
}

/// A verifier that cannot be configured does not start.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    #[error("{0} must be 1..=128 bytes of NFC text without NUL")]
    Name(&'static str),
    #[error("issuer public key is not a valid Ed25519 key")]
    IssuerKey,
    #[error("an issuer key or label is repeated in one namespace")]
    DuplicateIssuer,
}
