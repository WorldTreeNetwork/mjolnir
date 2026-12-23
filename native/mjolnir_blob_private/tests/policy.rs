// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! Which requests are allowed, what they return and what they cost.

#![allow(clippy::single_range_in_vec_init)]

mod common;

use std::sync::atomic::Ordering::SeqCst;

use axum::{body::Body, http::Request};
use common::*;
use mjolnir_blob_auth::{
    Adoption, Config, Member, Method, Representation, Resource, SessionBinding,
};
use mjolnir_blob_transfer::{decode_range, GroupSink, Pin, SinkReject};

/// Nine groups, the last one short.
const LEN: usize = 8 * GROUP as usize + 100;

struct Collect(Vec<(u64, Vec<u8>)>);

impl GroupSink for Collect {
    fn write_group(&mut self, offset: u64, group: &[u8]) -> Result<(), SinkReject> {
        self.0.push((offset, group.to_vec()));
        Ok(())
    }
}

async fn assert_missing(world: &World, request: Request<Body>) {
    let absent = world.send(Request::new(Body::empty())).await;
    let refused = world.send(request).await;
    assert_eq!(refused.status(), 404);
    assert_eq!(seen(refused).await, seen(absent).await);
}

#[tokio::test]
async fn the_unadopted_default_denies_before_any_state_is_read() {
    // Signed under an adopted twin, so only adoption is missing.
    let adopted = World::new(LEN);
    let token = adopted.issue(&adopted.spec());
    for config in [Config::default(), config(Adoption::default())] {
        let world = World::with(LEN, config);
        world.issue(&world.spec());
        assert!(world.verifier.issue_challenge(&binding(), NOW).is_err());
        for call in [
            adopted.raw(&token, 0..adopted.len()),
            adopted.proof(&token, 0..GROUP),
        ] {
            assert_missing(&world, adopted.request(&call)).await;
        }
        assert!(world.store.untouched());
        let leases: i64 = world
            .sql()
            .query_row("SELECT count(*) FROM leases", [], |row| row.get(0))
            .unwrap();
        assert_eq!(leases, 0);
    }
}

#[tokio::test]
async fn a_raw_read_returns_and_charges_the_exact_slice() {
    let world = World::new(LEN);
    let token = world.issue(&world.spec());
    let part = world.call(&world.raw(&token, 5..70_000)).await;
    assert_eq!(part.status(), 206);
    assert_eq!(part.headers()["content-length"], "69995");
    assert_eq!(
        part.headers()["content-range"],
        format!("bytes 5-69999/{LEN}")
    );
    assert_eq!(
        part.headers()["cache-control"],
        "private, no-store, no-transform"
    );
    assert_eq!(part.headers()["referrer-policy"], "no-referrer");
    assert_eq!(bytes(part).await, world.store.object[5..70_000]);
    world.settled(9, 69_995).await;

    let whole = world.call(&world.raw(&token, 0..world.len())).await;
    assert_eq!(whole.status(), 200);
    assert_eq!(bytes(whole).await, world.store.object);
    world.settled(9, 69_995 + world.len()).await;
    assert_eq!(world.completions(), ["delivered", "delivered"]);
    assert_eq!(
        *world.store.reads.lock().unwrap(),
        [("raw", 5..70_000), ("raw", 0..world.len())]
    );
}

#[tokio::test]
async fn a_proof_decodes_and_charges_every_parent_pair() {
    let world = World::new(LEN);
    let token = world.issue(&world.spec());
    let mut charged = 0;
    for interval in [
        0..GROUP,
        3 * GROUP..6 * GROUP,
        8 * GROUP..LEN as u64,
        0..LEN as u64,
    ] {
        let response = world.call(&world.proof(&token, interval.clone())).await;
        assert_eq!(response.status(), 200);
        let declared: u64 = response.headers()["content-length"]
            .to_str()
            .unwrap()
            .parse()
            .unwrap();
        let body = bytes(response).await;
        assert_eq!(body.len() as u64, declared);
        assert!(declared > interval.end - interval.start);

        let pin = Pin {
            root: world.store.root,
            len: world.len(),
        };
        let mut groups = Collect(Vec::new());
        decode_range(&pin, interval.start, interval.end, &body[..], &mut groups).unwrap();
        assert_eq!(groups.0[0].0, interval.start);
        let data: Vec<u8> = groups.0.into_iter().flat_map(|(_, group)| group).collect();
        assert_eq!(
            data,
            world.store.object[interval.start as usize..interval.end as usize]
        );

        charged += declared;
        world.settled(9, charged).await;
    }
}

