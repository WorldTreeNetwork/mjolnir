// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! Regrant against an in-memory ledger that keeps the `RegrantHost` contract.

use std::{collections::HashMap, sync::Mutex};

use super::*;

const PARENT: &str = "0909090909090909090909090909090909090909090909090909090909090909";
const GRANDPARENT: &str = "abababababababababababababababababababababababababababababababab";

#[derive(Clone)]
struct Row {
    parent: Option<String>,
    ceiling: u64,
    /// Total the parent account may reach while this child spends.
    link_ceiling: u64,
    used: u64,
    expires_at: u64,
    revoked: bool,
}

#[derive(Default)]
struct Books {
    grants: HashMap<String, Row>,
    spent_nonces: Vec<(String, [u8; 32])>,
    audit: Vec<ChildRegistration>,
}

impl Books {
    /// The grant and its ancestors, all live.
    fn chain(&self, id: &str, now: u64) -> Option<Vec<String>> {
        let mut chain: Vec<String> = Vec::new();
        let mut next = Some(id.to_owned());
        while let Some(id) = next {
            let row = self.grants.get(&id)?;
            if row.revoked || row.expires_at <= now || chain.contains(&id) || chain.len() == 32 {
                return None;
            }
            next = row.parent.clone();
            chain.push(id);
        }
        Some(chain)
    }

    fn reserve(&mut self, id: &str, bytes: u64) -> Option<()> {
        let chain = self.chain(id, NOW)?;
        let mut limit = u64::MAX;
        for id in &chain {
            let row = &self.grants[id];
            if row.used + bytes > row.ceiling.min(limit) {
                return None;
            }
            limit = row.link_ceiling;
        }
        for id in &chain {
            self.grants.get_mut(id).unwrap().used += bytes;
        }
        Some(())
    }
}

struct Ledger {
    epoch: Option<u64>,
    manifest: Option<Vec<u8>>,
    books: Mutex<Books>,
}

impl Ledger {
    fn new() -> Self {
        let row = |parent: Option<&str>| Row {
            parent: parent.map(Into::into),
            ceiling: BUDGET,
            link_ceiling: BUDGET,
            used: 0,
            expires_at: EXP,
            revoked: false,
        };
        let ledger = Self {
            epoch: Some(EPOCH),
            manifest: None,
            books: Mutex::default(),
        };
        let mut books = ledger.books.lock().unwrap();
        books.grants.insert(GRANDPARENT.into(), row(None));
        books.grants.insert(PARENT.into(), row(Some(GRANDPARENT)));
        drop(books);
        ledger
    }

    fn edit(&self, id: &str, change: impl FnOnce(&mut Row)) {
        change(self.books.lock().unwrap().grants.get_mut(id).unwrap());
    }

    fn children(&self) -> usize {
        self.books.lock().unwrap().audit.len()
    }
}

impl RegrantHost for Ledger {
    fn live_epoch(&self, _: &str, _: &str) -> Option<u64> {
        self.epoch
    }
    fn manifest(&self, _: &[u8; 32]) -> Option<Vec<u8>> {
        self.manifest.clone()
    }
    fn register_child(&self, child: &ChildRegistration) -> Option<()> {
        let mut books = self.books.lock().unwrap();
        let parent = &child.parent;
        let nonce = (parent.grant_id.clone(), parent.nonce);
        let chain = books.chain(&parent.grant_id, child.now)?;
        let mut left = parent
            .ceiling
            .checked_sub(books.grants[&parent.grant_id].used)?;
        for id in &chain {
            left = left.min(
                books.grants[id]
                    .ceiling
                    .checked_sub(books.grants[id].used)?,
            );
        }
        if self.epoch != Some(child.epoch)
            || books.grants[&parent.grant_id].parent != parent.parent_grant_id
            || books.grants.contains_key(&child.grant_id)
            || books.spent_nonces.contains(&nonce)
            || child.budget > left
        {
            return None;
        }
        books.spent_nonces.push(nonce);
        books.grants.insert(
            child.grant_id.clone(),
            Row {
                parent: Some(parent.grant_id.clone()),
                ceiling: child.budget,
                link_ceiling: parent.ceiling,
                used: 0,
                expires_at: child.expires_at,
                revoked: false,
            },
        );
        books.audit.push(child.clone());
        Some(())
    }
}

