#![cfg(feature = "native-media")]
//! Review B5 cross-direction fixture, driven by complete/cross-drive.mjs:
//!  - native iroh-live publisher on label `nat` (H.264 + Opus) for a browser to read;
//!  - native reader of the browser publisher on label `alice`, decoded by the native player.
//! Both sides use the B1 layout and the same `bridge.tracks` manifest format.
#[path = "../../complete/common.rs"]
mod common;
#[path = "../../complete/native.rs"]
mod native;
use common::*;
use std::time::Duration;

#[tokio::test(flavor = "multi_thread")]
#[ignore = "local browser fixture only"]
async fn cross() {
    let dir = std::env::var("E2EE_PRIVATE").unwrap();
    // Every published file is bound to this run (mjolnir-rurh.9.9 R3); a missing id is a setup error.
    let run_id = std::env::var("E2EE_RUN_ID").expect("E2EE_RUN_ID: the driver's per-run nonce");
    let r = start().await;
    let (router, id) = iroh_relay(&r).await;
    let lines = format!(
        "{}\n{}\n{}\n{}\n{}\n",
        r.quic,
        owner(),
        room_token(&r.key, "r1", "alice", 3600),
        room_token(&r.key, "r1", "bob", 3600),
        room_token(&r.key, "r1", "carol", 3600)
    );
    // Dial the in-process relay at its loopback address (no public discovery for a same-process hop).
    let _ = id;
    let (node, link) = iroh_node(relay_local_addr(&router), &room_token(&r.key, "r1", "nat", 3600)).await;
    // Negative control only: E2EE_INJECT_PUBLISHER_FAULT=panic (mjolnir-rurh.9.10).
    let fault = native::PublisherFault::from_env();
    let publisher = native::publish_native(&node, "nat", &label_credential([17; 32], 1, "nat"), fault);
    std::fs::write(format!("{dir}/native-path.txt"), &publisher.path).unwrap();
    let admission = format!("{lines}{run_id}\n");
    let partial = format!("{dir}/admission.txt.partial");
    std::fs::write(&partial, admission).unwrap();
    std::fs::rename(&partial, format!("{dir}/admission.txt")).unwrap(); // atomic: readers never see half
    println!("cross: native publishing at {}", publisher.path);

    let origin = moq_tokio::origin::spawn();
    let table = origin.consume();
    let mut routes = table.routes();
    let _session = client()
        .with_subscriber(origin)
        .connect(url(&r, &room_token(&r.key, "r1", "dave", 3600)))
        .established()
        .await
        .unwrap();
    let out = dir.clone();
    let run = run_id.clone();
    // The reader is owned too: aborted and joined within a bound at teardown, never detached.
    let reader = native::TaskScope::default();
    reader.spawn("native reader", async move {
        let cred = label_credential([17; 32], 1, "alice");
        let result = match native::discover(&mut routes, "alice", &cred, Duration::from_secs(900)).await {
            None => serde_json::json!({"runId": run, "error": "no alice announcement"}),
            Some((path, epoch)) => {
                println!("cross: native reader discovered {path}");
                let epoch_text = epoch.to_string(); // read_and_play takes the epoch by value
                match tokio::time::timeout(Duration::from_secs(60), native::read_and_play(&table, &path, &cred, epoch, 20)).await {
                    Ok(Ok(p)) => native::playback_json(&p, &path, &epoch_text, &run),
                    Ok(Err(e)) => serde_json::json!({"runId": run, "path": path, "epoch": epoch_text, "error": format!("{e:#}")}),
                    Err(_) => serde_json::json!({"runId": run, "path": path, "epoch": epoch_text, "error": "timeout: no decoded frames in 60 s"}),
                }
            }
        };
        println!("cross: NATIVE READS BROWSER {result}");
        native::publish_json(std::path::Path::new(&format!("{out}/native-read-browser.json")), &result).map_err(|e| format!("publish result: {e}"))
    });
    // Publisher health is published as soon as a failure appears, whether or not a browser ever
    // announces, so the driver's RESULT carries it; the run keeps serving until `stop`.
    let health = std::path::PathBuf::from(format!("{dir}/publisher.json"));
    let mut reported = false;
    while !std::path::Path::new(&format!("{dir}/stop")).exists() {
        if !reported && !publisher.tasks.failures().is_empty() {
            let mut h = publisher.tasks.report();
            h["runId"] = run_id.clone().into();
            h["ok"] = false.into();
            h["final"] = false.into();
            eprintln!("cross: NATIVE PUBLISHER FAILED {h}");
            native::publish_json(&health, &h).unwrap();
            reported = true;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    // Owned tasks stop (bounded) BEFORE the broadcast closes, so a teardown error is never
    // mistaken for, or hides, a publisher fault.
    let failures = publisher.tasks.close(Duration::from_secs(5)).await;
    let reader_failures = reader.close(Duration::from_secs(5)).await;
    let mut h = publisher.tasks.report();
    h["runId"] = run_id.clone().into();
    h["ok"] = (failures.is_empty() && reader_failures.is_empty()).into();
    h["readerFailures"] = serde_json::json!(reader_failures);
    h["final"] = true.into();
    println!("cross: NATIVE PUBLISHER {h}");
    native::publish_json(&health, &h).unwrap();
    publisher.local.close();
    link.detach().await;
    node.shutdown().await;
    router.shutdown().await.unwrap();
    r.trigger.start();
    assert!(failures.is_empty() && reader_failures.is_empty(), "native fixture task failure: {failures:?} {reader_failures:?}");
}
