// SPDX-License-Identifier: AGPL-3.0-or-later
#![cfg(feature = "qualification")]
mod common;
use common::*;
use identikey_auth::{Challenge, Signer};
use identikey_capability::encode_bearer;
use mjolnir_blob_auth::{
    token_identity, Member, Presentation, RegrantHost, RegrantProof, RegrantRequest, Resource,
};
use mjolnir_blob_ledger::Ledger;
use mjolnir_blob_private::{issuer::IssuerState, NoManifests};
use std::sync::Arc;

#[tokio::test]
async fn signed_handoff_and_parent_revocation_cross_the_sqlite_boundary() {
    let world = World::new(16384);
    let mut spec = world.spec();
    spec.budget = 100;
    world.issue(&spec);
    let parent = world.build_token(&spec, None, true);
    let scope = mjolnir_blob_auth::Scope {
        resource: Resource::Object(
            Member::new(
                world.store.root,
                world.len(),
                std::iter::once(0..64).collect(),
            )
            .unwrap(),
        ),
        budget: 60,
        may_delegate: false,
        ..parent.scope.clone()
    };
    let binding = binding();
    let issued = world.verifier.issue_challenge(&binding, NOW).unwrap();
    let challenge = Challenge::from_bytes(&issued.challenge).unwrap();
    let recipient = hex::decode(fingerprint(6)).unwrap().try_into().unwrap();
    let proof = RegrantProof {
        token_identity: token_identity(&parent.bytes),
        nonce: challenge.nonce.clone().try_into().unwrap(),
        service_id: &scope.service_id,
        session_id: issued.session_id,
        scope_digest: scope.digest(),
        root: world.store.root,
        length: world.len(),
        interval: 0..64,
        budget: 60,
        expires_at: EXP,
        epoch: EPOCH,
        recipient,
    };
    let signature = signer(2).sign_classical(&proof.signing_bytes()).unwrap();
    let field = Presentation::encode_proof(
        &signer(2).respond(&challenge).unwrap(),
        &signature.bytes.try_into().unwrap(),
    );
    let auth = format!("Bearer {}", encode_bearer(&parent.bytes));
    let presentation = Presentation::parse(&[auth.as_bytes()], &[field.as_bytes()]).unwrap();
    let request = RegrantRequest {
        namespace: &scope.namespace,
        binding: &binding,
        now: NOW,
        root: world.store.root,
        interval: 0..64,
        budget: 60,
        expires_at: EXP,
        recipient,
    };
    let path = world.dir.path().canonicalize().unwrap().join("ledger");
    let issuer = || {
        IssuerState::new(
            Ledger::open_existing(&path).unwrap(),
            world.clock.clone(),
            Arc::new(NoManifests),
        )
    };
    let child = world
        .verifier
        .qualify_regrant(&request, &presentation, &issuer(), &keys(1))
        .unwrap();
    assert!(issuer().register_child(&child.registration).is_none());
    assert!(world
        .verifier
        .qualify_regrant(&request, &presentation, &issuer(), &keys(1))
        .is_err());
    let token = Token {
        bytes: child.token,
        scope,
    };
    let read = |end| Call {
        holder: 6,
        ..world.raw(&token, 0..end)
    };
    let res = world.call(&read(50)).await;
    assert_eq!(res.status(), 206);
    assert_eq!(bytes(res).await.len(), 50);
    world.settled(9, 50).await;
    assert_eq!(world.call(&read(11)).await.status(), 404);
    world.admin.lock().unwrap().revoke(&grant_key(9)).unwrap();
    assert_eq!(world.call(&read(1)).await.status(), 404);
    assert_eq!(world.store.count("raw"), 1);
}
