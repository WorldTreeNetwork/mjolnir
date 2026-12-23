// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! Fixed throwaway keys, nonces and clock. Nothing here is a real credential.

// Interval lists of one range are the subject under test.
#![allow(clippy::single_range_in_vec_init)]

use std::{cell::RefCell, ops::Range};

use biscuit_auth::{datalog::SymbolTable, macros::block, Biscuit, BlockBuilder, KeyPair};
use identikey_auth::{Challenge, Response, Signer, SoftwareSigner};
use identikey_capability::{encode_bearer, holder_fingerprint, keypair_from_private_hex};

use crate::*;

mod regrant;

const NOW: u64 = 1_000_000;
const EXP: u64 = 2_000_000;
const BUDGET: u64 = 1_000_000;
const EPOCH: u64 = 3;
const LENGTH: u64 = 40_000;
const ROOT: [u8; 32] = [7; 32];
const OTHER: [u8; 32] = [8; 32];
const SERVICE: &str = "door-1";
const NAMESPACE: &str = "guild";
const GRANT: [u8; 32] = [9; 32];
const SESSION: [u8; 32] = [5; 32];
const NONCE: [u8; 32] = [6; 32];

fn keys(seed: u8) -> KeyPair {
    keypair_from_private_hex(&hex::encode([seed; 32])).unwrap()
}

fn holder(seed: u8) -> SoftwareSigner {
    SoftwareSigner::from_ed25519_seed([seed; 32])
}

fn fingerprint(signer: &SoftwareSigner) -> String {
    hex::encode(holder_fingerprint(&signer.classical_public_key().bytes).unwrap())
}

fn b58(root: [u8; 32]) -> String {
    bs58::encode(root).into_string()
}

fn mapped(issuer: &KeyPair, namespace: &str) -> TrustedIssuer {
    TrustedIssuer {
        namespace: namespace.into(),
        label: format!("issuer-{}", hex::encode(&issuer.public().to_bytes()[..4])),
        public_key: issuer.public().to_bytes().try_into().unwrap(),
    }
}

fn verifier_with(issuers: Vec<TrustedIssuer>) -> Verifier {
    Verifier::new(Config {
        adoption: Adoption::qualification(),
        service_id: SERVICE.into(),
        issuers,
    })
    .unwrap()
}

fn verifier() -> Verifier {
    verifier_with(vec![mapped(&keys(1), NAMESPACE)])
}

fn binding() -> SessionBinding {
    SessionBinding::new([4; 32])
}

