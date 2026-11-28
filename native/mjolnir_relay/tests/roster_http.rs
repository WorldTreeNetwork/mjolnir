//! Real HTTP/1 adapter, disposable relay, and mint-shaped tokens.
//! Publishers are MoQ announcements on a dialed session, not a mocked cursor.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
        .with_expires(now + Duration::from_secs(180));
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

async fn read_until(stream: &mut TcpStream, needle: &str, budget: Duration) -> String {
    let deadline = Instant::now() + budget;
    let mut buf = Vec::new();
    let mut tmp = [0u8; 2048];
    while Instant::now() < deadline {
        let left = deadline.saturating_duration_since(Instant::now());
        let read = tokio::time::timeout(left, stream.read(&mut tmp)).await;
        match read {
            Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
            Ok(Ok(n)) => {
                buf.extend_from_slice(&tmp[..n]);
                let text = String::from_utf8_lossy(&buf);
                if text.contains(needle) {
                    return text.into_owned();
                }
            }
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn request(token: &str, root: &str) -> String {
    format!(
        "GET /roster HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nX-Mjolnir-Root: {root}\r\n\r\n"
    )
}

#[tokio::test]
async fn roster_snapshot_leave_isolation_and_fifth_slot() {
    let dir = tempfile::tempdir().unwrap();
    let (cert, key) = cert_pair(dir.path());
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
    let owner = bs58::encode([7u8; 32]).into_string();
    let root = format!("t/{owner}/~open/roster");
    let other_owner = bs58::encode([8u8; 32]).into_string();
    let other = format!("t/{other_owner}/~open/roster");
    let keys = Arc::new(Mutex::new(KeySet { keys: vec![Arc::new(signing.public().unwrap())] }));
    mjolnir_relay::spawn_web_decider(
        admissions,
        keys,
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(true)),
        mjolnir_relay::DEFAULT_MAX_TTL,
    );

    let media = moq_webrtc::Server::bind("127.0.0.1:0".parse().unwrap(), Default::default()).await.unwrap();
    let url = url::Url::parse(&format!("https://localhost:{}", quic.port())).unwrap();
    let edge = mjolnir_relay::edge::Edge::new(KeySet { keys: vec![Arc::new(signing.public().unwrap())] });
    edge.set_moq(mjolnir_relay::moq_session::MoqConfig {
        relay: url.clone(),
        tls_root: Some(cert.clone()),
        media,
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(mjolnir_relay::edge_http::serve(listener, edge.router()));

    let publisher = token(&signing, &root, "alice/**", "alice/**");
    let published = mjolnir_relay::moq_session::dial(
        &mjolnir_relay::moq_session::MoqConfig {
            relay: url.clone(),
            tls_root: Some(cert.clone()),
            media: moq_webrtc::Server::bind("127.0.0.1:0".parse().unwrap(), Default::default()).await.unwrap(),
        },
        &publisher,
        Duration::from_secs(5),
    )
    .await
    .expect("publisher dial");
    let route = published
        .publish
        .route("alice/cam", moq_net::origin::RouteOptions::default())
        .expect("route");
    route.announce().expect("announce");
    let hidden = published
        .publish
        .route("alice/.hidden", moq_net::origin::RouteOptions::default())
        .expect("hidden route");
    hidden.announce().expect("hidden announce");

    let subscriber = token(&signing, &root, "alice/**", "**");
    let started = Instant::now();
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(request(&subscriber, &root).as_bytes()).await.unwrap();
    let snapshot = read_until(&mut stream, "event: snapshot", Duration::from_secs(1)).await;
    assert!(started.elapsed() <= Duration::from_secs(1), "snapshot missed the one-second bound: {snapshot}");
    assert!(snapshot.contains("HTTP/1.1 200"), "{snapshot}");
    assert!(snapshot.contains("text/event-stream"), "{snapshot}");
    assert!(snapshot.contains("no-store"), "{snapshot}");
    assert!(snapshot.contains("alice/cam"), "{snapshot}");
    assert!(!snapshot.contains(".hidden"), "{snapshot}");

    drop(route);
    let gone = read_until(&mut stream, "event: absent", Duration::from_secs(1)).await;
    assert!(gone.contains("alice/cam"), "leave did not arrive within one second: {gone}");
    assert!(published.connection().connected(), "publisher session stayed up");

    let narrow = token(&signing, &root, "bob/**", "bob/**");
    let mut narrow_stream = TcpStream::connect(addr).await.unwrap();
    narrow_stream.write_all(request(&narrow, &root).as_bytes()).await.unwrap();
    let narrow_body = read_until(&mut narrow_stream, "event: snapshot", Duration::from_secs(3)).await;
    assert!(narrow_body.contains("data: []"), "narrow grant saw another publisher: {narrow_body}");

    let foreign = token(&signing, &other, "**", "**");
    let mut foreign_stream = TcpStream::connect(addr).await.unwrap();
    foreign_stream.write_all(request(&foreign, &root).as_bytes()).await.unwrap();
    let foreign_body = read_until(&mut foreign_stream, "\r\n\r\n", Duration::from_secs(2)).await;
    assert!(foreign_body.contains("403") || foreign_body.contains("unexpected_root"), "{foreign_body}");

    drop(stream);
    let mut held = Vec::new();
    for _ in 0..4 {
        let mut extra = TcpStream::connect(addr).await.unwrap();
        extra.write_all(request(&subscriber, &root).as_bytes()).await.unwrap();
        let body = read_until(&mut extra, "event: snapshot", Duration::from_secs(3)).await;
        assert!(body.contains("HTTP/1.1 200"), "{body}");
        held.push(extra);
    }
    let mut fifth = TcpStream::connect(addr).await.unwrap();
    fifth.write_all(request(&subscriber, &root).as_bytes()).await.unwrap();
    let refused = read_until(&mut fifth, "\r\n\r\n", Duration::from_secs(3)).await;
    assert!(refused.contains("503"), "fifth roster was not refused: {refused}");
    drop(held);
    assert!(published.connection().connected(), "closing rosters did not close the publisher");
}
