// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! Built against the library as a release would link it.
#![cfg(not(feature = "qualification"))]

use std::{cell::Cell, ops::Range};

use identikey_auth::{Challenge, Signer, SoftwareSigner, VERSION};
use identikey_capability::{encode_bearer, keypair_from_private_hex, mint_right};
use mjolnir_blob_auth::{
    Config, Denial, Host, Method, Presentation, ReadRequest, Representation, SessionBinding,
    TrustedIssuer, Verifier,
};

/// Fails the test if a denied request reaches the host.
struct Untouched(Cell<u32>);

impl Host for Untouched {
    fn live_epoch(&self, _: &str, _: &str) -> Option<u64> {
        self.0.set(self.0.get() + 1);
        Some(0)
    }
    fn manifest(&self, _: &[u8; 32]) -> Option<Vec<u8>> {
        self.0.set(self.0.get() + 1);
        None
    }
    fn select(&self, length: u64) -> Option<Range<u64>> {
        self.0.set(self.0.get() + 1);
        Some(0..length)
    }
}

#[test]
fn the_default_profile_denies_everything() {
    let issuer = keypair_from_private_hex(&"01".repeat(32)).unwrap();
    let holder = SoftwareSigner::from_ed25519_seed([2; 32]);
    let response = holder
        .respond(&Challenge {
            version: VERSION,
            audience: "mjolnir-blob-holder/door-1".into(),
            nonce: vec![3; 32],
            issued_at: 100,
            expires_at: 130,
        })
        .unwrap();
    let token = mint_right(&issuer, "object", "read").unwrap();
    let bearer = format!("Bearer {}", encode_bearer(&token));
    let proof = Presentation::encode_proof(&response, &[0; 64]);
    let presentation = Presentation::parse(&[bearer.as_bytes()], &[proof.as_bytes()]).unwrap();
    let binding = SessionBinding::new([4; 32]);
    let request = ReadRequest {
        namespace: "guild",
        method: Method::Get,
        representation: Representation::Raw,
        root: [5; 32],
        binding: &binding,
        now: 100,
    };

    let configured = Config {
        service_id: "door-1".into(),
        issuers: vec![TrustedIssuer {
            namespace: "guild".into(),
            label: "issuer-1".into(),
            public_key: issuer.public().to_bytes().try_into().unwrap(),
        }],
        ..Config::default()
    };
    for config in [Config::default(), configured] {
        let verifier = Verifier::new(config).unwrap();
        let host = Untouched(Cell::new(0));
        assert_eq!(
            verifier.issue_challenge(&binding, 100).unwrap_err(),
            Denial::Unadopted
        );
        assert_eq!(
            verifier
                .verify_read(&request, &presentation, &host)
                .unwrap_err(),
            Denial::Unadopted
        );
        assert_eq!(host.0.get(), 0);
    }
}
