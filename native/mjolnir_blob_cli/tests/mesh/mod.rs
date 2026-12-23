// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;
use iroh::{
    endpoint::{presets, NetReportConfig, PortmapperConfig},
    Endpoint, RelayMode,
};

async fn peer() -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .clear_address_lookup()
        .clear_ip_transports()
        .portmapper_config(PortmapperConfig::Disabled)
        .net_report_config(NetReportConfig::minimal())
        .bind_addr("127.0.0.1:0".parse::<std::net::SocketAddr>().unwrap())
        .unwrap()
        .alpns(vec![iroh_blobs::ALPN.to_vec()])
        .bind()
        .await
        .unwrap()
}

fn direct(peer: &Endpoint) -> String {
    format!("direct,{},{}", peer.id(), peer.bound_sockets()[0])
}

fn fetch(blob: &Blob, output: &Path) -> Command {
    let mut command = cli();
    command.arg("fetch-mesh");
    blob.pin(&mut command);
    command.arg("--output").arg(output);
    command.args(["--timeout-seconds", "3"]);
    command
}

#[tokio::test]
async fn subprocess_iroh_then_http_fills_only_the_missing_window() {
    let blob = Blob::new(GROUP + 37);
    let endpoint = peer().await;
    let first_proof = blob.body(0, GROUP);
    let (http, origin) = listener();
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("file");
    let mut child = fetch(&blob, &output)
        .args(["--public", "--provider", &direct(&endpoint)])
        .args(["--provider", &format!("http-fixture,{origin}")])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let served = tokio::time::timeout(Duration::from_secs(8), async {
        let conn = endpoint.accept().await.unwrap().await.unwrap();
        let (mut send, mut recv) = conn.accept_bi().await.unwrap();
        assert!(!recv.read_to_end(1024).await.unwrap().is_empty());
        send.write_all(&(GROUP + 37).to_le_bytes()).await.unwrap();
        send.write_all(&first_proof).await.unwrap();
        send.finish().unwrap();
        // A new request on the same connection confirms the client verified
        // the first window. Simulate loss for the second window.
        let (mut send, mut recv) = conn.accept_bi().await.unwrap();
        assert!(!recv.read_to_end(1024).await.unwrap().is_empty());
        send.reset(1u32.into()).unwrap();
        // Keep the peer alive until the response reaches the client.
        let _ = send.stopped().await;
    })
    .await;
    if let Err(error) = served {
        child.kill().ok();
        let output = child.wait_with_output().unwrap();
        panic!("{error}: {}", String::from_utf8_lossy(&output.stderr));
    }

    let (mut socket, request) = accept(&http);
    assert_eq!(request, blob.request(GROUP, GROUP + 37));
    blob.respond(&mut socket, GROUP, GROUP + 37, false);
    drop(socket);
    let result = child.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(fs::read(output).unwrap(), blob.bytes);
}

#[test]
fn subprocess_denies_unapproved_inputs_before_touching_destination() {
    let blob = Blob::new(37);
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("file");
    let (http, origin) = listener();
    let peer = iroh::SecretKey::generate().public();
    let external = format!("direct,{peer},192.0.2.1:443");
    let relay = format!("relay,{peer},http://127.0.0.1:9");
    let loopback = format!("http-fixture,{origin}");

    for (args, code) in [
        (vec!["--provider", &loopback], 2),
        (vec!["--public", "--provider", &external], 1),
        (
            vec!["--public", "--provider", &loopback, "--provider", &relay],
            1,
        ),
        (
            vec![
                "--public",
                "--provider",
                &relay,
                "--approved-relay",
                "http://127.0.0.1:9,127.0.0.2",
            ],
            1,
        ),
        (vec!["--public", "--provider", "https,https://192.0.2.1"], 1),
        (
            vec!["--public", "--provider", "http-fixture,http://192.0.2.1"],
            1,
        ),
        (vec!["--public", "--provider", "ticket,blobticket"], 1),
        (
            vec!["--public", "--provider", &loopback, "--holder-bound"],
            2,
        ),
        (
            vec!["--public", "--provider", &loopback, "--release", "release"],
            2,
        ),
        (
            vec!["--public", "--provider", &loopback, "--object-limit", "36"],
            1,
        ),
    ] {
        let result = fetch(&blob, &output).args(&args).output().unwrap();
        assert_eq!(
            result.status.code(),
            Some(code),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }
    assert_eq!(
        http.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[tokio::test]
async fn subprocess_cancels_inflight_iroh_without_publishing() {
    let blob = Blob::new(GROUP);
    let endpoint = peer().await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("file");
    let mut child = fetch(&blob, &output)
        .args(["--public", "--provider", &direct(&endpoint)])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let accepted = tokio::time::timeout(Duration::from_secs(8), async {
        let conn = endpoint.accept().await.unwrap().await.unwrap();
        let (send, mut recv) = conn.accept_bi().await.unwrap();
        assert!(!recv.read_to_end(1024).await.unwrap().is_empty());
        (conn, send)
    })
    .await;
    let connection = match accepted {
        Ok(connection) => connection,
        Err(error) => {
            child.kill().ok();
            let result = child.wait_with_output().unwrap();
            panic!("{error}: {}", String::from_utf8_lossy(&result.stderr));
        }
    };
    let pid = rustix::process::Pid::from_raw(child.id() as i32).unwrap();
    rustix::process::kill_process(pid, rustix::process::Signal::TERM).unwrap();
    let result = child.wait_with_output().unwrap();
    assert_eq!(
        result.status.code(),
        Some(130),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(!output.exists());
    drop(connection);
}

#[test]
fn subprocess_wire_budget_covers_failed_proofs_and_failover() {
    let blob = Blob::new(37);
    let (first, first_origin) = listener();
    let (second, second_origin) = listener();
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("file");
    let wire_bytes = blob.body(0, 37).len().to_string();
    let child = fetch(&blob, &output)
        .args(["--public", "--wire-budget", &wire_bytes])
        .args(["--provider", &format!("http-fixture,{first_origin}")])
        .args(["--provider", &format!("http-fixture,{second_origin}")])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let (mut socket, request) = accept(&first);
    assert_eq!(request, blob.request(0, 37));
    blob.respond(&mut socket, 0, 37, true);
    drop(socket);

    let (mut socket, request) = accept(&second);
    assert_eq!(request, blob.request(0, 37));
    blob.respond(&mut socket, 0, 37, false);
    drop(socket);

    let result = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert_eq!(result.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains(&format!("{wire_bytes} application wire bytes charged")),
        "{stderr}"
    );
    assert!(stderr.contains("budget"), "{stderr}");
    assert!(!output.exists());
}
