//! Local three-browser functional run. Ignored unless `--ignored` is passed
//! so a reviewer `cargo test` does not launch Brave.
//! Framework is not used. The packaging lane owns that machine.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use moq_auth::{Algorithm, Claims, Key, KeySet};
use moq_relay::{Config, Relay};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

fn cert_pair(dir: &Path) -> (PathBuf, PathBuf) {
    let key = rcgen::KeyPair::generate().unwrap();
    let params = rcgen::CertificateParams::new(vec!["localhost".into()]).unwrap();
    let cert = params.self_signed(&key).unwrap();
    let cert_path = dir.join("cert.pem");
    let key_path = dir.join("key.pem");
    std::fs::write(&cert_path, cert.pem()).unwrap();
    std::fs::write(&key_path, key.serialize_pem()).unwrap();
    (cert_path, key_path)
}

fn token(signing: &Key, root: &str, publish: &str, subscribe: &str) -> String {
    let now = kio::clock::wall();
    let claims = Claims::default()
        .with_root(root)
        .with_publish([publish.parse().unwrap()])
        .with_subscribe([subscribe.parse().unwrap()])
        .with_issued(now)
        .with_expires(now + Duration::from_secs(300));
    signing.sign(&claims).unwrap()
}

struct RelayGuard<T> {
    join: tokio::task::JoinHandle<T>,
}

impl<T> Drop for RelayGuard<T> {
    fn drop(&mut self) {
        self.join.abort();
    }
}

async fn serve_page(mut sock: TcpStream, room: PathBuf, origin: String) {
    let mut buf = vec![0u8; 4096];
    let n = sock.read(&mut buf).await.unwrap_or(0);
    let text = String::from_utf8_lossy(&buf[..n]);
    let path = text.lines().next().and_then(|line| line.split_whitespace().nth(1)).unwrap_or("/");
    let rel = path.split('?').next().unwrap_or("/").trim_start_matches('/');
    if rel.contains("..") {
        let _ = sock.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n").await;
        return;
    }
    let (ctype, body) = if rel == "page/config.js" {
        ("text/javascript".to_string(), format!("window.MJOLNIR_ROOM_ORIGIN = \"{origin}\";\n").into_bytes())
    } else {
        let file = room.join(rel);
        match std::fs::read(&file) {
            Ok(bytes) => {
                let ctype = if rel.ends_with(".js") { "text/javascript" } else if rel.ends_with(".css") { "text/css" } else { "text/html" };
                (ctype.to_string(), bytes)
            }
            Err(_) => {
                let _ = sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n").await;
                return;
            }
        }
    };
    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = sock.write_all(header.as_bytes()).await;
    let _ = sock.write_all(&body).await;
}

