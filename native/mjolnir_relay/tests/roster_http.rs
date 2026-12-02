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

fn follow_path(session: &mjolnir_relay::moq_session::Shared, name: &str) -> moq_net::origin::Following {
    session.subscribe.consume().follow(name, None).expect("follow")
}

/// The next `available` must resolve inside `budget`. A timeout fails the test.
async fn until_published(follow: &mut moq_net::origin::Following, budget: Duration) {
    match tokio::time::timeout(budget, follow.available()).await {
        Ok(Ok(Some(_))) => {}
        Ok(Ok(None)) => panic!("known path went offline before it was published"),
        Ok(Err(_)) => panic!("known path follow failed before it was published"),
        Err(_) => panic!("known path was not published inside {budget:?}"),
    }
}

/// The path that was handed out must go offline. Timeout, a replacement, or a
/// subscriber-side close are failures.
async fn until_offline(follow: &mut moq_net::origin::Following, budget: Duration) {
    match tokio::time::timeout(budget, follow.available()).await {
        Ok(Ok(None)) => {}
        Ok(Ok(Some(_))) => panic!("path was replaced instead of going offline"),
        Ok(Err(err)) => panic!("follow failed instead of reporting offline: {err}"),
        Err(_) => panic!("follow did not go offline inside {budget:?}; an elapsed timeout is not closure"),
    }
}

async fn stays_unpublished(follow: &mut moq_net::origin::Following, budget: Duration) {
    match tokio::time::timeout(budget, follow.available()).await {
        Err(_) => {}
        Ok(Ok(Some(_))) => panic!("a path that must stay unpublished became available"),
        Ok(Ok(None)) => panic!("negative follow ended before the bound"),
        Ok(Err(_)) => panic!("negative follow failed before the bound"),
    }
}

/// Opus sendonly offer, minted the same way the WHIP client does.
fn opus_offer() -> String {
    let crypto = rind_str0m::default_provider().expect("rind crypto provider");
    let mut rtc = str0m::RtcConfig::new()
        .set_crypto_provider(Arc::new(crypto))
        .set_dtls_version(str0m::config::DtlsVersion::Dtls12)
        .clear_codecs()
        .enable_opus(true, false)
        .build(std::time::Instant::now());
    let mut api = rtc.sdp_api();
    api.add_media(str0m::media::MediaKind::Audio, str0m::media::Direction::SendOnly, None, None, None);
    let (offer, _pending) = api.apply().expect("opus offer");
    offer.to_sdp_string()
}

struct HttpResponse {
    status: u16,
    body: String,
}

async fn http_exchange(addr: std::net::SocketAddr, request: &str, budget: Duration) -> HttpResponse {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    let deadline = Instant::now() + budget;
    let header_end = loop {
        if Instant::now() >= deadline {
            panic!("HTTP headers did not finish: {}", String::from_utf8_lossy(&raw));
        }
        if let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        read_some(&mut stream, &mut raw, deadline).await;
    };
    let head = String::from_utf8_lossy(&raw[..header_end]).into_owned();
    let status: u16 = head
        .split_whitespace()
        .nth(1)
        .unwrap_or("0")
        .parse()
        .unwrap_or(0);
    let headers_end = head.find("\r\n\r\n").unwrap_or(head.len());
    let header_text = &head[..headers_end];
    let mut body = raw[header_end..].to_vec();
    if header_value(header_text, "transfer-encoding").eq_ignore_ascii_case("chunked") {
        body = read_chunked(&mut stream, body, deadline).await;
    } else if let Ok(len) = header_value(header_text, "content-length").parse::<usize>() {
        while body.len() < len {
            if Instant::now() >= deadline {
                panic!("HTTP body stopped at {} of {len}", body.len());
            }
            read_some(&mut stream, &mut body, deadline).await;
        }
        body.truncate(len);
    }
    HttpResponse { status, body: String::from_utf8_lossy(&body).into_owned() }
}

fn header_value<'a>(headers: &'a str, name: &str) -> &'a str {
    headers
        .lines()
        .find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name).then(|| value.trim())
        })
        .unwrap_or("")
}

async fn read_some(stream: &mut TcpStream, buf: &mut Vec<u8>, deadline: Instant) {
    let mut tmp = [0u8; 2048];
    let left = deadline.saturating_duration_since(Instant::now());
    match tokio::time::timeout(left, stream.read(&mut tmp)).await {
        Ok(Ok(0)) => panic!("HTTP connection closed before the expected bytes: {}", String::from_utf8_lossy(buf)),
        Ok(Ok(n)) => buf.extend_from_slice(&tmp[..n]),
        Ok(Err(err)) => panic!("HTTP read error: {err}"),
        Err(_) => panic!("HTTP read elapsed: {}", String::from_utf8_lossy(buf)),
    }
}