/// The authority block, one statement per line.
fn statements(resource: &[&str]) -> Vec<String> {
    let mut lines = vec![
        r#"blob_profile("mjolnir/blob-use/v1")"#.into(),
        r#"blob_aud("mjolnir-blob-holder")"#.into(),
        format!(r#"blob_service("{SERVICE}")"#),
        format!(r#"blob_ns("{NAMESPACE}")"#),
        format!(r#"blob_grant("{}")"#, hex::encode(GRANT)),
        r#"blob_op("read")"#.into(),
        format!("blob_budget({BUDGET})"),
        format!("blob_epoch({EPOCH})"),
        format!("blob_exp({EXP})"),
        holder_check(&fingerprint(&holder(2))),
    ];
    lines.extend(resource.iter().map(|line| line.to_string()));
    lines
}

fn holder_check(fp: &str) -> String {
    format!(r#"check if holder($fp), $fp == "{fp}""#)
}

fn object() -> Vec<String> {
    statements(&[
        &format!(r#"blob_root("{}")"#, b58(ROOT)),
        &format!("blob_len({LENGTH})"),
        "blob_interval(0, 16384)",
        "blob_interval(32768, 40000)",
    ])
}

fn mint_by(issuer: &KeyPair, lines: &[String]) -> Biscuit {
    Biscuit::builder()
        .code(lines.join(";\n") + ";")
        .unwrap()
        .build_with_key_pair(issuer, SymbolTable::new(), &keys(101))
        .unwrap()
}

fn mint(lines: &[String]) -> Biscuit {
    mint_by(&keys(1), lines)
}

fn append(token: &Biscuit, code: &str) -> Biscuit {
    let block = BlockBuilder::new().code(code).unwrap();
    token.append_with_keypair(&keys(102), block).unwrap()
}

fn object_scope() -> Scope {
    Scope {
        service_id: SERVICE.into(),
        namespace: NAMESPACE.into(),
        resource: Resource::Object(
            Member::new(ROOT, LENGTH, vec![0..16384, 32768..40000]).unwrap(),
        ),
        budget: BUDGET,
        epoch: EPOCH,
        expires_at: EXP,
        may_delegate: false,
    }
}

struct TestHost {
    epoch: Option<u64>,
    manifest: Option<Vec<u8>>,
    selection: Option<Range<u64>>,
    calls: RefCell<Vec<&'static str>>,
}

impl Host for TestHost {
    fn live_epoch(&self, _: &str, _: &str) -> Option<u64> {
        self.calls.borrow_mut().push("epoch");
        self.epoch
    }
    fn manifest(&self, _: &[u8; 32]) -> Option<Vec<u8>> {
        self.calls.borrow_mut().push("manifest");
        self.manifest.clone()
    }
    fn select(&self, _: u64) -> Option<Range<u64>> {
        self.calls.borrow_mut().push("select");
        self.selection.clone()
    }
}

/// One attempt. Fields the client signs are separate from what the host sees.
struct Attempt {
    token: Vec<u8>,
    signer: SoftwareSigner,
    /// The scope and interval the client believes in and signs.
    scope: Scope,
    signed_interval: Range<u64>,
    signed_method: Method,
    signed_token: Option<Vec<u8>>,
    profile_signer: Option<SoftwareSigner>,
    request_namespace: &'static str,
    method: Method,
    representation: Representation,
    root: [u8; 32],
    binding: SessionBinding,
    now: u64,
    host: TestHost,
}

impl Attempt {
    fn new(token: &Biscuit) -> Self {
        Self {
            token: token.to_vec().unwrap(),
            signer: holder(2),
            scope: object_scope(),
            signed_interval: 0..16384,
            signed_method: Method::Get,
            signed_token: None,
            profile_signer: None,
            request_namespace: NAMESPACE,
            method: Method::Get,
            representation: Representation::Raw,
            root: ROOT,
            binding: binding(),
            now: NOW,
            host: TestHost {
                epoch: Some(EPOCH),
                manifest: None,
                selection: Some(0..16384),
                calls: RefCell::default(),
            },
        }
    }

    fn select(mut self, interval: Range<u64>) -> Self {
        self.signed_interval = interval.clone();
        self.host.selection = Some(interval);
        self
    }

    fn present(&self, issued: &IssuedChallenge) -> Presentation {
        let challenge = Challenge::from_bytes(&issued.challenge).unwrap();
        let response = self.signer.respond(&challenge).unwrap();
        let member = self
            .scope
            .resource
            .members()
            .iter()
            .find(|member| *member.root() == self.root);
        let tuple = ReadProof {
            token_identity: token_identity(self.signed_token.as_ref().unwrap_or(&self.token)),
            nonce: challenge.nonce.try_into().unwrap(),
            service_id: &self.scope.service_id,
            session_id: issued.session_id,
            scope_digest: self.scope.digest(),
            method: self.signed_method,
            representation: self.representation,
            root: self.root,
            length: member.map_or(LENGTH, Member::length),
            interval: self.signed_interval.clone(),
            budget: self.scope.budget,
            expires_at: self.scope.expires_at,
            epoch: self.scope.epoch,
        }
        .signing_bytes();
        let signature = self
            .profile_signer
            .as_ref()
            .unwrap_or(&self.signer)
            .sign_classical(&tuple)
            .unwrap()
            .bytes
            .try_into()
            .unwrap();
        let bearer = format!("Bearer {}", encode_bearer(&self.token));
        let proof = Presentation::encode_proof(&response, &signature);
        Presentation::parse(&[bearer.as_bytes()], &[proof.as_bytes()]).unwrap()
    }

    fn verify(
        &self,
        verifier: &Verifier,
        presentation: &Presentation,
    ) -> Result<VerifiedRead, Denial> {
        let request = ReadRequest {
            namespace: self.request_namespace,
            method: self.method,
            representation: self.representation,
            root: self.root,
            binding: &self.binding,
            now: self.now,
        };
        verifier.verify_read(&request, presentation, &self.host)
    }

    fn run_on(&self, verifier: &Verifier) -> Result<VerifiedRead, Denial> {
        let issued = verifier
            .issue_fixed(&binding(), NOW, NONCE, SESSION)
            .unwrap();
        self.verify(verifier, &self.present(&issued))
    }

    fn run(&self) -> Result<VerifiedRead, Denial> {
        self.run_on(&verifier())
    }
}

#[test]
fn a_valid_presentation_reports_what_the_ledger_needs() {
    let attempt = Attempt::new(&mint(&object()));
    let read = attempt.run().unwrap();
    assert_eq!(read.issuer, mapped(&keys(1), NAMESPACE).label);
    assert_eq!(read.namespace, NAMESPACE);
    assert_eq!(read.grant_id, hex::encode(GRANT));
    assert_eq!(read.parent_grant_id, None);
    assert_eq!(read.holder, fingerprint(&holder(2)));
    assert_eq!(read.session_id, SESSION);
    assert_eq!(read.token_identity, token_identity(&attempt.token));
    assert_eq!(read.scope_digest, object_scope().digest());
    assert_eq!((read.root, read.length), (ROOT, LENGTH));
    assert_eq!(read.interval, 0..16384);
    assert_eq!(
        (read.budget, read.epoch, read.expires_at),
        (BUDGET, EPOCH, EXP)
    );
    assert_eq!(format!("{read:?}"), "VerifiedRead { .. }");
}

#[test]
fn canonical_bytes_match_an_independent_encoder() {
    // Encoded by a separate Python implementation of the D5 and D6 arrays.
    let scope = Scope {
        may_delegate: true,
        ..object_scope()
    };
    assert_eq!(
        hex::encode(scope.to_bytes()),
        "88756d6a6f6c6e69722f626c6f622d73636f70652f763166646f6f722d31656775696c64\
         82008358200707070707070707070707070707070707070707070707070707070707070707\
         199c4082820019400082198000199c401a000f4240031a001e8480f5"
    );
    let manifest = "8278186d6a6f6c6e69722f626c6f622d6d616e69666573742f763182\
         8358200707070707070707070707070707070707070707070707070707070707070707\
         199c40818200194000\
         8358200808080808080808080808080808080808080808080808080808080808080808\
         0081820000";
    let manifest = hex::decode(manifest).unwrap();
    assert_eq!(
        Manifest::from_bytes(&manifest).unwrap().to_bytes(),
        manifest
    );
    let proof = ReadProof {
        token_identity: [1; 32],
        nonce: [2; 32],
        service_id: SERVICE,
        session_id: [3; 32],
        scope_digest: [4; 32],
        method: Method::Get,
        representation: Representation::Raw,
        root: ROOT,
        length: LENGTH,
        interval: 0..16384,
        budget: BUDGET,
        expires_at: EXP,
        epoch: EPOCH,
    };
    assert_eq!(
        hex::encode(proof.signing_bytes()),
        "93736d6a6f6c6e69722f626c6f622d7573652f76316570726f6f66\
         58200101010101010101010101010101010101010101010101010101010101010101\
         58200202020202020202020202020202020202020202020202020202020202020202\
         736d6a6f6c6e69722d626c6f622d686f6c64657266646f6f722d31\
         58200303030303030303030303030303030303030303030303030303030303030303\
         58200404040404040404040404040404040404040404040404040404040404040404\
         64726561646347455463726177\
         58200707070707070707070707070707070707070707070707070707070707070707\
         199c40001940001a000f42401a001e848003f6"
    );
    // Output of identikey_capability::token_identity at d04d432.
    assert_eq!(
        hex::encode(token_identity(b"biscuit-bytes")),
        "3058a1bbf908ded12c2d9cfc8eccae06307c3dc43b3d127d8963b40d115108a9"
    );
}

// Challenge and replay

#[test]
fn a_presentation_works_once() {
    let verifier = verifier();
    let attempt = Attempt::new(&mint(&object()));
    let issued = verifier.issue_challenge(&binding(), NOW).unwrap();
    let presentation = attempt.present(&issued);
    attempt.verify(&verifier, &presentation).unwrap();
    assert_eq!(
        attempt.verify(&verifier, &presentation).unwrap_err(),
        Denial::Challenge
    );
}

#[test]
fn concurrent_presentations_yield_one_read() {
    let verifier = verifier();
    let token = mint(&object());
    let issued = verifier.issue_challenge(&binding(), NOW).unwrap();
    let presentation = Attempt::new(&token).present(&issued);
    let barrier = std::sync::Barrier::new(8);
    let allowed = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    let attempt = Attempt::new(&token);
                    barrier.wait();
                    attempt.verify(&verifier, &presentation).is_ok()
                })
            })
            .collect();
        threads
            .into_iter()
            .map(|thread| thread.join().unwrap())
            .filter(|ok| *ok)
            .count()
    });
    assert_eq!(allowed, 1);
}