#[tokio::test]
async fn responses_without_a_body_cost_nothing_and_read_no_object_bytes() {
    let world = World::new(LEN);
    let token = world.issue(&world.spec());
    let all = 0..world.len();
    let etag = format!("\"b3-{}\"", bs58::encode(world.store.root).into_string());

    let mut head = world.raw(&token, all.clone());
    head.method = Method::Head;
    let mut unmodified = world.raw(&token, all.clone());
    unmodified.headers.push(("if-none-match", etag));
    let mut failed = world.raw(&token, all.clone());
    failed.headers.push(("if-match", "\"other\"".into()));
    let mut past_end = world.raw(&token, all.clone());
    past_end.headers.push(("range", format!("bytes={LEN}-")));
    for (call, status) in [
        (head, 200),
        (unmodified, 304),
        (failed, 412),
        (past_end, 416),
    ] {
        assert_eq!(world.call(&call).await.status(), status);
    }
    assert!(world.store.untouched());

    let mut proof = world.proof(&token, 0..GROUP);
    proof.method = Method::Head;
    assert_eq!(world.call(&proof).await.status(), 200);
    assert_eq!(
        (world.store.count("index"), world.store.count("blob")),
        (1, 0)
    );

    let account = world.account(9);
    assert_eq!((account.charged, account.outstanding), (0, 0));
    assert!(world.completions().is_empty());
}

#[tokio::test]
async fn an_empty_object_needs_no_reservation() {
    let world = World::new(0);
    let token = world.issue(&world.spec());
    for call in [world.raw(&token, 0..0), world.proof(&token, 0..0)] {
        let response = world.call(&call).await;
        assert_eq!(response.status(), 200);
        assert!(bytes(response).await.is_empty());
    }
    assert!(world.store.untouched());
    assert_eq!(world.account(9).charged, 0);
}

#[tokio::test]
async fn credentials_and_sessions_that_do_not_match_look_like_a_missing_object() {
    let world = World::new(LEN);
    let token = world.issue(&world.spec());
    let all = 0..world.len();
    let call = world.raw(&token, all.clone());

    let bare = Request::builder().uri(world.uri(Representation::Raw));
    assert_missing(
        &world,
        bare.extension(binding()).body(Body::empty()).unwrap(),
    )
    .await;

    let mut stranger = world.raw(&token, all.clone());
    stranger.holder = 7;
    assert_missing(&world, world.request(&stranger)).await;

    let mut unbound = world.request(&call);
    unbound.extensions_mut().remove::<SessionBinding>();
    assert_missing(&world, unbound).await;

    let mut moved = world.request(&call);
    moved.extensions_mut().insert(SessionBinding::new([44; 32]));
    assert_missing(&world, moved).await;

    let mut share = world.request(&call);
    let handle = format!("Bearer share:{}", "ab".repeat(32));
    share
        .headers_mut()
        .insert("authorization", handle.parse().unwrap());
    assert_missing(&world, share).await;

    let mut in_url = world.request(&call);
    let credential = in_url.headers_mut().remove("authorization").unwrap();
    let query = credential
        .to_str()
        .unwrap()
        .replace("Bearer ", "")
        .replace('+', "%2B");
    let uri = format!("{}?access_token={query}", world.uri(Representation::Raw));
    *in_url.uri_mut() = uri.parse().unwrap();
    assert_missing(&world, in_url).await;

    let mut cookie = world.request(&call);
    cookie
        .headers_mut()
        .insert("cookie", "session=extra".parse().unwrap());
    assert_missing(&world, cookie).await;

    let mut alternate = world.request(&call);
    *alternate.uri_mut() = format!("{}?access_token=extra", alternate.uri())
        .parse()
        .unwrap();
    assert_missing(&world, alternate).await;

    let mut proof = world.request(&world.proof(&token, 0..GROUP));
    *proof.uri_mut() = format!("{}&access_token=extra", proof.uri())
        .parse()
        .unwrap();
    assert_missing(&world, proof).await;

    let mut twice = world.request(&call);
    let credential = twice.headers()["authorization"].clone();
    twice.headers_mut().append("authorization", credential);
    assert_missing(&world, twice).await;

    // A proof signed for GET does not open HEAD.
    let mut head = world.request(&call);
    *head.method_mut() = "HEAD".parse().unwrap();
    assert_eq!(world.send(head).await.status(), 404);

    let mut post = world.request(&call);
    *post.method_mut() = "POST".parse().unwrap();
    assert_eq!(world.send(post).await.status(), 405);
    assert!(world.store.untouched());
}

