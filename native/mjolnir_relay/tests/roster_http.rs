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
    let edge_refs = Arc::clone(&edge);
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
    drop(narrow_stream);
    drop(foreign_stream);
    drop(fifth);
    for _ in 0..40 {
        if edge_refs.roster_drives() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(edge_refs.roster_drives(), 0, "roster drivers still running after the bodies dropped");
    assert_eq!(edge_refs.refs(&subscriber), 0, "roster seats kept the subscriber hold");
    assert!(published.connection().connected(), "closing rosters did not close the publisher");
}

/// A second alice/cam with an explicit instance and a higher link priority, while the
/// first route is still announced. moq-lite-05/06 mints one instance per announcement,
/// so a preferred replacement is a restart: absent then present of the same path.
/// The edge forwards that. It does not debounce it into a silent stay.
#[tokio::test]
async fn same_path_replacement_is_the_relay_restart() {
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
    let owner = bs58::encode([9u8; 32]).into_string();
    let root = format!("t/{owner}/~open/roster");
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

    let dial = |token: String| {
        let url = url.clone();
        let cert = cert.clone();
        async move {
            mjolnir_relay::moq_session::dial(
                &mjolnir_relay::moq_session::MoqConfig {
                    relay: url,
                    tls_root: Some(cert),
                    media: moq_webrtc::Server::bind("127.0.0.1:0".parse().unwrap(), Default::default())
                        .await
                        .unwrap(),
                },
                &token,
                Duration::from_secs(5),
            )
            .await
            .expect("dial")
        }
    };

    let alice = token(&signing, &root, "alice/**", "alice/**");
    let first = dial(alice.clone()).await;
    let old = first
        .publish
        .route("alice/cam", moq_net::origin::RouteOptions::default())
        .expect("old route");
    old.announce().expect("old announce");
    let bob = token(&signing, &root, "bob/**", "bob/**");
    let other = dial(bob).await;
    let bob_route = other
        .publish
        .route("bob/cam", moq_net::origin::RouteOptions::default())
        .expect("bob route");
    bob_route.announce().expect("bob announce");

    let subscriber = token(&signing, &root, "alice/**", "alice/**");
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(request(&subscriber, &root).as_bytes()).await.unwrap();
    let snapshot = read_until(&mut stream, "event: snapshot", Duration::from_secs(3)).await;
    assert!(snapshot.contains("alice/cam"), "{snapshot}");
    assert!(!snapshot.contains("bob/cam"), "narrow grant listed bob: {snapshot}");

    let instance: moq_net::Instance = "alice-cam-explicit".parse().expect("instance");
    let preferred = dial(alice).await;
    let producer = preferred.clone().publish.with_priority(moq_net::origin::Priority::new(1));
    let replacement = producer
        .route(
            "alice/cam",
            moq_net::origin::RouteOptions::default().with_instance(instance, 1),
        )
        .expect("replacement route");
    replacement.announce().expect("replacement announce");
    tokio::time::sleep(Duration::from_millis(100)).await;
    drop(old);

    let follow = read_until(&mut stream, "event: present", Duration::from_secs(3)).await;
    let absent_at = follow.find("event: absent");
    let present_at = follow.find("event: present");
    let churn = absent_at.is_some_and(|absent| present_at.is_some_and(|present| absent < present) && follow.contains("alice/cam"));
    eprintln!("REPLACEMENT_WIRE churn={churn} body={follow}");
    assert!(
        churn,
        "lite relay did not restart alice/cam as absent-then-present; contract gap would be a silent stay. body={follow}"
    );
    assert!(first.connection().connected(), "dropping the old route closed the first session");
    assert!(preferred.connection().connected(), "replacement session dropped");
    assert!(other.connection().connected(), "bob's session was closed by alice's restart");
}