#[test]
fn a_failed_profile_signature_spends_the_challenge() {
    let verifier = verifier();
    let good = Attempt::new(&mint(&object()));
    let mut altered = Attempt::new(&mint(&object()));
    altered.scope.budget += 1;
    let issued = verifier.issue_challenge(&binding(), NOW).unwrap();
    assert_eq!(
        altered
            .verify(&verifier, &altered.present(&issued))
            .unwrap_err(),
        Denial::Signature
    );
    assert_eq!(
        good.verify(&verifier, &good.present(&issued)).unwrap_err(),
        Denial::Challenge
    );
}

#[test]
fn a_challenge_belongs_to_its_session_and_window() {
    let mut attempt = Attempt::new(&mint(&object()));
    attempt.binding = SessionBinding::new([44; 32]);
    assert_eq!(attempt.run().unwrap_err(), Denial::Session);
    attempt.binding = binding();
    attempt.now = NOW + 30;
    attempt.run().unwrap();
    attempt.now = NOW + 31;
    assert_eq!(attempt.run().unwrap_err(), Denial::Challenge);
    attempt.now = NOW - 1;
    assert_eq!(attempt.run().unwrap_err(), Denial::Challenge);
}

#[test]
fn another_verifiers_challenge_is_unknown() {
    let attempt = Attempt::new(&mint(&object()));
    let issued = verifier().issue_challenge(&binding(), NOW).unwrap();
    assert_eq!(
        attempt
            .verify(&verifier(), &attempt.present(&issued))
            .unwrap_err(),
        Denial::Challenge
    );
}

#[test]
fn outstanding_challenges_are_capped_and_expire() {
    let verifier = verifier();
    let first = verifier.issue_challenge(&binding(), NOW).unwrap();
    let challenge = Challenge::from_bytes(&first.challenge).unwrap();
    assert_eq!(challenge.nonce.len(), 32);
    assert_eq!(challenge.audience, "mjolnir-blob-holder/door-1");
    assert_eq!(challenge.expires_at, NOW + 30);
    for _ in 1..64 {
        verifier.issue_challenge(&binding(), NOW).unwrap();
    }
    assert_eq!(
        verifier.issue_challenge(&binding(), NOW).unwrap_err(),
        Denial::ChallengeCapacity
    );
    verifier.issue_challenge(&binding(), NOW + 31).unwrap();
}

// Keys

#[test]
fn another_key_cannot_present_the_token() {
    let mut attempt = Attempt::new(&mint(&object()));
    attempt.signer = holder(3);
    assert_eq!(attempt.run().unwrap_err(), Denial::Holder);
}

#[test]
fn both_signatures_must_use_one_key() {
    let mut attempt = Attempt::new(&mint(&object()));
    attempt.profile_signer = Some(holder(3));
    assert_eq!(attempt.run().unwrap_err(), Denial::Signature);
}

#[test]
fn only_ed25519_holders_are_accepted() {
    let mut attempt = Attempt::new(&mint(&object()));
    attempt.signer = SoftwareSigner::from_p256_seed([2; 32]).unwrap();
    assert_eq!(attempt.run().unwrap_err(), Denial::HolderKey);
}