#[tokio::test]
async fn a_presentation_is_good_for_one_response() {
    let world = World::new(LEN);
    let token = world.issue(&world.spec());
    let request = world.request(&world.raw(&token, 0..10));
    let mut replay = Request::new(Body::empty());
    *replay.uri_mut() = request.uri().clone();
    *replay.headers_mut() = request.headers().clone();
    replay.extensions_mut().insert(binding());
    assert_eq!(world.send(request).await.status(), 206);
    world.settled(9, 10).await;
    assert_missing(&world, replay).await;
    assert_eq!(world.store.count("raw"), 1);
}

#[tokio::test]
async fn bytes_beside_the_grant_never_leave() {
    let world = World::new(LEN);
    let mut spec = world.spec();
    spec.intervals = vec![0..GROUP, 4 * GROUP..5 * GROUP];
    let token = world.issue(&spec);

    let mut fallback = world.raw(&token, 0..GROUP);
    fallback.headers.push(("if-range", "\"other\"".into()));
    let mut fallback_signed = world.raw(&token, 0..GROUP);
    fallback_signed
        .headers
        .push(("if-range", "\"other\"".into()));
    fallback_signed.interval = 0..world.len();
    let mut past_end = world.raw(&token, 0..world.len());
    past_end.headers.push(("range", format!("bytes={LEN}-")));
    let mut head = world.raw(&token, 0..world.len());
    head.method = Method::Head;
    // The query differs from what the client signed.
    let mut swapped = world.proof(&token, 4 * GROUP..5 * GROUP);
    swapped.interval = 0..GROUP;
    for call in [
        world.raw(&token, 0..GROUP + 1),
        world.raw(&token, 0..5 * GROUP),
        world.raw(&token, 0..world.len()),
        fallback,
        fallback_signed,
        past_end,
        world.proof(&token, 0..2 * GROUP),
        swapped,
    ] {
        assert_missing(&world, world.request(&call)).await;
    }
    assert_eq!(world.call(&head).await.status(), 404);
    assert!(world.store.untouched());
    assert_eq!(world.account(9).charged, 0);

    // The second allowed group proves alone.
    let allowed = world.call(&world.proof(&token, 4 * GROUP..5 * GROUP)).await;
    assert_eq!(allowed.status(), 200);
    bytes(allowed).await;
    let reads = world.store.reads.lock().unwrap().clone();
    let blobs: Vec<_> = reads
        .into_iter()
        .filter(|(kind, _)| *kind == "blob")
        .collect();
    assert_eq!(blobs, [("blob", 4 * GROUP..5 * GROUP)]);
}

#[tokio::test]
async fn a_wrong_proof_length_is_reported_only_inside_the_grant() {
    let world = World::new(LEN);
    let token = world.issue(&world.spec());
    let mut call = world.proof(&token, 0..GROUP);
    call.query = format!("?length={}&start=0&end={GROUP}", LEN + 1);
    assert_eq!(world.call(&call).await.status(), 409);
    let narrow = world.attenuate(
        &token,
        &format!(
            "check if request_interval($s, $e), $s >= {GROUP}, $e <= {}",
            2 * GROUP
        ),
        |scope| {
            let member = Member::new(world.store.root, LEN as u64, vec![GROUP..2 * GROUP]);
            scope.resource = Resource::Object(member.unwrap());
        },
    );
    call.token = &narrow;
    assert_missing(&world, world.request(&call)).await;
    assert!(world.store.untouched());
    assert_eq!(world.account(9).charged, 0);
}

