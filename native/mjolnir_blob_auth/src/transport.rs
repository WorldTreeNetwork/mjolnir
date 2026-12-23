// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! D4 credential fields. The caller passes raw header values, not a request.

use base64::{engine::general_purpose::STANDARD, Engine};
use identikey_auth::Response;
use identikey_capability::{decode_bearer, encode_bearer};

use crate::{cbor, Denial};

pub(crate) const MAX_AUTHORIZATION: usize = 8192;
const MAX_PROOF: usize = 32 * 1024;

/// One decoded holder credential. Nothing in it has been verified.
pub struct Presentation {
    pub(crate) token: Vec<u8>,
    pub(crate) response: Response,
    pub(crate) signature: [u8; 64],
}

impl Presentation {
    /// Pass every value of `Authorization` and of `Mjolnir-Blob-Proof`.
    /// A missing or repeated field is refused. Never pass a cookie or a query
    /// parameter here.
    pub fn parse(authorization: &[&[u8]], proof: &[&[u8]]) -> Result<Self, Denial> {
        let token = bearer(authorization).ok_or(Denial::Authorization)?;
        let (response, signature) = holder_proof(proof).ok_or(Denial::ProofField)?;
        Ok(Self {
            token,
            response,
            signature,
        })
    }

    /// Encode a proof field for a client: `[Response bytes, signature]`.
    pub fn encode_proof(response: &Response, signature: &[u8; 64]) -> String {
        STANDARD.encode(
            cbor::array(vec![
                cbor::bytes(&response.to_bytes()),
                cbor::bytes(signature),
            ])
            .to_cbor_data(),
        )
    }
}

fn single<'a>(fields: &[&'a [u8]], limit: usize) -> Option<&'a str> {
    let [field] = fields else { return None };
    if field.len() > limit || !field.is_ascii() {
        return None;
    }
    std::str::from_utf8(field).ok()
}

fn bearer(fields: &[&[u8]]) -> Option<Vec<u8>> {
    let (scheme, credential) = single(fields, MAX_AUTHORIZATION)?.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") || !credential.starts_with("biscuit:") {
        return None;
    }
    let token = decode_bearer(credential).ok()?;
    // The helper trims whitespace. The round trip refuses what it forgave.
    (!token.is_empty() && encode_bearer(&token) == credential).then_some(token)
}

fn holder_proof(fields: &[&[u8]]) -> Option<(Response, [u8; 64])> {
    let field = single(fields, MAX_PROOF)?;
    let data = STANDARD.decode(field).ok()?;
    if STANDARD.encode(&data) != field {
        return None;
    }
    let [response, signature]: [_; 2] = cbor::as_array(cbor::decode(&data)?)?.try_into().ok()?;
    let response_bytes = cbor::as_bytes(response)?;
    let signature = cbor::as_bytes(signature)?.try_into().ok()?;
    if !cbor::bounded(&response_bytes) {
        return None;
    }
    let response = Response::from_bytes(&response_bytes).ok()?;
    // `from_bytes` ignores unknown map fields. The wire form is closed.
    (response.to_bytes() == response_bytes).then_some((response, signature))
}