#[test]
fn post_quantum_presentations_are_refused_without_downgrade() {
    let verifier = verifier();
    let mut attempt = Attempt::new(&mint(&object()));
    attempt.signer = holder(2).with_ml_dsa_65().unwrap();
    assert_eq!(attempt.run().unwrap_err(), Denial::Response);
    let issued = verifier.issue_challenge(&binding(), NOW).unwrap();
    let mut presentation = attempt.present(&issued);
    presentation.response.pq.as_mut().unwrap().1.bytes[0] ^= 1;
    assert_eq!(
        attempt.verify(&verifier, &presentation).unwrap_err(),
        Denial::Response
    );
}

#[test]
fn a_raw_key_hash_is_not_a_holder() {
    let raw = blake3::hash(&holder(2).classical_public_key().bytes);
    let mut lines = object();
    lines[9] = holder_check(raw.to_hex().as_str());
    assert_eq!(
        Attempt::new(&mint(&lines)).run().unwrap_err(),
        Denial::Holder
    );
}

// Issuer and chain

#[test]
fn only_an_issuer_mapped_to_the_namespace_counts() {
    let wrong = Attempt::new(&mint_by(&keys(11), &object()));
    assert_eq!(wrong.run().unwrap_err(), Denial::Issuer);
    assert!(wrong.host.calls.borrow().is_empty());

    let good = Attempt::new(&mint(&object()));
    assert_eq!(
        good.run_on(&verifier_with(vec![])).unwrap_err(),
        Denial::Issuer
    );
    assert_eq!(
        good.run_on(&verifier_with(vec![mapped(&keys(1), "elsewhere")]))
            .unwrap_err(),
        Denial::Issuer
    );
    // A second trusted issuer does not hide the first.
    good.run_on(&verifier_with(vec![
        mapped(&keys(11), NAMESPACE),
        mapped(&keys(1), NAMESPACE),
    ]))
    .unwrap();
}

#[test]
fn a_tampered_token_is_refused() {
    let token = append(&mint(&object()), "check if request_budget($b), $b <= 100;");
    let bytes = token.to_vec().unwrap();
    // Every byte, including the attenuation block and its signature.
    let verifier = verifier();
    for index in 0..bytes.len() {
        let mut attempt = Attempt::new(&token);
        attempt.token[index] ^= 1;
        attempt.scope.budget = 100;
        // The client even signs the identity of the tampered bytes.
        if let Ok(read) = attempt.run_on(&verifier) {
            panic!("byte {index} was not covered: {:?}", read.budget);
        }
    }
}

#[test]
fn unrelated_credentials_are_not_grants() {
    // A redeem token from the same issuer.
    let redeem = mint(&[
        r#"right("github", "redeem")"#.into(),
        holder_check(&fingerprint(&holder(2))),
    ]);
    assert_eq!(Attempt::new(&redeem).run().unwrap_err(), Denial::Grant);
    // The proxy's postcard fixture is not a Biscuit.
    let mut proxy = Attempt::new(&redeem);
    proxy.token = b"\x17synthetic-blob-use-only".to_vec();
    assert_eq!(proxy.run().unwrap_err(), Denial::Issuer);
}

#[test]
fn the_realm_must_match() {
    let mut lines = object();
    lines[2] = r#"blob_service("door-2")"#.into();
    assert_eq!(
        Attempt::new(&mint(&lines)).run().unwrap_err(),
        Denial::Realm
    );
    let mut lines = object();
    lines[3] = r#"blob_ns("other")"#.into();
    assert_eq!(
        Attempt::new(&mint(&lines)).run().unwrap_err(),
        Denial::Realm
    );
}

// Signed metadata

