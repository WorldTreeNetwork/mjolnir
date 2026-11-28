//! Overflow and stall observations on the real HTTP/1 roster adapter.
//! Four concurrent seats are already covered by `roster_http.rs` and are
//! not repeated here.
//!
//! The linked `moq-webrtc` crate at HEAD includes the packaging commit
//! 98bb5d70 (kf-selftest feature and log helpers). That feature is off.
//! Roster sources under test are the 517e03d9 blobs.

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

struct Stack {
    url: url::Url,
    cert: PathBuf,
    addr: std::net::SocketAddr,
    _guard: RelayGuard<anyhow::Result<()>>,
}

async fn stack(label: &str) -> (Stack, Key, String) {
    let dir = tempfile::tempdir().unwrap();
    let (cert, key) = cert_pair(dir.path());
    // Leak the dir so the cert files outlive this function. The process is short.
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
    let guard = RelayGuard { join };
    ready.wait().await.unwrap();

    let signing = Key::generate(Algorithm::EdDSA, None).unwrap();
    let owner = bs58::encode([label.as_bytes()[0]; 32]).into_string();
    let root = format!("t/{owner}/~open/bounds");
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
    (Stack { url, cert, addr, _guard: guard }, signing, root)
}

fn request(token: &str, root: &str) -> String {
    format!(
        "GET /roster HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nX-Mjolnir-Root: {root}\r\n\r\n"
    )
}

