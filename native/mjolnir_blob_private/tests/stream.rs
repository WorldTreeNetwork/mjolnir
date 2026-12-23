// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! What happens to a read that is already streaming. These wait on real time.

#![allow(clippy::single_range_in_vec_init)]

mod common;

use std::{
    sync::atomic::Ordering::SeqCst,
    time::{Duration, Instant},
};

use axum::{body::Body, response::Response};
use common::*;
use http_body_util::BodyExt;
use mjolnir_blob_private::RENEW_EVERY;

const LEN: usize = 1 << 20;
const FIRST: usize = 64 * 1024;
/// One renewal period, plus scheduling and one ledger write.
const BOUND: Duration = Duration::from_millis(1_500);

/// A read whose storage stalls after the first chunk, which has been received.
async fn stalled(world: &World, proof: bool) -> Body {
    world.store.stall_after.store(FIRST, SeqCst);
    let token = world.issue(&world.spec());
    let call = if proof {
        world.proof(&token, 0..world.len())
    } else {
        world.raw(&token, 0..world.len())
    };
    let response: Response = world.call(&call).await;
    assert_eq!(response.status(), 200);
    let mut body = response.into_body();
    body.frame().await.unwrap().unwrap();
    body
}

fn advance_epoch(world: &World) {
    let key = grant_key(9);
    let next = EPOCH as i64 + 1;
    let admin = world.admin.lock().unwrap();
    admin.set_epoch(&key.issuer, &key.namespace, next).unwrap();
}

async fn drain(body: &mut Body) -> bool {
    while let Some(frame) = body.frame().await {
        if frame.is_err() {
            return false;
        }
    }
    true
}

#[tokio::test]
async fn an_epoch_change_ends_active_raw_and_proof_reads() {
    for proof in [false, true] {
        let world = World::new(LEN);
        let mut body = stalled(&world, proof).await;
        advance_epoch(&world);
        let changed = Instant::now();
        assert!(!drain(&mut body).await);
        println!(
            "proof {proof}: stopped {:?} after the epoch change",
            changed.elapsed()
        );
        assert!(changed.elapsed() < BOUND, "{:?}", changed.elapsed());
        assert_eq!(world.store.open.load(SeqCst), 0);
        drop(body);
        eventually(|| world.account(9).outstanding == 0).await;
        assert!(world.account(9).charged >= LEN as i64);
        assert_eq!(world.completions(), ["ambiguous"]);
    }
}

#[tokio::test]
async fn revocation_closes_storage_even_if_the_client_stops_polling() {
    let world = World::new(LEN);
    let mut body = stalled(&world, false).await;
    assert_eq!(world.store.open.load(SeqCst), 1);
    world.admin.lock().unwrap().revoke(&grant_key(9)).unwrap();
    let revoked = Instant::now();
    while world.store.open.load(SeqCst) != 0 {
        assert!(revoked.elapsed() < BOUND);
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(body.frame().await.unwrap().is_err());
}

#[tokio::test]
async fn an_attenuated_expiry_ends_the_stream_before_the_registered_one() {
    let world = World::new(LEN);
    world.store.stall_after.store(FIRST, SeqCst);
    let token = world.issue(&world.spec());
    let until = NOW + 3;
    let brief = world.attenuate(
        &token,
        &format!("check if request_time($t), $t < {until}"),
        |scope| scope.expires_at = until,
    );
    let mut body = world
        .call(&world.raw(&brief, 0..world.len()))
        .await
        .into_body();
    body.frame().await.unwrap().unwrap();
    world.clock.0.store(until, SeqCst);
    let expired = Instant::now();
    assert!(!drain(&mut body).await);
    assert!(expired.elapsed() < BOUND);
}

#[tokio::test]
async fn a_chunk_that_arrives_after_expiry_is_withheld() {
    let world = World::new(LEN);
    let token = world.issue(&world.spec());
    let mut body = world
        .call(&world.raw(&token, 0..world.len()))
        .await
        .into_body();
    body.frame().await.unwrap().unwrap();
    // No renewal has run. The release check alone must refuse.
    world.clock.0.store(EXP, SeqCst);
    assert!(body.frame().await.unwrap().is_err());
}

#[tokio::test]
async fn a_dropped_body_is_charged_in_full() {
    let world = World::new(LEN);
    let body = stalled(&world, false).await;
    assert_eq!(world.account(9).outstanding, LEN as i64);
    drop(body);
    world.settled(9, LEN as u64).await;
    assert_eq!(world.completions(), ["disconnected"]);
    assert_eq!(world.store.open.load(SeqCst), 0);
}

#[tokio::test]
async fn a_request_cancelled_before_its_headers_is_charged_in_full() {
    let world = World::new(LEN);
    *world.store.hang.lock().unwrap() = true;
    let token = world.issue(&world.spec());
    let request = world.request(&world.raw(&token, 0..1000));
    let waiting = tokio::time::timeout(Duration::from_millis(300), world.send(request)).await;
    assert!(waiting.is_err());
    assert_eq!(world.store.count("raw"), 1);
    world.settled(9, 1000).await;
}

/// Cancel at many points around the reservation. No row may stay open.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancellation_at_any_point_leaves_nothing_outstanding() {
    let world = World::new(LEN);
    *world.store.hang.lock().unwrap() = true;
    let token = world.issue(&world.spec());
    for step in 0..60 {
        let request = world.request(&world.raw(&token, 0..10));
        let wait = Duration::from_micros(step * 500);
        assert!(tokio::time::timeout(wait, world.send(request))
            .await
            .is_err());
    }
    // Orphaned admissions and settlements finish on blocking threads.
    tokio::time::sleep(Duration::from_millis(500)).await;
    eventually(|| world.account(9).outstanding == 0).await;
    let rows = world.completions();
    println!("{} of 60 cancelled requests had reserved", rows.len());
    assert!(!rows.is_empty());
    assert!(rows.iter().all(|row| row == "disconnected"));
    assert_eq!(world.account(9).charged, 10 * rows.len() as i64);
}