#[test]
fn every_authority_statement_is_required_once_and_typed() {
    for index in 0..object().len() {
        let mut missing = object();
        missing.remove(index);
        // Dropping one of two intervals leaves a valid, different grant.
        let expected = if index >= 12 {
            Denial::Signature
        } else {
            Denial::Grant
        };
        let mut attempt = Attempt::new(&mint(&missing));
        if index == 12 {
            attempt = attempt.select(32768..40000);
        }
        assert_eq!(attempt.run().unwrap_err(), expected, "without {index}");
    }
    for extra in [
        r#"blob_ns("guild2")"#,
        "blob_budget(5)",
        r#"blob_op("regrant")"#,
        r#"blob_unknown("x")"#,
        r#"right("a", "read")"#,
        "blob_interval(16384, 20000)",
        "blob_interval(0, 16384)",
        "blob_interval(39000, 39500)",
        r#"blob_delegate("0")"#,
        "blob_delegate(1)",
        r#"blob_parent("zz")"#,
        r#"holder("x")"#,
        r#"holder("x") <- request_time($t)"#,
        r#"blob_budget(9) <- request_time($t)"#,
        r#"check if request_op("read")"#,
        r#"check if true"#,
    ] {
        let mut lines = object();
        lines.push(extra.into());
        let error = Attempt::new(&mint(&lines)).run().unwrap_err();
        // The library refuses a printed holder fact before the profile does.
        assert!(
            matches!(error, Denial::Grant | Denial::Issuer),
            "{extra}: {error:?}"
        );
    }
    for (index, bad) in [
        (0, r#"blob_profile("mjolnir/blob-use/v2")"#),
        (1, r#"blob_aud("mjolnir-blob-share")"#),
        (3, r#"blob_ns("")"#),
        (4, r#"blob_grant("ABCD")"#),
        (6, "blob_budget(0)"),
        (6, "blob_budget(-1)"),
        (6, r#"blob_budget("1000000")"#),
        (7, "blob_epoch(-3)"),
        (8, "blob_exp(2030-01-01T00:00:00Z)"),
        (11, "blob_len(39999)"),
        (12, "blob_interval(0, 0)"),
        (12, "blob_interval(-1, 16384)"),
    ] {
        let mut lines = object();
        lines[index] = bad.into();
        assert_eq!(
            Attempt::new(&mint(&lines)).run().unwrap_err(),
            Denial::Grant,
            "{bad}"
        );
    }
}

#[test]
fn a_string_value_cannot_pose_as_code() {
    // Biscuit prints strings without escaping. Only a typed walk sees this as
    // one namespace.
    let namespace = "x\"); blob_op(\"read";
    let mut lines = object();
    lines.remove(3);
    let token = Biscuit::builder()
        .code(lines.join(";\n") + ";")
        .unwrap()
        .fact(biscuit_auth::macros::fact!(
            "blob_ns({namespace})",
            namespace = namespace
        ))
        .unwrap()
        .build_with_key_pair(&keys(1), SymbolTable::new(), &keys(101))
        .unwrap();
    assert_eq!(Attempt::new(&token).run().unwrap_err(), Denial::Realm);
}

#[test]
fn expiry_and_epoch_fail_closed() {
    let mut lines = object();
    lines[8] = format!("blob_exp({NOW})");
    let mut attempt = Attempt::new(&mint(&lines));
    attempt.scope.expires_at = NOW;
    assert_eq!(attempt.run().unwrap_err(), Denial::Expired);
    for live in [None, Some(EPOCH - 1), Some(EPOCH + 1)] {
        let mut attempt = Attempt::new(&mint(&object()));
        attempt.host.epoch = live;
        assert_eq!(attempt.run().unwrap_err(), Denial::Epoch);
        assert_eq!(*attempt.host.calls.borrow(), ["epoch"]);
    }
}

// Selection

#[test]
fn the_selection_must_lie_inside_one_interval() {
    let token = mint(&object());
    for allowed in [0..1, 100..16384, 32768..40000, 39999..40000] {
        Attempt::new(&token).select(allowed).run().unwrap();
    }
    #[allow(clippy::reversed_empty_ranges)]
    for refused in [
        0..LENGTH, // full-body fallback
        0..16385,
        16383..32769,
        16384..32768,
        32768..40001,
        0..0,
        5..5,
        10..2,
        0..u64::MAX,
    ] {
        assert_eq!(
            Attempt::new(&token).select(refused).run().unwrap_err(),
            Denial::Scope
        );
    }
    let mut attempt = Attempt::new(&token);
    attempt.host.selection = None;
    assert_eq!(attempt.run().unwrap_err(), Denial::Scope);
    let mut attempt = Attempt::new(&token);
    attempt.root = OTHER;
    assert_eq!(attempt.run().unwrap_err(), Denial::Scope);
    assert_eq!(*attempt.host.calls.borrow(), ["epoch"]);
}

#[test]
fn a_changed_request_needs_a_fresh_proof() {
    let token = mint(&object());
    let mut fallback = Attempt::new(&token);
    fallback.host.selection = Some(0..100);
    assert_eq!(fallback.run().unwrap_err(), Denial::Signature);
    let mut method = Attempt::new(&token);
    method.method = Method::Head;
    assert_eq!(method.run().unwrap_err(), Denial::Signature);
    method.signed_method = Method::Head;
    assert_eq!(method.run().unwrap().method, Method::Head);
}

#[test]
fn proofs_are_never_rounded_outward() {
    let token = mint(&object());
    for (interval, allowed) in [
        (0..16384, true),
        (32768..40000, true),
        (1..16384, false),
        (0..16383, false),
        (32768..39999, false),
    ] {
        let mut attempt = Attempt::new(&token).select(interval);
        attempt.representation = Representation::Proof;
        assert_eq!(attempt.run().is_ok(), allowed);
    }
    let length = 64 * 1024 * 1024;
    let mut lines = statements(&[
        &format!(r#"blob_root("{}")"#, b58(ROOT)),
        &format!("blob_len({length})"),
        &format!("blob_interval(0, {length})"),
    ]);
    lines.push(r#"blob_delegate("1")"#.into());
    for (end, allowed) in [
        (MAX_PROOF_INTERVAL, true),
        (MAX_PROOF_INTERVAL + GROUP, false),
    ] {
        let mut attempt = Attempt::new(&mint(&lines)).select(0..end);
        attempt.representation = Representation::Proof;
        attempt.scope.may_delegate = true;
        attempt.scope.resource =
            Resource::Object(Member::new(ROOT, length, vec![0..length]).unwrap());
        assert_eq!(attempt.run().is_ok(), allowed);
    }
}

#[test]
fn an_empty_object_allows_only_the_empty_interval() {
    let token = mint(&statements(&[
        &format!(r#"blob_root("{}")"#, b58(ROOT)),
        "blob_len(0)",
        "blob_interval(0, 0)",
    ]));
    for (interval, allowed) in [(0..0, true), (0..1, false), (1..1, false)] {
        let mut attempt = Attempt::new(&token).select(interval);
        attempt.scope.resource = Resource::Object(Member::new(ROOT, 0, vec![0..0]).unwrap());
        assert_eq!(attempt.run().is_ok(), allowed);
    }
}

// Attenuation

/// Appends `code`, and signs the scope the client should derive from it.
fn attenuated(code: &str, narrow: impl FnOnce(&mut Scope)) -> Attempt {
    let mut attempt = Attempt::new(&append(&mint(&object()), code));
    narrow(&mut attempt.scope);
    attempt
}

#[test]
fn each_supported_check_narrows_the_scope() {
    let mine = fingerprint(&holder(2));
    let budget = attenuated("check if request_budget($b), $b <= 500;", |s| {
        s.budget = 500
    });
    let read = budget.run().unwrap();
    assert_eq!(read.budget, 500);
    assert_eq!(read.grant_id, hex::encode(GRANT));
    let time = format!("check if request_time($t), $t < {};", NOW + 5);
    let time = attenuated(&time, |s| s.expires_at = NOW + 5);
    assert_eq!(time.run().unwrap().expires_at, NOW + 5);
    attenuated(&(holder_check(&mine) + ";"), |_| {})
        .run()
        .unwrap();
    attenuated(r#"check if request_op("read");"#, |_| {})
        .run()
        .unwrap();
    let target = format!(
        r#"check if request_target($t), {{"{}", "{}"}}.contains($t);"#,
        b58(ROOT),
        b58(OTHER)
    );
    attenuated(&target, |_| {}).run().unwrap();
    let interval = "check if request_interval($s, $e), $s >= 100, $e <= 200;";
    let narrowed = attenuated(interval, |s| {
        s.resource = Resource::Object(Member::new(ROOT, LENGTH, vec![100..200]).unwrap())
    })
    .select(100..200);
    assert_eq!(narrowed.run().unwrap().interval, 100..200);
}

#[test]
fn a_check_can_only_lower_a_ceiling() {
    let raised = format!(
        "check if request_budget($b), $b <= {}; check if request_time($t), $t < {};",
        BUDGET * 2,
        EXP * 2
    );
    let read = attenuated(&raised, |_| {}).run().unwrap();
    assert_eq!((read.budget, read.expires_at), (BUDGET, EXP));
}

#[test]
fn a_narrowed_token_refuses_what_it_gave_up() {
    let elsewhere = format!(
        r#"check if request_target($t), {{"{}"}}.contains($t);"#,
        b58(OTHER)
    );
    let expired = format!("check if request_time($t), $t < {NOW};");
    let stranger = holder_check(&fingerprint(&holder(3))) + ";";
    for (code, expected) in [
        (elsewhere.as_str(), Denial::Scope),
        (&expired, Denial::Expired),
        (&stranger, Denial::Holder),
        (r#"check if request_op("regrant");"#, Denial::Operation),
        (
            "check if request_interval($s, $e), $s >= 100, $e <= 200;",
            Denial::Scope,
        ),
        (
            "check if request_interval($s, $e), $s >= 0, $e <= 0;",
            Denial::Scope,
        ),
    ] {
        assert_eq!(
            attenuated(code, |_| {}).run().unwrap_err(),
            expected,
            "{code}"
        );
    }
    // The client cannot ignore a restriction and sign the wider scope.
    assert_eq!(
        attenuated("check if request_budget($b), $b <= 500;", |_| {})
            .run()
            .unwrap_err(),
        Denial::Signature
    );
}

#[test]
fn an_appended_holder_check_does_not_move_the_grant() {
    let to_b = holder_check(&fingerprint(&holder(3))) + ";";
    let mut attempt = attenuated(&to_b, |_| {});
    attempt.signer = holder(3);
    assert_eq!(attempt.run().unwrap_err(), Denial::Holder);
}

#[test]
fn unsupported_attenuation_is_refused() {
    let fp = fingerprint(&holder(2));
    let or = format!(r#"check if holder($fp), $fp == "{fp}" or request_op("read");"#);
    let scoped = r#"check if request_op("read") trusting authority;"#;
    for code in [
        "check if true;",
        r#"check if blob_op("read");"#,
        r#"check if request_op($o), $o == "read";"#,
        r#"check if request_op("delete");"#,
        r#"check if request_unknown("x");"#,
        r#"check all request_op("read");"#,
        r#"reject if request_op("regrant");"#,
        &or,
        scoped,
        r#"check if request_op("read"), request_time($t);"#,
        "check if request_budget($b), $b <= 500, $b >= 1;",
        "check if request_budget($b), $b < 500;",
        "check if request_budget($b), 500 >= $b;",
        "check if request_budget($b), $b <= 0;",
        "check if request_time($t), $t <= 1500000;",
        "check if request_time($t), $t < 2030-01-01T00:00:00Z;",
        "check if request_interval($s, $e), $s >= 0;",
        "check if request_interval($s, $e), $e >= 0, $s <= 100;",
        r#"check if request_target($t), {"nope"}.contains($t);"#,
        r#"blob_budget(5);"#,
        r#"request_op("read");"#,
        r#"note("hello");"#,
        r#"request_time(1) <- request_op("read");"#,
    ] {
        assert_eq!(
            attenuated(code, |_| {}).run().err(),
            Some(Denial::UnsupportedRestriction),
            "{code}"
        );
    }
    // A holder fact is stopped even earlier, by identikey-capability.
    let forged = attenuated(&format!(r#"holder("{fp}");"#), |_| {});
    assert_eq!(forged.run().unwrap_err(), Denial::Issuer);
    // A block scope and a free-text context can both carry meaning. Biscuit's
    // text parser drops a block scope, so the builder sets it.
    for block in [
        BlockBuilder::new().scope(biscuit_auth::builder::Scope::Previous),
        BlockBuilder::new().context("only on Sundays".into()),
    ] {
        let token = mint(&object())
            .append_with_keypair(&keys(102), block)
            .unwrap();
        assert_eq!(
            Attempt::new(&token).run().unwrap_err(),
            Denial::UnsupportedRestriction
        );
    }
}

#[test]
fn third_party_blocks_are_refused() {
    let token = mint(&object());
    let request = token.third_party_request().unwrap();
    let signed = request
        .create_block(
            &keys(50).private(),
            block!(r#"check if request_op("read");"#),
        )
        .unwrap();
    let token = token
        .append_third_party_with_keypair(keys(50).public(), signed, keys(102))
        .unwrap();
    assert_eq!(Attempt::new(&token).run().unwrap_err(), Denial::Grant);
}

#[test]
fn block_count_is_bounded() {
    let mut token = mint(&object());
    for _ in 0..15 {
        token = append(&token, r#"check if request_op("read");"#);
    }
    Attempt::new(&token).run().unwrap();
    token = append(&token, r#"check if request_op("read");"#);
    assert_eq!(
        Attempt::new(&token).run().unwrap_err(),
        Denial::UnsupportedRestriction
    );
}

#[test]
fn delegation_and_parent_are_reported_not_exercised() {
    let mut lines = object();
    lines.push(r#"blob_delegate("1")"#.into());
    lines.push(format!(r#"blob_parent("{}")"#, "ab".repeat(32)));
    let token = mint(&lines);
    let mut attempt = Attempt::new(&token);
    assert_eq!(attempt.run().unwrap_err(), Denial::Signature);
    attempt.scope.may_delegate = true;
    let read = attempt.run().unwrap();
    assert_eq!(read.parent_grant_id, Some("ab".repeat(32)));
    // A read-only attenuation gives up delegation in the effective scope.
    let mut attempt = Attempt::new(&append(&token, r#"check if request_op("read");"#));
    attempt.scope.may_delegate = false;
    attempt.run().unwrap();
}

// Altered scope and token

#[test]
fn a_proof_does_not_transfer_to_another_token() {
    let token = mint(&object());
    let narrowed = append(&token, r#"check if request_op("read");"#);
    let mut attempt = Attempt::new(&token);
    attempt.signed_token = Some(narrowed.to_vec().unwrap());
    assert_eq!(attempt.run().unwrap_err(), Denial::Signature);
}

#[test]
fn every_scope_field_is_signed() {
    let changes: [fn(&mut Scope); 7] = [
        |s| s.service_id.push('x'),
        |s| s.namespace.push('x'),
        |s| s.budget -= 1,
        |s| s.epoch += 1,
        |s| s.expires_at += 1,
        |s| s.may_delegate = true,
        |s| s.resource = Resource::Object(Member::new(ROOT, LENGTH, vec![0..16384]).unwrap()),
    ];
    for change in changes {
        let mut attempt = Attempt::new(&mint(&object()));
        change(&mut attempt.scope);
        assert_eq!(attempt.run().unwrap_err(), Denial::Signature);
    }
}

// Manifests

fn manifest() -> Manifest {
    Manifest::new(vec![
        Member::new(ROOT, LENGTH, vec![0..LENGTH]).unwrap(),
        Member::new(OTHER, 100, vec![0..100]).unwrap(),
    ])
    .unwrap()
}

fn manifest_attempt(code: Option<&str>, signed: Manifest) -> Attempt {
    let fact = format!(r#"blob_manifest("{}")"#, hex::encode(manifest().digest()));
    let mut token = mint(&statements(&[&fact]));
    if let Some(code) = code {
        token = append(&token, code);
    }
    let mut attempt = Attempt::new(&token);
    attempt.host.manifest = Some(manifest().to_bytes());
    attempt.scope.resource = Resource::Manifest(signed);
    attempt
}

#[test]
fn a_manifest_allows_only_its_members() {
    let mut attempt = manifest_attempt(None, manifest());
    attempt.run().unwrap();
    attempt.root = OTHER;
    attempt = attempt.select(0..100);
    assert_eq!(attempt.run().unwrap().length, 100);
    attempt.root = [99; 32];
    assert_eq!(attempt.run().unwrap_err(), Denial::Scope);
}

#[test]
fn a_manifest_must_match_its_signed_digest() {
    let mut attempt = manifest_attempt(None, manifest());
    attempt.host.manifest = None;
    assert_eq!(attempt.run().unwrap_err(), Denial::Manifest);
    let wider = Manifest::new(vec![Member::new(ROOT, LENGTH, vec![0..LENGTH]).unwrap()]);
    attempt.host.manifest = Some(wider.unwrap().to_bytes());
    assert_eq!(attempt.run().unwrap_err(), Denial::Manifest);
}

#[test]
fn an_attenuated_manifest_is_digested_after_narrowing() {
    let code = "check if request_interval($s, $e), $s >= 0, $e <= 50;";
    let narrowed = Manifest::new(vec![
        Member::new(ROOT, LENGTH, vec![0..50]).unwrap(),
        Member::new(OTHER, 100, vec![0..50]).unwrap(),
    ])
    .unwrap();
    manifest_attempt(Some(code), narrowed)
        .select(0..50)
        .run()
        .unwrap();
    assert_eq!(
        manifest_attempt(Some(code), manifest())
            .select(0..50)
            .run()
            .unwrap_err(),
        Denial::Signature
    );
}

#[test]
fn resources_reject_noncanonical_shapes() {
    #[allow(clippy::reversed_empty_ranges)]
    for (length, intervals) in [
        (10, vec![]),
        (10, vec![0..11]),
        (10, vec![5..5]),
        (10, vec![6..5]),
        (10, vec![0..3, 3..5]),
        (10, vec![0..4, 3..5]),
        (10, vec![5..6, 0..1]),
        (0, vec![]),
        (0, vec![0..1]),
        (u64::MAX, vec![0..1]),
        (1000, (0..129).map(|n| n * 2..n * 2 + 1).collect()),
    ] {
        assert!(Member::new(ROOT, length, intervals).is_none());
    }
    let member = |root| Member::new(root, 1, vec![0..1]).unwrap();
    assert!(Manifest::new(vec![]).is_none());
    assert!(Manifest::new(vec![member(OTHER), member(ROOT)]).is_none());
    assert!(Manifest::new(vec![member(ROOT), member(ROOT)]).is_none());
    let mut trailing = manifest().to_bytes();
    trailing.push(0);
    assert!(Manifest::from_bytes(&trailing).is_none());
}

#[test]
fn the_largest_grant_evaluates_within_its_limits() {
    let intervals: Vec<_> = (0..128u64).map(|n| n * 300..n * 300 + 100).collect();
    let mut lines = statements(&[
        &format!(r#"blob_root("{}")"#, b58(ROOT)),
        &format!("blob_len({LENGTH})"),
    ]);
    lines.extend(
        intervals
            .iter()
            .map(|r| format!("blob_interval({}, {})", r.start, r.end)),
    );
    let mut attempt = Attempt::new(&mint(&lines)).select(300..400);
    attempt.scope.resource = Resource::Object(Member::new(ROOT, LENGTH, intervals).unwrap());
    attempt.run().unwrap();
}

// Transport fields

#[test]
fn credential_fields_have_one_exact_form() {
    let attempt = Attempt::new(&mint(&object()));
    let verifier = verifier();
    let issued = verifier
        .issue_fixed(&binding(), NOW, NONCE, SESSION)
        .unwrap();
    let response = attempt.present(&issued).response;
    let proof = Presentation::encode_proof(&response, &[0; 64]);
    let proof = proof.as_bytes();
    let token = encode_bearer(b"abcd");
    let bearer = format!("bEaReR {token}");
    let bearer = bearer.as_bytes();
    let parse = |a: &[&[u8]], p: &[&[u8]]| Presentation::parse(a, p).map(|_| ());
    parse(&[bearer], &[proof]).unwrap();

    let long = format!("Bearer {}", encode_bearer(&[0; 8192]));
    let share = format!("Bearer share:{}", "ab".repeat(32));
    let invalid = [
        token.clone(),
        format!("Bearer  {token}"),
        format!("Bearer {token} "),
        format!("Bearer {}", token.trim_end_matches('=')),
        format!("Basic {token}"),
        "Bearer biscuit:".into(),
        "Bearer biscuit:YWJjZB==".into(), // nonzero trailing bits
        "Bearer é".into(),
        long,
        share,
    ];
    for field in &invalid {
        assert_eq!(
            parse(&[field.as_bytes()], &[proof]).unwrap_err(),
            Denial::Authorization
        );
    }
    assert_eq!(parse(&[], &[proof]).unwrap_err(), Denial::Authorization);
    assert_eq!(
        parse(&[bearer, bearer], &[proof]).unwrap_err(),
        Denial::Authorization
    );
    assert_eq!(parse(&[bearer], &[]).unwrap_err(), Denial::ProofField);
    assert_eq!(
        parse(&[bearer], &[proof, proof]).unwrap_err(),
        Denial::ProofField
    );
}

#[test]
fn proof_fields_are_closed_and_bounded() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let refused = |response: &[u8], signature: &[u8]| {
        let data = cbor::array(vec![cbor::bytes(response), cbor::bytes(signature)]);
        let field = STANDARD.encode(data.to_cbor_data());
        let bearer = format!("Bearer {}", encode_bearer(b"abcd"));
        Presentation::parse(&[bearer.as_bytes()], &[field.as_bytes()]).map(|_| ())
            == Err(Denial::ProofField)
    };
    let verifier = verifier();
    let issued = verifier
        .issue_fixed(&binding(), NOW, NONCE, SESSION)
        .unwrap();
    let response = Attempt::new(&mint(&object()))
        .present(&issued)
        .response
        .to_bytes();
    assert!(!refused(&response, &[0; 64]));
    assert!(refused(&response, &[0; 63]));
    // An unknown field that identikey-auth would ignore: {"z": 0, ...}.
    let mut extra = response.clone();
    assert_eq!(extra[0], 0xa3);
    extra[0] = 0xa4;
    let at = 1; // "z" sorts before the longer names
    extra.splice(at..at, [0x61, b'z', 0]);
    assert!(Response::from_bytes(&extra).is_ok());
    assert!(refused(&extra, &[0; 64]));
    // Deep nesting must not reach a recursive decoder.
    assert!(refused(&vec![0x81; 20_000], &[0; 64]));
}

#[test]
fn configuration_refuses_ambiguity() {
    let start = |service: &str, issuers| {
        Verifier::new(Config {
            adoption: Adoption::qualification(),
            service_id: service.into(),
            issuers,
        })
        .map(|_| ())
    };
    let good = mapped(&keys(1), NAMESPACE);
    start(SERVICE, vec![good.clone(), mapped(&keys(1), "second")]).unwrap();
    for bad in ["", "a\0b", "e\u{301}", &"x".repeat(129)] {
        assert_eq!(
            start(bad, vec![]).unwrap_err(),
            ConfigError::Name("service_id")
        );
    }
    let mut relabelled = good.clone();
    relabelled.label = "second".into();
    assert_eq!(
        start(SERVICE, vec![good, relabelled]).unwrap_err(),
        ConfigError::DuplicateIssuer
    );
}