/// POLLHUP on one accepted socket trips only that connection. A pipelined
/// second request on another connection is still read whole: the watcher
/// never recv's.
#[tokio::test]
async fn hangup_is_per_socket_and_pipeline_bytes_stay() {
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
    let owner = bs58::encode([3u8; 32]).into_string();
    let root = format!("t/{owner}/~open/roster");
    let keys = Arc::new(Mutex::new(KeySet { keys: vec![Arc::new(signing.public().unwrap())] }));
    mjolnir_relay::spawn_web_decider(
        admissions,
        keys,
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(true)),
        mjolnir_relay::DEFAULT_MAX_TTL,
    );
    let url = url::Url::parse(&format!("https://localhost:{}", quic.port())).unwrap();
    let edge = mjolnir_relay::edge::Edge::new(KeySet { keys: vec![Arc::new(signing.public().unwrap())] });
    edge.set_moq(mjolnir_relay::moq_session::MoqConfig {
        relay: url.clone(),
        tls_root: Some(cert.clone()),
        media: moq_webrtc::Server::bind("127.0.0.1:0".parse().unwrap(), Default::default()).await.unwrap(),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(mjolnir_relay::edge_http::serve(listener, edge.router()));
    let published = mjolnir_relay::moq_session::dial(
        &mjolnir_relay::moq_session::MoqConfig {
            relay: url,
            tls_root: Some(cert),
            media: moq_webrtc::Server::bind("127.0.0.1:0".parse().unwrap(), Default::default()).await.unwrap(),
        },
        &token(&signing, &root, "alice/**", "alice/**"),
        Duration::from_secs(5),
    )
    .await
    .expect("publisher");
    let route = published
        .publish
        .route("alice/cam", moq_net::origin::RouteOptions::default())
        .expect("route");
    route.announce().expect("announce");
    let subscriber = token(&signing, &root, "alice/**", "**");
    let one = request(&subscriber, &root);

    let mut left = TcpStream::connect(addr).await.unwrap();
    left.write_all(one.as_bytes()).await.unwrap();
    let left_snap = read_until(&mut left, "event: snapshot", Duration::from_secs(3)).await;
    assert!(left_snap.contains("alice/cam"), "empty GET body ended the stream: {left_snap}");

    let mut right = TcpStream::connect(addr).await.unwrap();
    right.write_all(one.as_bytes()).await.unwrap();
    let right_snap = read_until(&mut right, "event: snapshot", Duration::from_secs(3)).await;
    assert!(right_snap.contains("alice/cam"), "{right_snap}");

    // The first response must finish before hyper reads the next request.
    // A refused roster ends. The following roster must still parse, which
    // fails if the hangup dup consumed those bytes.
    let bad = request(&subscriber, "t/not-the-root");
    let mut piped = TcpStream::connect(addr).await.unwrap();
    piped.write_all(format!("{bad}{one}").as_bytes()).await.unwrap();
    let refused = read_until(&mut piped, "event: snapshot", Duration::from_secs(3)).await;
    assert!(
        (refused.contains("403") || refused.contains("unexpected_root")) && refused.contains("alice/cam"),
        "pipelined roster lost its request bytes: {refused}"
    );

    drop(left);
    let extra = published
        .publish
        .route("alice/extra", moq_net::origin::RouteOptions::default())
        .expect("extra");
    extra.announce().expect("extra announce");
    let followed = read_until(&mut right, "alice/extra", Duration::from_secs(3)).await;
    assert!(followed.contains("alice/extra"), "sibling roster died with the other socket: {followed}");
    assert!(published.connection().connected(), "publisher media session died with a roster socket");
}

struct AbortJoin(tokio::task::AbortHandle);

impl Drop for AbortJoin {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct LiveRelay {
    cert: PathBuf,
    url: url::Url,
    signing: Key,
    edge: std::sync::Arc<mjolnir_relay::edge::Edge>,
    addr: std::net::SocketAddr,
    _guard: AbortJoin,
    _dir: tempfile::TempDir,
}

async fn live_relay(owner_byte: u8, room: &str) -> (LiveRelay, String) {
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
    let guard = AbortJoin(join.abort_handle());
    drop(join);
    ready.wait().await.unwrap();
    let signing = Key::generate(Algorithm::EdDSA, None).unwrap();
    let owner = bs58::encode([owner_byte; 32]).into_string();
    let root = format!("t/{owner}/~open/{room}");
    let keys = Arc::new(Mutex::new(KeySet { keys: vec![Arc::new(signing.public().unwrap())] }));
    mjolnir_relay::spawn_web_decider(
        admissions,
        keys,
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(true)),
        mjolnir_relay::DEFAULT_MAX_TTL,
    );
    let url = url::Url::parse(&format!("https://localhost:{}", quic.port())).unwrap();
    let edge = mjolnir_relay::edge::Edge::new(KeySet { keys: vec![Arc::new(signing.public().unwrap())] });
    edge.set_moq(mjolnir_relay::moq_session::MoqConfig {
        relay: url.clone(),
        tls_root: Some(cert.clone()),
        media: moq_webrtc::Server::bind("127.0.0.1:0".parse().unwrap(), Default::default()).await.unwrap(),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(mjolnir_relay::edge_http::serve(listener, edge.router()));
    (
        LiveRelay { cert, url, signing, edge, addr, _guard: guard, _dir: dir },
        root,
    )
}

async fn dial_token(live: &LiveRelay, minted: &str) -> mjolnir_relay::moq_session::Shared {
    mjolnir_relay::moq_session::dial(
        &mjolnir_relay::moq_session::MoqConfig {
            relay: live.url.clone(),
            tls_root: Some(live.cert.clone()),
            media: moq_webrtc::Server::bind("127.0.0.1:0".parse().unwrap(), Default::default()).await.unwrap(),
        },
        minted,
        Duration::from_secs(5),
    )
    .await
    .expect("dial")
}

async fn path_available(session: &mjolnir_relay::moq_session::Shared, name: &str, budget: Duration) -> bool {
    let follow = session.subscribe.consume().follow(name, None).expect("follow");
    matches!(tokio::time::timeout(budget, follow.available()).await, Ok(Ok(Ok(_))))
}

/// A live roster stays on the session that already authenticated. An invalid
/// key reload is asserted as `Err` and closes new admissions. Drain then ends
/// that forwarding and releases the pool. Nothing in the snapshot is restored.
#[tokio::test]
async fn live_roster_survives_invalid_reload_until_drain() {
    let (live, root) = live_relay(11, "reload").await;
    let publisher = token(&live.signing, &root, "alice/**", "alice/**");
    let published = dial_token(&live, &publisher).await;
    let route = published
        .publish
        .route("alice/cam", moq_net::origin::RouteOptions::default())
        .expect("route");
    route.announce().expect("announce");

    let subscriber = token(&live.signing, &root, "alice/**", "**");
    let mut stream = TcpStream::connect(live.addr).await.unwrap();
    stream.write_all(request(&subscriber, &root).as_bytes()).await.unwrap();
    let snapshot = read_until(&mut stream, "event: snapshot", Duration::from_secs(3)).await;
    assert!(snapshot.contains("alice/cam"), "{snapshot}");
    assert_eq!(live.edge.link_count(), 1);
    assert_eq!(live.edge.runner_count(), 0);

    let bad = live._dir.path().join("keys.json");
    std::fs::write(&bad, "not-keys").unwrap();
    let reloaded = live.edge.reload_keys(&bad);
    assert!(reloaded.is_err(), "invalid key reload must fail closed: {reloaded:?}");
    assert!(!live.edge.admissions_open());

    let mut refused = TcpStream::connect(live.addr).await.unwrap();
    refused.write_all(request(&subscriber, &root).as_bytes()).await.unwrap();
    let refused_body = read_until(&mut refused, "\r\n\r\n", Duration::from_secs(2)).await;
    assert!(
        refused_body.contains("403"),
        "new roster was admitted after the invalid reload: {refused_body}"
    );
    assert!(!refused_body.contains("event: snapshot"), "{refused_body}");

    let late = published
        .publish
        .route("alice/late", moq_net::origin::RouteOptions::default())
        .expect("late route");
    late.announce().expect("late announce");
    let forwarded = read_until(&mut stream, "alice/late", Duration::from_secs(3)).await;
    assert!(
        forwarded.contains("alice/late"),
        "already-authenticated roster stopped forwarding after the refused reload: {forwarded}"
    );

    live.edge.drain();
    let ended = read_until(&mut stream, "this-needle-is-absent", Duration::from_secs(2)).await;
    assert!(
        !ended.contains("alice/after-drain"),
        "drain left the roster stream open: {ended}"
    );
    let mut tmp = [0u8; 64];
    let eof = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut tmp)).await;
    assert!(matches!(eof, Ok(Ok(0)) | Ok(Err(_)) | Err(_)), "roster socket stayed readable after drain: {eof:?}");
    for _ in 0..40 {
        if live.edge.roster_drives() == 0 && live.edge.link_count() == 0 && live.edge.refs(&subscriber) == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(live.edge.roster_drives(), 0);
    assert_eq!(live.edge.refs(&subscriber), 0);
    assert_eq!(live.edge.link_count(), 0);
    assert_eq!(live.edge.runner_count(), 0);
    assert_eq!(live.edge.session_count(), 0);
    drop(route);
    drop(late);
    drop(published);
}

/// Same canonical owner and room name are two identities:
/// `t/<owner>/~open/<room>` and `t/<owner>/<room>`. Each side sees only its
/// own announce. The edge still refuses the protected root.
#[tokio::test]
async fn open_and_protected_same_name_do_not_cross_announce() {
    let (live, open_root) = live_relay(12, "mixroom").await;
    let owner = open_root.split('/').nth(1).unwrap().to_string();
    let protected_root = format!("t/{owner}/mixroom");

    let open_pub = token(&live.signing, &open_root, "alice/**", "alice/**");
    let open_session = dial_token(&live, &open_pub).await;
    let prot_pub = token(&live.signing, &protected_root, "alice/**", "alice/**");
    let prot_session = dial_token(&live, &prot_pub).await;
    let prot_watch = dial_token(&live, &token(&live.signing, &protected_root, "alice/**", "alice/**")).await;

    let prot_route = prot_session
        .publish
        .route("alice/cam", moq_net::origin::RouteOptions::default())
        .expect("protected route");
    prot_route.announce().expect("protected announce");
    assert!(
        path_available(&prot_watch, "alice/cam", Duration::from_secs(3)).await,
        "protected subscriber missed its own announce"
    );

    let open_sub = token(&live.signing, &open_root, "alice/**", "**");
    let mut open_stream = TcpStream::connect(live.addr).await.unwrap();
    open_stream.write_all(request(&open_sub, &open_root).as_bytes()).await.unwrap();
    let open_snapshot = read_until(&mut open_stream, "event: snapshot", Duration::from_secs(3)).await;
    assert!(open_snapshot.contains("HTTP/1.1 200"), "{open_snapshot}");
    assert!(
        !open_snapshot.contains("alice/cam"),
        "open roster listed the protected announce: {open_snapshot}"
    );

    let mut prot_edge = TcpStream::connect(live.addr).await.unwrap();
    prot_edge
        .write_all(request(&prot_pub, &protected_root).as_bytes())
        .await
        .unwrap();
    let prot_http = read_until(&mut prot_edge, "\r\n\r\n", Duration::from_secs(2)).await;
    assert!(
        prot_http.contains("403") || prot_http.contains("room_not_open"),
        "protected root was admitted by the edge: {prot_http}"
    );

    let open_route = open_session
        .publish
        .route("alice/cam", moq_net::origin::RouteOptions::default())
        .expect("open route");
    open_route.announce().expect("open announce");
    let open_present = read_until(&mut open_stream, "alice/cam", Duration::from_secs(3)).await;
    assert!(open_present.contains("alice/cam"), "open roster missed its own announce: {open_present}");
    assert!(
        path_available(&prot_watch, "alice/cam", Duration::from_millis(500)).await,
        "protected live control died when the open room announced the same path"
    );

    drop(open_route);
    let open_absent = read_until(&mut open_stream, "event: absent", Duration::from_secs(3)).await;
    assert!(open_absent.contains("alice/cam"), "open leave did not arrive: {open_absent}");
    assert!(
        path_available(&prot_watch, "alice/cam", Duration::from_secs(2)).await,
        "dropping the open route removed the protected announce"
    );
    drop(prot_route);
    assert!(
        !path_available(&prot_watch, "alice/cam", Duration::from_millis(800)).await,
        "protected subscriber still saw alice/cam after its own route was dropped"
    );
    let after = read_until(&mut open_stream, "event: present", Duration::from_millis(400)).await;
    assert!(
        !after.contains("alice/cam"),
        "open roster gained the protected leave or a cross announce: {after}"
    );
}