#[tokio::test]
async fn proof_overhead_that_does_not_fit_stops_before_the_index() {
    let world = World::new(2 * GROUP as usize);
    let mut spec = world.spec();
    spec.budget = GROUP + 63;
    let short = world.issue(&spec);
    assert_missing(&world, world.request(&world.proof(&short, 0..GROUP))).await;
    assert!(world.store.untouched());
    assert_eq!(world.account(9).charged, 0);

    (spec.id, spec.budget) = (10, GROUP + 64);
    let exact = world.issue(&spec);
    let response = world.call(&world.proof(&exact, 0..GROUP)).await;
    assert_eq!(bytes(response).await.len() as u64, GROUP + 64);
    world.settled(10, GROUP + 64).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_reads_cannot_spend_the_same_bytes() {
    let world = World::new(LEN);
    let mut spec = world.spec();
    spec.budget = 100;
    let token = world.issue(&spec);
    let first = world.request(&world.raw(&token, 0..60));
    let second = world.request(&world.raw(&token, 40..100));
    let (first, second) = tokio::join!(world.send(first), world.send(second));
    let mut statuses = [first.status().as_u16(), second.status().as_u16()];
    statuses.sort();
    assert_eq!(statuses, [206, 404]);
    assert_eq!(world.store.count("raw"), 1);
    // Dropping an unread body still charges it.
    drop((first, second));
    world.settled(9, 60).await;
}

#[tokio::test]
async fn attenuation_shares_the_counter_and_applies_its_own_ceiling() {
    let world = World::new(LEN);
    let token = world.issue(&world.spec());
    bytes(world.call(&world.raw(&token, 0..90)).await).await;
    world.settled(9, 90).await;
    let lowered = world.attenuate(&token, "check if request_budget($b), $b <= 100", |scope| {
        scope.budget = 100
    });
    assert_missing(&world, world.request(&world.raw(&lowered, 0..11))).await;
    assert_eq!(world.store.count("raw"), 1);
    assert_eq!(
        bytes(world.call(&world.raw(&lowered, 0..10)).await)
            .await
            .len(),
        10
    );
    world.settled(9, 100).await;
}

#[tokio::test]
async fn a_child_spends_and_falls_with_its_parent() {
    let world = World::new(LEN);
    let mut spec = world.spec();
    spec.budget = 100;
    world.issue(&spec);
    let child = Spec {
        id: 10,
        parent: Some(9),
        holder: 6,
        ..spec
    };
    let token = world.issue(&child);
    let read = |range| Call {
        holder: 6,
        ..world.raw(&token, range)
    };
    bytes(world.call(&read(0..70)).await).await;
    world.settled(10, 70).await;
    world.settled(9, 70).await;
    assert_missing(&world, world.request(&read(0..31))).await;
    world.admin.lock().unwrap().revoke(&grant_key(9)).unwrap();
    assert_missing(&world, world.request(&read(0..1))).await;
    assert_eq!(world.store.count("raw"), 1);
}

#[tokio::test]
async fn lineage_must_match_the_register() {
    let world = World::new(LEN);
    let spec = world.spec();
    world.issue(&spec);
    let child = Spec {
        id: 10,
        parent: Some(9),
        ..spec.clone()
    };
    world.issue(&child);
    // Same grant id, signed as a root, or with another parent.
    for parent in [None, Some(11)] {
        let token = world.mint(&Spec {
            parent,
            ..child.clone()
        });
        assert_missing(&world, world.request(&world.raw(&token, 0..1))).await;
    }
    // Signed but never registered.
    let token = world.mint(&Spec {
        id: 12,
        ..spec.clone()
    });
    assert_missing(&world, world.request(&world.raw(&token, 0..1))).await;
    assert!(world.store.untouched());
}

#[tokio::test]
async fn stale_authority_denies_the_next_read() {
    let world = World::new(LEN);
    let mut spec = world.spec();
    // Inside the challenge window, so only the grant is out of date.
    spec.expires_at = NOW + 10;
    let token = world.issue(&spec);
    let read = || world.request(&world.raw(&token, 0..1));
    world.clock.0.store(NOW + 10, SeqCst);
    assert_missing(&world, read()).await;
    world.clock.0.store(NOW, SeqCst);

    let writer = world.sql();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert_missing(&world, read()).await;
    writer.execute_batch("ROLLBACK").unwrap();
    assert!(world.store.untouched());

    assert_eq!(world.call(&world.raw(&token, 0..1)).await.status(), 206);
    let key = grant_key(9);
    let next = EPOCH as i64 + 1;
    world
        .admin
        .lock()
        .unwrap()
        .set_epoch(&key.issuer, &key.namespace, next)
        .unwrap();
    assert_missing(&world, read()).await;
    assert_eq!(world.store.count("raw"), 1);
}

#[tokio::test]
async fn one_holder_gets_four_responses_at_a_time() {
    let world = World::new(LEN);
    let token = world.issue(&world.spec());
    let mut held = Vec::new();
    for _ in 0..4 {
        held.push(world.call(&world.raw(&token, 0..10)).await);
    }
    let busy = world.call(&world.raw(&token, 0..10)).await;
    assert_eq!(busy.status(), 503);
    assert_eq!(world.store.count("raw"), 4);
    drop(held);
    world.settled(9, 40).await;
    assert_eq!(world.call(&world.raw(&token, 0..10)).await.status(), 206);
}

#[tokio::test]
async fn only_authenticated_sessions_can_obtain_bounded_challenges() {
    let world = World::new(LEN);
    let request = || Request::get("/storage/auth/v1/challenge");
    assert_missing(&world, request().body(Body::empty()).unwrap()).await;
    let bound = || request().extension(binding()).body(Body::empty()).unwrap();
    for _ in 0..8 {
        let res = world.send(bound()).await;
        assert_eq!(res.status(), 200);
        assert_eq!(res.headers()["content-type"], "application/cbor");
        assert_eq!(bytes(res).await[0], 0x82);
    }
    assert_missing(&world, bound()).await;
    assert!(world.store.untouched());
    let denied = World::with(LEN, Config::default());
    assert_missing(&denied, bound()).await;
}

#[tokio::test]
async fn manifest_allows_only_named_members_and_intervals() {
    use mjolnir_blob_auth::Manifest;
    struct Snapshots(Vec<Manifest>);
    impl mjolnir_blob_private::Manifests for Snapshots {
        fn manifest(&self, digest: &[u8; 32]) -> Option<Vec<u8>> {
            self.0
                .iter()
                .find(|m| &m.digest() == digest)
                .map(Manifest::to_bytes)
        }
    }
    let member =
        mjolnir_blob_conformance::derive(&mjolnir_blob_conformance::object_bytes(LEN)).root;
    let snapshot =
        |root| Manifest::new(vec![Member::new(root, LEN as u64, vec![0..GROUP]).unwrap()]).unwrap();
    let valid = snapshot(member);
    let other = snapshot([33; 32]);
    let world = World::with_manifests(
        LEN,
        config(Adoption::qualification()),
        std::sync::Arc::new(Snapshots(vec![valid.clone(), other.clone()])),
    );
    let spec = world.spec();
    world.issue(&spec);
    let token = world.mint_resource(&spec, Some(valid));
    let missing = world.mint_resource(&spec, Some(other));
    assert_missing(&world, world.request(&world.raw(&missing, 0..32))).await;
    assert_missing(&world, world.request(&world.raw(&token, GROUP..GROUP + 1))).await;
    assert!(world.store.untouched());
    let res = world.call(&world.raw(&token, 0..32)).await;
    assert_eq!(res.status(), 206);
    assert_eq!(bytes(res).await.len(), 32);
    world.settled(9, 32).await;
}
