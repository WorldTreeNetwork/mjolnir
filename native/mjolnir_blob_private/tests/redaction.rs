// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! Alone in its process, because it installs the global log subscriber.

mod common;

use std::{
    io::Write,
    sync::{Arc, Mutex},
};

use common::*;
use identikey_capability::encode_bearer;

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn logs_carry_decisions_and_no_identifiers() {
    let log = Log::default();
    let sink = log.clone();
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || sink.clone())
        .init();

    let world = World::new(2 * GROUP as usize);
    let mut spec = world.spec();
    spec.budget = 3 * GROUP;
    let token = world.issue(&spec);
    let mut secrets = vec![
        encode_bearer(&token.bytes),
        hex::encode([9; 32]),
        fingerprint(2),
        bs58::encode(world.store.root).into_string(),
        hex::encode(token.scope.digest()),
        "guild".into(),
    ];
    let mut send = async |call: Call<'_>| {
        let request = world.request(&call);
        let proof = request.headers()["mjolnir-blob-proof"].to_str().unwrap();
        secrets.push(proof.to_owned());
        let response = world.send(request).await;
        let status = response.status().as_u16();
        bytes(response).await;
        status
    };
    assert_eq!(send(world.raw(&token, 0..10)).await, 206);
    assert_eq!(send(world.proof(&token, 0..GROUP)).await, 200);
    // A failing origin, which the door logs.
    *world.store.fail.lock().unwrap() = true;
    assert_eq!(send(world.proof(&token, GROUP..2 * GROUP)).await, 502);
    *world.store.fail.lock().unwrap() = false;
    // Over budget, wrong holder, revoked.
    assert_eq!(send(world.proof(&token, 0..2 * GROUP)).await, 404);
    assert_eq!(
        send(Call {
            holder: 7,
            ..world.raw(&token, 0..10)
        })
        .await,
        404
    );
    world.admin.lock().unwrap().revoke(&grant_key(9)).unwrap();
    assert_eq!(send(world.raw(&token, 0..10)).await, 404);
    world.settled(9, 10 + 2 * (GROUP + 64)).await;

    let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    for expected in [
        "private read admitted",
        "private read settled",
        "proof origin read failed",
        "budget exceeded",
        "token is bound to another holder",
        "grant or ancestor revoked",
    ] {
        assert!(log.contains(expected), "missing {expected:?} in {log}");
    }
    for secret in secrets {
        assert!(!log.contains(&secret), "{secret} was logged");
    }
}