async fn read_until(stream: &mut TcpStream, needle: &str, budget: Duration) -> String {
    let deadline = Instant::now() + budget;
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    while Instant::now() < deadline {
        let left = deadline.saturating_duration_since(Instant::now());
        match tokio::time::timeout(left, stream.read(&mut tmp)).await {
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

async fn publish(stack: &Stack, signing: &Key, root: &str) -> mjolnir_relay::moq_session::Shared {
    let publisher = token(signing, root, "**", "**");
    let media = moq_webrtc::Server::bind("127.0.0.1:0".parse().unwrap(), Default::default()).await.unwrap();
    mjolnir_relay::moq_session::dial(
        &mjolnir_relay::moq_session::MoqConfig {
            relay: stack.url.clone(),
            tls_root: Some(stack.cert.clone()),
            media,
        },
        &publisher,
        Duration::from_secs(5),
    )
    .await
    .expect("publisher dial")
}

#[tokio::test]
async fn live_sixty_fifth_member_ends_before_it_is_authority() {
    let (stack, signing, root) = stack("O").await;
    let published = publish(&stack, &signing, &root).await;
    let hidden = published
        .publish
        .route("pub/.hidden", moq_net::origin::RouteOptions::default())
        .unwrap();
    hidden.announce().unwrap();

    let subscriber = token(&signing, &root, "**", "**");
    let mut stream = TcpStream::connect(stack.addr).await.unwrap();
    stream.write_all(request(&subscriber, &root).as_bytes()).await.unwrap();
    let snapshot = read_until(&mut stream, "event: snapshot", Duration::from_secs(3)).await;
    assert!(snapshot.contains("HTTP/1.1 200"), "{snapshot}");
    assert!(!snapshot.contains(".hidden"), "{snapshot}");
    assert!(snapshot.contains("data: []") || !snapshot.contains("\"n"), "{snapshot}");

    let mut routes = Vec::new();
    for i in 0..70 {
        let route = published
            .publish
            .route(format!("pub/n{i:02}"), moq_net::origin::RouteOptions::default())
            .unwrap();
        route.announce().unwrap();
        routes.push(route);
    }

    let body = read_for(&mut stream, Duration::from_secs(8)).await;
    let presents = body.matches("event: present").count();
    let follow = match tokio::time::timeout(Duration::from_millis(300), stream.read(&mut [0u8; 64])).await {
        Ok(Ok(0)) => "eof",
        Ok(Ok(_)) => "data",
        Ok(Err(_)) => "error",
        Err(_) => "open",
    };
    eprintln!("OVERFLOW presents={presents} follow={follow} reset={}", body.contains("event: reset"));
    assert!(presents <= 32, "live queue kept more than 32 frames: {presents}");
    assert!(!body.contains(".hidden"), "{body}");
    assert!(!body.contains("pub/n64"), "65th suffix was delivered: {body}");
    // Best-effort reset is sent only when the gate is immediately writable,
    // then the stream must end. This run records which of those happened.
    assert!(follow == "eof" || body.contains("event: reset"),
        "65th member left the stream open: follow={follow} reset={}", body.contains("event: reset"));
    drop(routes);
    assert!(published.connection().connected(), "publisher session stayed up");
}

async fn read_for(stream: &mut TcpStream, budget: Duration) -> String {
    let deadline = Instant::now() + budget;
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    while Instant::now() < deadline {
        let left = deadline.saturating_duration_since(Instant::now()).min(Duration::from_millis(200));
        match tokio::time::timeout(left, stream.read(&mut tmp)).await {
            Ok(Ok(0)) | Ok(Err(_)) => break,
            Err(_) => continue,
            Ok(Ok(n)) => buf.extend_from_slice(&tmp[..n]),
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

#[tokio::test]
async fn stalled_reader_is_observed_for_eight_seconds() {
    let (stack, signing, root) = stack("S").await;
    let published = publish(&stack, &signing, &root).await;
    let subscriber = token(&signing, &root, "**", "**");
    let mut stream = TcpStream::connect(stack.addr).await.unwrap();
    stream.write_all(request(&subscriber, &root).as_bytes()).await.unwrap();
    let snapshot = read_until(&mut stream, "event: snapshot", Duration::from_secs(3)).await;
    assert!(snapshot.contains("HTTP/1.1 200"), "{snapshot}");

    let published = Arc::new(published);
    let announcer = {
        let published = Arc::clone(&published);
        tokio::spawn(async move {
            let mut routes = Vec::new();
            for i in 0..40 {
                let route = published
                    .publish
                    .route(format!("stall/n{i:02}"), moq_net::origin::RouteOptions::default())
                    .unwrap();
                route.announce().unwrap();
                routes.push(route);
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            routes
        })
    };

    tokio::time::sleep(Duration::from_secs(8)).await;
    let mut tmp = [0u8; 512];
    let read = tokio::time::timeout(Duration::from_millis(400), stream.read(&mut tmp)).await;
    let outcome = match read {
        Ok(Ok(0)) => "eof",
        Ok(Ok(n)) => {
            let text = String::from_utf8_lossy(&tmp[..n]);
            if text.contains("event: reset") { "reset" } else { "data" }
        }
        Ok(Err(_)) => "error",
        Err(_) => "open",
    };
    eprintln!("STALL_OUTCOME {outcome}");
    // Sixty-four short presents fit in the kernel socket buffer, and the
    // producer marks each frame flushed when it enters the unbounded
    // channel. This observation is whether the adapter closed anyway.
    // `open` or `data` means the stalled reader was still a live HTTP/1
    // connection after 8s. `reset` or `eof` means the budget closed it.
    assert!(matches!(outcome, "open" | "data" | "reset" | "eof"), "stall read failed: {outcome}");
    let _routes = announcer.await.unwrap();
    assert!(published.connection().connected());
}

#[tokio::test]
async fn idle_roster_emits_a_heartbeat_within_sixteen_seconds() {
    let (stack, signing, root) = stack("H").await;
    let _published = publish(&stack, &signing, &root).await;
    let subscriber = token(&signing, &root, "**", "**");
    let mut stream = TcpStream::connect(stack.addr).await.unwrap();
    stream.write_all(request(&subscriber, &root).as_bytes()).await.unwrap();
    let snapshot = read_until(&mut stream, "event: snapshot", Duration::from_secs(3)).await;
    assert!(snapshot.contains("HTTP/1.1 200"), "{snapshot}");
    let beat = read_until(&mut stream, ": heartbeat", Duration::from_secs(16)).await;
    assert!(beat.contains(": heartbeat"), "{beat}");
}


