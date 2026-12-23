// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! The D5 tuple a holder signs, and the token identity it names.

use std::ops::Range;

use crate::{cbor, HOLDER_AUDIENCE, PROFILE};

/// `Blake3(profile || 0x00 || token)` over the exact received bytes.
///
/// `identikey-capability-v1` section 7.1. The published 0.1.0 crate predates
/// `identikey_capability::token_identity`, so the formula is repeated here and
/// pinned to that function's output by a test vector.
pub fn token_identity(token: &[u8]) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(PROFILE.as_bytes());
    hasher.update(&[0]);
    hasher.update(token);
    *hasher.finalize().as_bytes()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Head,
}

impl Method {
    fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Representation {
    Raw,
    /// `bao-g16-v1`
    Proof,
}

impl Representation {
    fn as_str(self) -> &'static str {
        match self {
            Self::Raw => "raw",
            Self::Proof => "bao-g16-v1",
        }
    }
}

/// Everything a read proof binds. The verifier builds its own copy and never
/// accepts one from the client.
pub struct ReadProof<'a> {
    pub token_identity: [u8; 32],
    pub nonce: [u8; 32],
    pub service_id: &'a str,
    pub session_id: [u8; 32],
    pub scope_digest: [u8; 32],
    pub method: Method,
    pub representation: Representation,
    pub root: [u8; 32],
    pub length: u64,
    pub interval: Range<u64>,
    pub budget: u64,
    pub expires_at: u64,
    pub epoch: u64,
}

impl ReadProof<'_> {
    pub fn signing_bytes(&self) -> Vec<u8> {
        self.tuple(
            "read",
            self.method.as_str(),
            self.representation.as_str(),
            dcbor::CBOR::null(),
        )
    }

    /// The one D5 array. Reads and regrants differ only in these four slots.
    pub(crate) fn tuple(
        &self,
        action: &str,
        method: &str,
        representation: &str,
        recipient: dcbor::CBOR,
    ) -> Vec<u8> {
        cbor::array(vec![
            PROFILE.into(),
            "proof".into(),
            cbor::bytes(&self.token_identity),
            cbor::bytes(&self.nonce),
            HOLDER_AUDIENCE.into(),
            self.service_id.into(),
            cbor::bytes(&self.session_id),
            cbor::bytes(&self.scope_digest),
            action.into(),
            method.into(),
            representation.into(),
            cbor::bytes(&self.root),
            self.length.into(),
            self.interval.start.into(),
            self.interval.end.into(),
            self.budget.into(),
            self.expires_at.into(),
            self.epoch.into(),
            recipient,
        ])
        .to_cbor_data()
    }
}