/// What the client asks for. Tests sign one of these and may send another.
#[derive(Clone)]
struct Ask {
    root: [u8; 32],
    length: u64,
    interval: Range<u64>,
    budget: u64,
    expires_at: u64,
    recipient: [u8; 32],
}

fn ask() -> Ask {
    Ask {
        root: ROOT,
        length: LENGTH,
        interval: 100..200,
        budget: 1000,
        expires_at: NOW + 500,
        recipient: raw_fingerprint(3),
    }
}

fn raw_fingerprint(seed: u8) -> [u8; 32] {
    holder_fingerprint(&holder(seed).classical_public_key().bytes).unwrap()
}

impl Ask {
    fn scope(&self) -> Scope {
        Scope {
            service_id: SERVICE.into(),
            namespace: NAMESPACE.into(),
            resource: Resource::Object(
                Member::new(self.root, self.length, vec![self.interval.clone()])
                    .unwrap_or_else(|| Member::new(ROOT, 1, vec![0..1]).unwrap()),
            ),
            budget: self.budget,
            epoch: EPOCH,
            expires_at: self.expires_at,
            may_delegate: false,
        }
    }

    fn proof(&self, token: &[u8], issued: &IssuedChallenge) -> RegrantProof<'static> {
        let challenge = Challenge::from_bytes(&issued.challenge).unwrap();
        RegrantProof {
            token_identity: token_identity(token),
            nonce: challenge.nonce.try_into().unwrap(),
            service_id: SERVICE,
            session_id: issued.session_id,
            scope_digest: self.scope().digest(),
            root: self.root,
            length: self.length,
            interval: self.interval.clone(),
            budget: self.budget,
            expires_at: self.expires_at,
            epoch: EPOCH,
            recipient: self.recipient,
        }
    }

    fn request<'a>(&self, binding: &'a SessionBinding) -> RegrantRequest<'a> {
        RegrantRequest {
            namespace: NAMESPACE,
            binding,
            now: NOW,
            root: self.root,
            interval: self.interval.clone(),
            budget: self.budget,
            expires_at: self.expires_at,
            recipient: self.recipient,
        }
    }
}

fn present(
    token: &[u8],
    signer: &SoftwareSigner,
    issued: &IssuedChallenge,
    message: &[u8],
) -> Presentation {
    let challenge = Challenge::from_bytes(&issued.challenge).unwrap();
    let response = signer.respond(&challenge).unwrap();
    let signature = signer.sign_classical(message).unwrap().bytes;
    let bearer = format!("Bearer {}", encode_bearer(token));
    let proof = Presentation::encode_proof(&response, &signature.try_into().unwrap());
    Presentation::parse(&[bearer.as_bytes()], &[proof.as_bytes()]).unwrap()
}