#[tokio::test]
#[ignore]
async fn three_browsers_discover_color_and_tone() {
    let dir = tempfile::tempdir().unwrap();
    let (cert, key) = cert_pair(dir.path());
    let _keep = dir.keep();
    moq_tokio::crypto::install_default().unwrap();
    let mut config = Config::default();
    config.listen.bind = Some("127.0.0.1:0".parse().unwrap());
    config.listen.tls.cert = vec![cert.clone()];
    config.listen.tls.key = vec![key];
    config.web.ws = false;
    let mut relay = Relay::load(config).await.unwrap().with_signals(false);
    let quic = relay.quic_addr().unwrap();
    let admissions = relay.admissions().unwrap();
    let ready = relay.ready();
    let join = tokio::spawn(relay.run());
    let _guard = RelayGuard { join };
    ready.wait().await.unwrap();

    let signing = Key::generate(Algorithm::EdDSA, None).unwrap();
    let owner = bs58::encode([4u8; 32]).into_string();
    let root = format!("t/{owner}/~open/browse");
    let other_owner = bs58::encode([5u8; 32]).into_string();
    let other = format!("t/{other_owner}/~open/browse");
    let keys = Arc::new(Mutex::new(KeySet { keys: vec![Arc::new(signing.public().unwrap())] }));
    mjolnir_relay::spawn_web_decider(
        admissions,
        keys,
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(true)),
        mjolnir_relay::DEFAULT_MAX_TTL,
    );

    let page_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let page_addr = page_listener.local_addr().unwrap();
    let page_origin = format!("http://{page_addr}");
    let edge_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let edge_addr = edge_listener.local_addr().unwrap();
    let edge_origin = format!("http://{edge_addr}");

    let media = moq_webrtc::Server::bind("127.0.0.1:0".parse().unwrap(), Default::default()).await.unwrap();
    let url = url::Url::parse(&format!("https://localhost:{}", quic.port())).unwrap();
    let edge = mjolnir_relay::edge::Edge::new(KeySet { keys: vec![Arc::new(signing.public().unwrap())] });
    edge.set_max_ttl(Duration::from_secs(300)).unwrap();
    edge.set_origins(vec![page_origin.clone()]);
    edge.set_moq(mjolnir_relay::moq_session::MoqConfig { relay: url.clone(), tls_root: Some(cert.clone()), media });
    tokio::spawn(mjolnir_relay::edge_http::serve(edge_listener, edge.router()));

    let room = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../mjolnir_room");
    tokio::spawn(async move {
        loop {
            let Ok((sock, _)) = page_listener.accept().await else { break };
            let room = room.clone();
            let origin = edge_origin.clone();
            tokio::spawn(serve_page(sock, room, origin));
        }
    });

    let publisher = token(&signing, &root, "**", "**");
    let published = mjolnir_relay::moq_session::dial(
        &mjolnir_relay::moq_session::MoqConfig {
            relay: url,
            tls_root: Some(cert),
            media: moq_webrtc::Server::bind("127.0.0.1:0".parse().unwrap(), Default::default()).await.unwrap(),
        },
        &publisher,
        Duration::from_secs(5),
    )
    .await
    .expect("hidden publisher");
    let hidden = published
        .publish
        .route("alice/.hidden", moq_net::origin::RouteOptions::default())
        .unwrap();
    hidden.announce().unwrap();

    let driver = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../openspec/changes/archive/2026-12-01-add-edge-roster/reviews/2026-11-28-roster-browse/driver.mjs");
    let report = PathBuf::from("/tmp/roster-browse-517/report.json");
    let mut child = Command::new("node");
    child.arg(&driver).env("PAGE_ORIGIN", &page_origin).env("REPORT", &report);
    // The room package does not depend on Playwright. The prepared local
    // install is used when the caller has not pointed NODE_PATH elsewhere.
    if std::env::var_os("NODE_PATH").is_none() {
        let prepared = PathBuf::from("/tmp/roster-pw/node_modules");
        if prepared.is_dir() {
            child.env("NODE_PATH", prepared);
        }
    }
    child.env("Y4M", "/tmp/roster-browse-517/move.y4m");
    child.env("WAV", "/tmp/roster-browse-517/tone-stereo.wav");
    child.env("ROOT", &root);
    child.env("OTHER", &other);
    child.env("ALICE", token(&signing, &root, "alice/**", "**"));
    child.env("BOB", token(&signing, &root, "bob/**", "**"));
    child.env("CARA", token(&signing, &root, "cara/**", "**"));
    child.env("CARA_RENEW", token(&signing, &root, "cara/**", "**"));
    child.env("NARROW", token(&signing, &root, "narrow/**", "narrow/**"));
    child.env("FOREIGN", token(&signing, &other, "zoe/**", "**"));
    let status = tokio::task::spawn_blocking(move || child.status())
        .await
        .expect("join")
        .expect("node");
    let body = std::fs::read_to_string(&report).unwrap_or_default();
    eprintln!("{body}");
    assert!(status.success(), "browser run failed: {body}");
    drop(hidden);
}