async fn read_chunked(stream: &mut TcpStream, mut pending: Vec<u8>, deadline: Instant) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let line_at = loop {
            if let Some(at) = pending.windows(2).position(|w| w == b"\r\n") {
                break at;
            }
            if Instant::now() >= deadline {
                panic!("chunk size did not finish");
            }
            read_some(stream, &mut pending, deadline).await;
        };
        let line = String::from_utf8_lossy(&pending[..line_at]).into_owned();
        let size = usize::from_str_radix(line.split(';').next().unwrap_or("").trim(), 16).expect("chunk size");
        let mut rest = pending[line_at + 2..].to_vec();
        if size == 0 {
            return out;
        }
        while rest.len() < size + 2 {
            if Instant::now() >= deadline {
                panic!("chunk payload did not finish");
            }
            read_some(stream, &mut rest, deadline).await;
        }
        out.extend_from_slice(&rest[..size]);
        pending = rest[size + 2..].to_vec();
    }
}

struct Sse {
    stream: TcpStream,
    pending: Vec<u8>,
    chunked: bool,
    decoded: Vec<u8>,
}

struct SseFrame {
    event: String,
    data: String,
}

impl Sse {
    async fn open(addr: std::net::SocketAddr, request: &str, budget: Duration) -> (u16, Self) {
        let mut stream = TcpStream::connect(addr).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut raw = Vec::new();
        let deadline = Instant::now() + budget;
        let header_end = loop {
            if let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                break at + 4;
            }
            if Instant::now() >= deadline {
                panic!("roster headers did not finish: {}", String::from_utf8_lossy(&raw));
            }
            read_some(&mut stream, &mut raw, deadline).await;
        };
        let head = String::from_utf8_lossy(&raw[..header_end]).into_owned();
        let status = head.split_whitespace().nth(1).unwrap_or("0").parse().unwrap_or(0);
        let chunked = header_value(&head, "transfer-encoding").eq_ignore_ascii_case("chunked");
        Ok::<_, ()>((status, Self { stream, pending: raw[header_end..].to_vec(), chunked, decoded: Vec::new() }))
            .unwrap()
    }

    /// One SSE event, ending at the blank line. Returns when the body ends instead.
    async fn frame_or_end(&mut self, budget: Duration) -> Result<SseFrame, &'static str> {
        let deadline = Instant::now() + budget;
        loop {
            if let Some(frame) = take_frame(&mut self.decoded) {
                return Ok(frame);
            }
            if Instant::now() >= deadline {
                return Err("timeout");
            }
            if self.chunked {
                match take_chunk(&mut self.pending) {
                    Some(Chunk::Data(bytes)) => self.decoded.extend_from_slice(&bytes),
                    Some(Chunk::End) => return Err("eof"),
                    None => {
                        let left = deadline.saturating_duration_since(Instant::now());
                        let mut tmp = [0u8; 2048];
                        match tokio::time::timeout(left, self.stream.read(&mut tmp)).await {
                            Ok(Ok(0)) => return Err("eof"),
                            Ok(Ok(n)) => self.pending.extend_from_slice(&tmp[..n]),
                            Ok(Err(_)) => return Err("reset"),
                            Err(_) => return Err("timeout"),
                        }
                    }
                }
            } else {
                let left = deadline.saturating_duration_since(Instant::now());
                let mut tmp = [0u8; 2048];
                match tokio::time::timeout(left, self.stream.read(&mut tmp)).await {
                    Ok(Ok(0)) => return Err("eof"),
                    Ok(Ok(n)) => self.decoded.extend_from_slice(&tmp[..n]),
                    Ok(Err(_)) => return Err("reset"),
                    Err(_) => return Err("timeout"),
                }
            }
        }
    }

    async fn frame(&mut self, budget: Duration) -> SseFrame {
        match self.frame_or_end(budget).await {
            Ok(frame) => frame,
            Err(why) => panic!("roster frame did not complete ({why})"),
        }
    }
}

enum Chunk {
    Data(Vec<u8>),
    End,
}

fn take_chunk(pending: &mut Vec<u8>) -> Option<Chunk> {
    let at = pending.windows(2).position(|w| w == b"\r\n")?;
    let line = std::str::from_utf8(&pending[..at]).ok()?;
    let size = usize::from_str_radix(line.split(';').next()?.trim(), 16).ok()?;
    let rest = at + 2;
    if size == 0 {
        return Some(Chunk::End);
    }
    if pending.len() < rest + size + 2 {
        return None;
    }
    let data = pending[rest..rest + size].to_vec();
    pending.drain(..rest + size + 2);
    Some(Chunk::Data(data))
}