#[tokio::test]
async fn a_failed_origin_is_charged_and_not_refunded() {
    let world = World::new(LEN);
    *world.store.fail.lock().unwrap() = true;
    let token = world.issue(&world.spec());
    assert_eq!(world.call(&world.raw(&token, 0..1000)).await.status(), 502);
    world.settled(9, 1000).await;
    assert_eq!(world.completions(), ["ambiguous"]);
}

#[tokio::test]
async fn renewal_carries_a_read_past_one_lease_without_charging_again() {
    let world = World::new(8 * FIRST);
    *world.store.pace.lock().unwrap() = Duration::from_millis(850);
    let token = world.issue(&world.spec());
    let started = Instant::now();
    let response = world.call(&world.raw(&token, 0..world.len())).await;
    assert_eq!(bytes(response).await, world.store.object);
    assert!(started.elapsed() > Duration::from_secs(6));
    world.settled(9, world.len()).await;
    assert_eq!(world.completions(), ["delivered"]);
}

#[tokio::test]
async fn a_ledger_outage_ends_the_read_when_its_lease_does() {
    let world = World::new(LEN);
    let mut body = stalled(&world, false).await;
    let writer = world.sql();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    let outage = Instant::now();
    assert!(!drain(&mut body).await);
    let lasted = outage.elapsed();
    println!("stopped {lasted:?} into the outage");
    assert!(
        lasted > 4 * RENEW_EVERY,
        "one failed renewal is not the end"
    );
    assert!(lasted < Duration::from_millis(5_500), "{lasted:?}");
    writer.execute_batch("ROLLBACK").unwrap();
}

/// Hyper drops a finished body without polling it to the end, and drops an
/// unfinished one when the socket closes. Both must settle correctly.
#[tokio::test]
async fn a_real_http_connection_settles_both_ways() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let world = World::new(LEN);
    let token = world.issue(&world.spec());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = world.app.clone().layer(axum::Extension(binding()));
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    let connect = async |stall: usize| {
        world.store.stall_after.store(stall, SeqCst);
        let request = world.request(&world.raw(&token, 0..world.len()));
        let mut text = format!("GET {} HTTP/1.1\r\nhost: test\r\n", request.uri());
        for (name, value) in request.headers() {
            text += &format!("{name}: {}\r\n", value.to_str().unwrap());
        }
        let mut socket = tokio::net::TcpStream::connect(address).await.unwrap();
        socket.write_all((text + "\r\n").as_bytes()).await.unwrap();
        socket
    };

    // Keep-alive: the response ends while the connection stays open.
    let mut socket = connect(usize::MAX).await;
    let mut received = Vec::new();
    while !received.ends_with(&world.store.object[LEN - 64..]) {
        let read = socket.read_buf(&mut received);
        let read = tokio::time::timeout(Duration::from_secs(5), read).await;
        assert_ne!(read.expect("the body stopped short").unwrap(), 0);
    }
    assert!(received.starts_with(b"HTTP/1.1 200 OK"));
    world.settled(9, LEN as u64).await;

    let mut socket = connect(FIRST).await;
    socket.read_exact(&mut [0; 1024]).await.unwrap();
    drop(socket);
    world.settled(9, 2 * LEN as u64).await;
    assert_eq!(world.completions(), ["delivered", "disconnected"]);
    server.abort();
}