fn delegable() -> Vec<String> {
    let mut lines = object();
    lines.push(r#"blob_delegate("1")"#.into());
    lines.push(format!(r#"blob_parent("{GRANDPARENT}")"#));
    lines
}

fn regrant(token: &Biscuit, ask: &Ask, ledger: &Ledger) -> Result<Regrant, Denial> {
    regrant_as(&holder(2), token, ask, ledger)
}

fn regrant_as(
    signer: &SoftwareSigner,
    token: &Biscuit,
    ask: &Ask,
    ledger: &Ledger,
) -> Result<Regrant, Denial> {
    let verifier = verifier();
    let token = token.to_vec().unwrap();
    let issued = verifier.issue_challenge(&binding(), NOW).unwrap();
    let message = ask.proof(&token, &issued).signing_bytes();
    verifier.qualify_regrant(
        &ask.request(&binding()),
        &present(&token, signer, &issued, &message),
        ledger,
        &keys(1),
    )
}

/// A read of the child by `seed`, signing the scope the child should have.
fn child_read(child: &Regrant, ask: &Ask, seed: u8, interval: Range<u64>) -> Attempt {
    let token = Biscuit::from(&child.token, keys(1).public()).unwrap();
    let mut attempt = Attempt::new(&token).select(interval);
    attempt.token = child.token.clone();
    attempt.signer = holder(seed);
    attempt.scope = ask.scope();
    attempt.root = ask.root;
    attempt
}

#[test]
fn the_recipient_can_read_exactly_the_child() {
    let ledger = Ledger::new();
    let token = mint(&delegable());
    let child = regrant(&token, &ask(), &ledger).unwrap();
    let read = child_read(&child, &ask(), 3, 100..200).run().unwrap();
    let record = &child.registration;
    assert_eq!(read.grant_id, record.grant_id);
    assert_ne!(read.grant_id, PARENT);
    assert_eq!(read.parent_grant_id.as_deref(), Some(PARENT));
    assert_eq!(read.scope_digest, record.scope_digest);
    assert_eq!((read.budget, read.expires_at), (1000, NOW + 500));
    assert_eq!(record.holder, fingerprint(&holder(3)));
    assert_eq!(record.parent.holder, fingerprint(&holder(2)));
    assert_eq!(record.parent.parent_grant_id.as_deref(), Some(GRANDPARENT));
    assert_eq!(
        record.parent.token_identity,
        token_identity(&token.to_vec().unwrap())
    );
    assert_eq!(ledger.books.lock().unwrap().audit.last(), Some(record));
    assert_eq!(ledger.children(), 1);
    assert_eq!(format!("{child:?}"), "Regrant { .. }");
    assert_eq!(format!("{record:?}"), "ChildRegistration { .. }");

    assert_eq!(
        child_read(&child, &ask(), 2, 100..200).run().unwrap_err(),
        Denial::Holder
    );
    for outside in [99..200, 100..201, 0..16384] {
        assert_eq!(
            child_read(&child, &ask(), 3, outside).run().unwrap_err(),
            Denial::Scope
        );
    }
    // The parent still works for its own holder.
    let mut parent = Attempt::new(&token);
    parent.scope.may_delegate = true;
    parent.run().unwrap();
}

#[test]
fn regrant_bytes_match_an_independent_encoder() {
    // Assembled by hand from the D5 array.
    let proof = RegrantProof {
        token_identity: [1; 32],
        nonce: [2; 32],
        service_id: SERVICE,
        session_id: [3; 32],
        scope_digest: [4; 32],
        root: ROOT,
        length: LENGTH,
        interval: 0..16384,
        budget: BUDGET,
        expires_at: EXP,
        epoch: EPOCH,
        recipient: [5; 32],
    };
    let bytes = |value: u8| format!("5820{}", hex::encode([value; 32]));
    let expected = [
        "93",
        "736d6a6f6c6e69722f626c6f622d7573652f7631",
        "6570726f6f66",
        &bytes(1),
        &bytes(2),
        "736d6a6f6c6e69722d626c6f622d686f6c646572",
        "66646f6f722d31",
        &bytes(3),
        &bytes(4),
        "6772656772616e74", // regrant
        "66495353554552",   // ISSUER
        "656772616e74",     // grant
        &bytes(7),
        "199c40",
        "00",
        "194000",
        "1a000f4240",
        "1a001e8480",
        "03",
        &bytes(5),
    ]
    .concat();
    assert_eq!(hex::encode(proof.signing_bytes()), expected);
}

#[test]
fn every_requested_field_is_signed() {
    let token = mint(&delegable()).to_vec().unwrap();
    let changes: [fn(&mut Ask); 5] = [
        |a| a.recipient = raw_fingerprint(4),
        |a| a.interval = 100..199,
        |a| a.budget -= 1,
        |a| a.expires_at -= 1,
        |a| a.interval = 32768..40000,
    ];
    for change in changes {
        let (verifier, ledger) = (verifier(), Ledger::new());
        let issued = verifier.issue_challenge(&binding(), NOW).unwrap();
        let message = ask().proof(&token, &issued).signing_bytes();
        let mut sent = ask();
        change(&mut sent);
        let presentation = present(&token, &holder(2), &issued, &message);
        let run = |ask: &Ask| {
            verifier.qualify_regrant(&ask.request(&binding()), &presentation, &ledger, &keys(1))
        };
        assert_eq!(run(&sent).unwrap_err(), Denial::Signature);
        // The failure spent the challenge, even for the honest request.
        assert_eq!(run(&ask()).unwrap_err(), Denial::Challenge);
        assert_eq!(ledger.children(), 0);
    }
}

#[test]
fn a_proof_names_its_parent_token_session_and_action() {
    let token = mint(&delegable());
    let bytes = token.to_vec().unwrap();
    let narrowed = append(&token, "check if request_budget($b), $b <= 5000;");
    let alter: [&dyn Fn(&mut RegrantProof<'_>); 4] = [
        &|p| p.token_identity = token_identity(&narrowed.to_vec().unwrap()),
        &|p| p.session_id = [0; 32],
        &|p| p.nonce = [0; 32],
        &|p| p.scope_digest = object_scope().digest(),
    ];
    for change in alter {
        let (verifier, ledger) = (verifier(), Ledger::new());
        let issued = verifier.issue_challenge(&binding(), NOW).unwrap();
        let mut proof = ask().proof(&bytes, &issued);
        change(&mut proof);
        let presentation = present(&bytes, &holder(2), &issued, &proof.signing_bytes());
        assert_eq!(
            verifier
                .qualify_regrant(&ask().request(&binding()), &presentation, &ledger, &keys(1))
                .unwrap_err(),
            Denial::Signature
        );
        assert_eq!(ledger.children(), 0);
    }

    // A read proof for the same bytes is not consent to a regrant.
    let (verifier, ledger) = (verifier(), Ledger::new());
    let mut read = Attempt::new(&token).select(100..200);
    read.scope = ask().scope();
    let issued = verifier.issue_challenge(&binding(), NOW).unwrap();
    assert_eq!(
        verifier
            .qualify_regrant(
                &ask().request(&binding()),
                &read.present(&issued),
                &ledger,
                &keys(1)
            )
            .unwrap_err(),
        Denial::Signature
    );
    // Nor the reverse.
    let mut read = Attempt::new(&token).select(100..200);
    read.scope.may_delegate = true;
    let issued = verifier.issue_challenge(&binding(), NOW).unwrap();
    let message = ask().proof(&bytes, &issued).signing_bytes();
    assert_eq!(
        read.verify(&verifier, &present(&bytes, &holder(2), &issued, &message))
            .unwrap_err(),
        Denial::Signature
    );
}

#[test]
fn a_request_works_once_and_on_its_own_session() {
    let (verifier, ledger) = (verifier(), Ledger::new());
    let token = mint(&delegable()).to_vec().unwrap();
    let issued = verifier.issue_challenge(&binding(), NOW).unwrap();
    let message = ask().proof(&token, &issued).signing_bytes();
    let presentation = present(&token, &holder(2), &issued, &message);
    let run = |binding: &SessionBinding| {
        verifier.qualify_regrant(&ask().request(binding), &presentation, &ledger, &keys(1))
    };
    assert_eq!(
        run(&SessionBinding::new([44; 32])).unwrap_err(),
        Denial::Session
    );
    run(&binding()).unwrap();
    assert_eq!(run(&binding()).unwrap_err(), Denial::Challenge);
    assert_eq!(ledger.children(), 1);
}

#[test]
fn a_nonce_replayed_after_a_restart_registers_nothing() {
    let ledger = Ledger::new();
    let token = mint(&delegable()).to_vec().unwrap();
    let run = || {
        // A new verifier has forgotten the spent challenge.
        let verifier = verifier();
        let issued = verifier
            .issue_fixed(&binding(), NOW, NONCE, SESSION)
            .unwrap();
        let message = ask().proof(&token, &issued).signing_bytes();
        let presentation = present(&token, &holder(2), &issued, &message);
        verifier.qualify_regrant(&ask().request(&binding()), &presentation, &ledger, &keys(1))
    };
    run().unwrap();
    assert_eq!(run().unwrap_err(), Denial::Lineage);
    assert_eq!(ledger.children(), 1);
}

#[test]
fn delegation_needs_permission() {
    let ledger = Ledger::new();
    assert_eq!(
        regrant(&mint(&object()), &ask(), &ledger).unwrap_err(),
        Denial::Operation
    );
    // A read-only token gave delegation up. A regrant-only token cannot read,
    // so a readable child would exceed it.
    for operation in ["read", "regrant"] {
        let token = append(
            &mint(&delegable()),
            &format!(r#"check if request_op("{operation}");"#),
        );
        assert_eq!(
            regrant(&token, &ask(), &ledger).unwrap_err(),
            Denial::Operation
        );
    }
    assert_eq!(ledger.children(), 0);
}

#[test]
fn a_child_cannot_delegate() {
    let ledger = Ledger::new();
    let child = regrant(&mint(&delegable()), &ask(), &ledger).unwrap();
    let token = Biscuit::from(&child.token, keys(1).public()).unwrap();
    let mut next = ask();
    next.recipient = raw_fingerprint(4);
    assert_eq!(
        regrant_as(&holder(3), &token, &next, &ledger).unwrap_err(),
        Denial::Operation
    );
    assert_eq!(ledger.children(), 1);
}

#[test]
fn only_the_current_holder_can_ask() {
    let (ledger, token) = (Ledger::new(), mint(&delegable()));
    // Including the recipient itself.
    for seed in [3, 4] {
        assert_eq!(
            regrant_as(&holder(seed), &token, &ask(), &ledger).unwrap_err(),
            Denial::Holder
        );
    }
    let pq = holder(2).with_ml_dsa_65().unwrap();
    assert_eq!(
        regrant_as(&pq, &token, &ask(), &ledger).unwrap_err(),
        Denial::Response
    );
    let mut own = ask();
    own.recipient = raw_fingerprint(2);
    assert_eq!(
        regrant(&token, &own, &ledger).unwrap_err(),
        Denial::Recipient
    );
    assert_eq!(ledger.children(), 0);
}

#[test]
fn a_later_holder_check_blocks_the_handoff() {
    let ledger = Ledger::new();
    // Naming the parent excludes the recipient, and the reverse.
    for seed in [2, 3] {
        let check = holder_check(&fingerprint(&holder(seed))) + ";";
        let token = append(&mint(&delegable()), &check);
        assert_eq!(
            regrant(&token, &ask(), &ledger).unwrap_err(),
            Denial::Holder
        );
    }
    assert_eq!(ledger.children(), 0);
}

#[test]
fn unsupported_datalog_blocks_the_handoff() {
    let ledger = Ledger::new();
    for code in [
        "check if true;",
        r#"check if request_unknown("x");"#,
        r#"check if request_op("regrant") or request_op("read");"#,
        r#"reject if request_op("read");"#,
        r#"blob_delegate("1");"#,
        r#"request_op("regrant") <- request_time($t);"#,
    ] {
        assert_eq!(
            regrant(&append(&mint(&delegable()), code), &ask(), &ledger).unwrap_err(),
            Denial::UnsupportedRestriction,
            "{code}"
        );
    }
    assert_eq!(ledger.children(), 0);
}

#[test]
fn a_child_cannot_exceed_any_parent_limit() {
    let ledger = Ledger::new();
    let code = format!(
        r#"check if request_budget($b), $b <= 1000;
        check if request_time($t), $t < {};
        check if request_interval($s, $e), $s >= 100, $e <= 200;
        check if request_target($t), {{"{}"}}.contains($t);"#,
        NOW + 500,
        b58(ROOT)
    );
    let token = append(&mint(&delegable()), &code);
    let changes: [fn(&mut Ask); 10] = [
        |a| a.budget = 1001,
        |a| a.budget = 0,
        |a| a.budget = u64::MAX,
        |a| a.expires_at = NOW + 501,
        |a| a.expires_at = NOW,
        |a| a.interval = 99..200,
        |a| a.interval = 100..201,
        |a| a.interval = 150..150,
        |a| a.interval = 32768..40000,
        |a| a.root = OTHER,
    ];
    for change in changes {
        let mut wider = ask();
        change(&mut wider);
        assert_eq!(regrant(&token, &wider, &ledger).unwrap_err(), Denial::Scope);
    }
    assert_eq!(ledger.children(), 0);

    // The exact limits fit, and the parent's checks travel with the child.
    let child = regrant(&token, &ask(), &ledger).unwrap();
    let minted = Biscuit::from(&child.token, keys(1).public()).unwrap();
    assert_eq!(minted.block_count(), 2);
    assert_eq!(
        minted.print_block_source(1).unwrap(),
        token.print_block_source(1).unwrap()
    );
    child_read(&child, &ask(), 3, 100..200).run().unwrap();
}

#[test]
fn a_child_budget_must_fit_what_is_left() {
    let token = append(
        &mint(&delegable()),
        "check if request_budget($b), $b <= 5000;",
    );
    // The attenuated ceiling counts spend that happened before it was added.
    let ledger = Ledger::new();
    ledger.edit(PARENT, |row| row.used = 4001);
    assert_eq!(
        regrant(&token, &ask(), &ledger).unwrap_err(),
        Denial::Lineage
    );
    ledger.edit(PARENT, |row| row.used = 4000);
    let child = regrant(&token, &ask(), &ledger).unwrap();
    // The parent account cannot pass the attenuated ceiling through the child.
    let mut books = ledger.books.lock().unwrap();
    books.reserve(PARENT, 600).unwrap();
    assert!(books.reserve(&child.registration.grant_id, 401).is_none());
    books.reserve(&child.registration.grant_id, 400).unwrap();
    assert_eq!(books.grants[PARENT].used, 5000);
    drop(books);

    let ledger = Ledger::new();
    ledger.edit(GRANDPARENT, |row| row.used = BUDGET - 999);
    assert_eq!(
        regrant(&token, &ask(), &ledger).unwrap_err(),
        Denial::Lineage
    );
    assert_eq!(ledger.children(), 0);
}

#[test]
fn lineage_and_epoch_fail_closed() {
    let token = mint(&delegable());
    let breaks: [fn(&Ledger); 6] = [
        |l| l.edit(PARENT, |row| row.revoked = true),
        |l| l.edit(GRANDPARENT, |row| row.revoked = true),
        |l| l.edit(GRANDPARENT, |row| row.expires_at = NOW),
        |l| l.edit(GRANDPARENT, |row| row.parent = Some(PARENT.into())),
        |l| l.edit(PARENT, |row| row.parent = None),
        |l| {
            l.books.lock().unwrap().grants.remove(GRANDPARENT);
        },
    ];
    for damage in breaks {
        let ledger = Ledger::new();
        damage(&ledger);
        assert_eq!(
            regrant(&token, &ask(), &ledger).unwrap_err(),
            Denial::Lineage
        );
        assert_eq!(ledger.children(), 0);
    }
    for epoch in [None, Some(EPOCH + 1)] {
        let mut ledger = Ledger::new();
        ledger.epoch = epoch;
        assert_eq!(regrant(&token, &ask(), &ledger).unwrap_err(), Denial::Epoch);
    }
    let mut lines = delegable();
    lines[8] = format!("blob_exp({NOW})");
    assert_eq!(
        regrant(&mint(&lines), &ask(), &Ledger::new()).unwrap_err(),
        Denial::Expired
    );
}

#[test]
fn revoking_an_ancestor_stops_the_child() {
    let ledger = Ledger::new();
    let child = regrant(&mint(&delegable()), &ask(), &ledger).unwrap();
    let id = &child.registration.grant_id;
    ledger.books.lock().unwrap().reserve(id, 1).unwrap();
    ledger.edit(GRANDPARENT, |row| row.revoked = true);
    assert!(ledger.books.lock().unwrap().reserve(id, 1).is_none());
}

#[test]
fn a_manifest_parent_yields_one_member() {
    let mut lines = statements(&[&format!(
        r#"blob_manifest("{}")"#,
        hex::encode(manifest().digest())
    )]);
    lines.push(r#"blob_delegate("1")"#.into());
    lines.push(format!(r#"blob_parent("{GRANDPARENT}")"#));
    let token = mint(&lines);
    let mut ledger = Ledger::new();
    let member = Ask {
        root: OTHER,
        length: 100,
        interval: 10..90,
        ..ask()
    };
    assert_eq!(
        regrant(&token, &member, &ledger).unwrap_err(),
        Denial::Manifest
    );
    ledger.manifest = Some(manifest().to_bytes());
    let child = regrant(&token, &member, &ledger).unwrap();
    child_read(&child, &member, 3, 10..90).run().unwrap();
    let mut elsewhere = child_read(&child, &member, 3, 10..90);
    elsewhere.root = ROOT;
    assert_eq!(elsewhere.run().unwrap_err(), Denial::Scope);
}

#[test]
fn an_empty_object_can_be_regranted() {
    let mut lines = statements(&[
        &format!(r#"blob_root("{}")"#, b58(ROOT)),
        "blob_len(0)",
        "blob_interval(0, 0)",
    ]);
    lines.push(r#"blob_delegate("1")"#.into());
    lines.push(format!(r#"blob_parent("{GRANDPARENT}")"#));
    let empty = Ask {
        length: 0,
        interval: 0..0,
        ..ask()
    };
    let child = regrant(&mint(&lines), &empty, &Ledger::new()).unwrap();
    child_read(&child, &empty, 3, 0..0).run().unwrap();
}

#[test]
fn only_the_parents_issuer_key_signs_and_only_when_adopted() {
    let token = mint(&delegable()).to_vec().unwrap();
    let ledger = Ledger::new();
    let both = vec![mapped(&keys(1), NAMESPACE), mapped(&keys(11), NAMESPACE)];
    let verifier = verifier_with(both.clone());
    let issued = verifier.issue_challenge(&binding(), NOW).unwrap();
    let message = ask().proof(&token, &issued).signing_bytes();
    let presentation = present(&token, &holder(2), &issued, &message);
    // The other key is trusted here too, but it did not sign the parent.
    assert_eq!(
        verifier
            .qualify_regrant(
                &ask().request(&binding()),
                &presentation,
                &ledger,
                &keys(11)
            )
            .unwrap_err(),
        Denial::Issuer
    );
    let unadopted = Verifier::new(Config {
        adoption: Adoption::default(),
        service_id: SERVICE.into(),
        issuers: both,
    })
    .unwrap();
    assert_eq!(
        unadopted
            .qualify_regrant(&ask().request(&binding()), &presentation, &ledger, &keys(1))
            .unwrap_err(),
        Denial::Unadopted
    );
    assert_eq!(ledger.children(), 0);
}