fn take_frame(buf: &mut Vec<u8>) -> Option<SseFrame> {
    let at = buf.windows(2).position(|w| w == b"\n\n")?;
    let text = String::from_utf8_lossy(&buf[..at]).into_owned();
    buf.drain(..at + 2);
    let mut event = String::new();
    let mut data = String::new();
    for line in text.split('\n') {
        let line = line.trim_end_matches('\r');
        if let Some(value) = line.strip_prefix("event:") {
            event = value.trim().to_string();
        } else if let Some(value) = line.strip_prefix("data:") {
            data.push_str(value.trim());
        }
    }
    Some(SseFrame { event, data })
}

fn whip_request(token: &str, root: &str, room: &str, broadcast: &str, offer: &str) -> String {
    format!(
        "POST /whip/{room}/{broadcast} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nX-Mjolnir-Root: {root}\r\nContent-Type: application/sdp\r\nAccept: application/sdp\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{offer}",
        offer.len()
    )
}

/// A real WHIP offer starts a media runner and announces a known path. An invalid
/// key reload is `Err` and the next POST is refused. That runner keeps the path
/// up. Drain closes the pooled session; a later independent announce is still served.
#[tokio::test]
async fn live_media_survives_invalid_reload_until_drain() {
    let (live, root) = live_relay(11, "reload").await;
    let room = "reload";
    let marker = "cam/live";
    let publisher = token(&live.signing, &root, "cam/**", "cam/**");
    let subscriber = token(&live.signing, &root, "cam/**", "**");
    let watch = dial_token(&live, &subscriber).await;
    assert!(watch.connection().connected());
    let mut follow = follow_path(&watch, marker);

    let offer = opus_offer();
    let posted = http_exchange(
        live.addr,
        &whip_request(&publisher, &root, room, marker, &offer),
        Duration::from_secs(5),
    )
    .await;
    assert_eq!(posted.status, 201, "WHIP did not accept the real offer: {} {}", posted.status, posted.body);
    assert!(posted.body.contains("m=audio"), "WHIP answer was not SDP: {}", posted.body);
    let ready = Instant::now() + Duration::from_secs(3);
    while live.edge.runner_count() < 1 {
        assert!(Instant::now() < ready, "media runner never started");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    until_published(&mut follow, Duration::from_secs(3)).await;
    let runners = live.edge.runner_count();
    assert!(runners >= 1);

    let bad = live._dir.path().join("keys.json");
    std::fs::write(&bad, "not-keys").unwrap();
    let reloaded = live.edge.reload_keys(&bad);
    assert!(reloaded.is_err(), "invalid key reload must fail closed: {reloaded:?}");
    assert!(!live.edge.admissions_open());

    let again = opus_offer();
    let refused = http_exchange(
        live.addr,
        &whip_request(&publisher, &root, room, "cam/refused", &again),
        Duration::from_secs(3),
    )
    .await;
    assert_eq!(refused.status, 403, "new POST was not refused: {} {}", refused.status, refused.body);
    assert!(refused.body.contains("bad_token"), "refusal was not bad_token: {}", refused.body);
    assert!(live.edge.runner_count() >= 1, "invalid reload stopped the old runner");
    assert!(watch.connection().connected(), "the receiver died during the invalid reload");
    let mut still = follow_path(&watch, marker);
    until_published(&mut still, Duration::from_secs(2)).await;

    let pooled = live.edge.watch_pooled_close(&publisher).expect("the media session was not pooled");
    live.edge.drain();
    match tokio::time::timeout(Duration::from_secs(2), pooled).await {
        Ok(()) => {}
        Err(_) => panic!("pooled relay session did not close; an elapsed timeout is not closure"),
    }
    until_offline(&mut follow, Duration::from_secs(3)).await;
    assert!(watch.connection().connected(), "drain closed the independent receiver");
    let settled = Instant::now() + Duration::from_secs(2);
    while live.edge.link_count() != 0 || live.edge.runner_count() != 0 {
        assert!(Instant::now() < settled, "pooled link or runner stayed after the session closed");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let later = token(&live.signing, &root, "after/**", "after/**");
    let later_pub = dial_token(&live, &later).await;
    let route = later_pub
        .publish
        .route("after/drain", moq_net::origin::RouteOptions::default())
        .expect("post-drain route");
    route.announce().expect("post-drain announce");
    let later_sub = dial_token(&live, &token(&live.signing, &root, "after/**", "after/**")).await;
    let mut later_follow = follow_path(&later_sub, "after/drain");
    until_published(&mut later_follow, Duration::from_secs(3)).await;
    assert!(later_sub.connection().connected(), "fixture relay was gone after drain");
    assert_eq!(live.edge.link_count(), 0, "the drained edge grew a new link");
    drop(route);
    drop(later_pub);
}

/// Same canonical owner and the same room name are two identities:
/// `t/<owner>/~open/<room>` and `t/<owner>/<room>`. Each side's own path is
/// present. The other path is absent. The edge still refuses the protected root.
#[tokio::test]
async fn open_and_protected_same_name_do_not_cross_announce() {
    let (live, open_root) = live_relay(12, "mixroom").await;
    let owner = open_root.split('/').nth(1).unwrap().to_string();
    let protected_root = format!("t/{owner}/mixroom");
    let open_only = "open/only";
    let protected_only = "prot/only";

    let open_sub = token(&live.signing, &open_root, "open/**", "**");
    let (status, mut open_sse) = Sse::open(live.addr, &request(&open_sub, &open_root), Duration::from_secs(3)).await;
    assert_eq!(status, 200, "open roster was not accepted");
    let snapshot = open_sse.frame(Duration::from_secs(3)).await;
    assert_eq!(snapshot.event, "snapshot", "first complete frame was not the snapshot: {}", snapshot.event);
    let listed: Vec<String> = serde_json::from_str(&snapshot.data).expect("snapshot JSON");
    assert!(listed.is_empty(), "snapshot was not empty before either side published: {listed:?}");

    let open_session = dial_token(&live, &token(&live.signing, &open_root, "open/**", "open/**")).await;
    let prot_session = dial_token(&live, &token(&live.signing, &protected_root, "prot/**", "prot/**")).await;
    let prot_watch = dial_token(&live, &token(&live.signing, &protected_root, "prot/**", "**")).await;
    let open_route = open_session
        .publish
        .route(open_only, moq_net::origin::RouteOptions::default())
        .expect("open route");
    open_route.announce().expect("open announce");
    let prot_route = prot_session
        .publish
        .route(protected_only, moq_net::origin::RouteOptions::default())
        .expect("protected route");
    prot_route.announce().expect("protected announce");

    let mut saw_open = false;
    let deadline = Instant::now() + Duration::from_secs(3);
    while !saw_open && Instant::now() < deadline {
        let frame = open_sse.frame(deadline.saturating_duration_since(Instant::now())).await;
        if frame.event == "snapshot" {
            let paths: Vec<String> = serde_json::from_str(&frame.data).expect("snapshot JSON");
            assert!(!paths.iter().any(|path| path == protected_only), "open snapshot listed {protected_only}: {paths:?}");
            saw_open = paths.iter().any(|path| path == open_only);
        } else {
            let path: String = serde_json::from_str(&frame.data).unwrap_or_default();
            assert_ne!(path, protected_only, "open roster received the protected path in {}", frame.event);
            if frame.event == "present" && path == open_only {
                saw_open = true;
            }
        }
    }
    assert!(saw_open, "open roster never completed a frame containing {open_only}");

    let mut prot_own = follow_path(&prot_watch, protected_only);
    let mut prot_cross = follow_path(&prot_watch, open_only);
    until_published(&mut prot_own, Duration::from_secs(3)).await;
    stays_unpublished(&mut prot_cross, Duration::from_millis(500)).await;
    match open_sse.frame_or_end(Duration::from_millis(400)).await {
        Err("timeout") => {}
        Ok(frame) => {
            let path: String = serde_json::from_str(&frame.data).unwrap_or_default();
            assert_ne!(path, protected_only, "open roster gained {protected_only} in {} while both publishers were live", frame.event);
        }
        Err(why) => panic!("open roster ended while both publishers were live: {why}"),
    }
    assert!(open_session.connection().connected(), "open publisher died");
    assert!(prot_session.connection().connected(), "protected publisher died");
    assert!(prot_watch.connection().connected(), "protected receiver died");

    let protected_edge = http_exchange(live.addr, &request(&token(&live.signing, &protected_root, "prot/**", "**"), &protected_root), Duration::from_secs(2)).await;
    assert_eq!(protected_edge.status, 403, "protected root was admitted: {}", protected_edge.body);
    assert!(protected_edge.body.contains("room_not_open"), "protected refusal was not room_not_open: {}", protected_edge.body);

    drop(open_route);
    let gone = open_sse.frame(Duration::from_secs(3)).await;
    assert_eq!(gone.event, "absent", "leave frame was not absent: {}", gone.event);
    let gone_path: String = serde_json::from_str(&gone.data).expect("absent payload");
    assert_eq!(gone_path, open_only, "absent payload was not {open_only}: {gone_path}");
    let mut prot_still = follow_path(&prot_watch, protected_only);
    until_published(&mut prot_still, Duration::from_secs(2)).await;
    stays_unpublished(&mut prot_cross, Duration::from_millis(400)).await;
    drop(prot_route);
}
