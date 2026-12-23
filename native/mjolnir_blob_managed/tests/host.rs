// SPDX-License-Identifier: AGPL-3.0-or-later
mod common;
use axum::{body::Body, http::Request};
use common::Fixture;
use mjolnir_blob_catalog::Sequencer;
use mjolnir_blob_managed::{host::Settings, ingest::Limits};
use mjolnir_blob_publication::{Authority, PublicKey, Signed, Signer, SoftwareSigner};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tower::ServiceExt;

#[tokio::test]
async fn startup_requires_an_existing_journal_and_replays_signed_authority() {
    let fixture = Fixture::new();
    let storage = fixture.open().await.unwrap();
    let dir = storage.state_dir();
    for part in ["projection", "sequencer", "spool"] {
        std::fs::create_dir(dir.join(part)).unwrap();
    }
    let signer = SoftwareSigner::from_ed25519_seed([5; 32]);
    let owner = PublicKey::from_identikey(&signer.classical_public_key()).unwrap();
    let namespace = owner.namespace();
    let settings = || Settings {
        namespace,
        namespace_bytes: 1 << 30,
        origin: "https://example.org".parse().unwrap(),
        audience: "https://ingest.example/v1".parse().unwrap(),
        limits: Limits {
            object_bytes: 1 << 20,
            spool_bytes: 2 << 20,
            timeout: Duration::from_secs(10),
        },
    };
    let journal = dir.join("sequencer");
    assert!(storage.open_host(settings()).is_err());
    drop(Sequencer::provision(&journal, namespace).unwrap());
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let record = Signed::sign(
        &Authority::first(&owner, now - 1, now + 86400, vec![]),
        &signer,
    )
    .unwrap();
    for status in [201, 200] {
        let host = storage.open_host(settings()).unwrap();
        assert!(storage.open_host(settings()).is_err());
        let request = || {
            Request::post("/ingest/v1/records")
                .extension(axum::extract::ConnectInfo(
                    "127.0.0.1:8000".parse::<std::net::SocketAddr>().unwrap(),
                ))
                .body(Body::from(record.envelope().to_vec()))
                .unwrap()
        };
        assert_eq!(host.read.oneshot(request()).await.unwrap().status(), 404);
        assert_eq!(
            host.ingest.oneshot(request()).await.unwrap().status(),
            status
        );
        assert_eq!(host.journal.frontier().unwrap().entries, 2);
    }
}

#[test]
fn a_failed_start_does_not_provision_or_prevent_explicit_first_setup() {
    use std::{fs, process::Command};
    if rustix::process::geteuid().is_root() {
        return;
    }
    let f = Fixture::new();
    for sub in ["sequencer", "projection", "spool"] {
        fs::create_dir(f.paths.join("state").join(sub)).unwrap();
    }
    let creds = f.paths.join("credentials");
    fs::create_dir(&creds).unwrap();
    fs::rename(&f.credential, creds.join("b2-application-key")).unwrap();
    let run = |op: &str| {
        Command::new(env!("CARGO_BIN_EXE_mjolnir-blob-managed"))
            .arg(op)
            .env_clear()
            .envs(&f.vars)
            .env("CREDENTIALS_DIRECTORY", &creds)
            .env("MANAGED_NAMESPACE", "1".repeat(32))
            .output()
            .unwrap()
    };
    assert!(!run("serve").status.success());
    assert!(!run("frontier").status.success());
    assert_eq!(
        f.paths.join("state/sequencer").read_dir().unwrap().count(),
        0
    );
    assert!(run("provision").status.success());
    assert!(!run("provision").status.success());
    let out = run("frontier");
    assert!(out.status.success());
    let pos: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(pos["entries"], 0);
    assert!(!run("stage-restore").status.success());
}
