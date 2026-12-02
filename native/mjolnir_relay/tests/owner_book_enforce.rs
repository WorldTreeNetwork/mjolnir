//! Phase `owner_book` on real loopback WebTransport and Iroh sessions.
//!
//! Each test builds the product wiring: `Enforcement::from_limits`, the lite-06
//! profile, `install_runtime`, the cluster setup hold, the product web decider,
//! and `IrohSessions::with_enforcer`. The observer and root map are process
//! globals, so the tests in this binary run one at a time.
//! Tokens stay in memory and are not printed.
use std::net::SocketAddr;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use moq_auth::{Algorithm, Claims, Key, KeySet};
use mjolnir_relay::{Enforcement, Enforcer};

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn owner(byte: u8) -> String {
    bs58::encode([byte; 32]).into_string()
}

fn sign(key: &Key, byte: u8) -> String {
    let now = kio::clock::wall();
    let claims = Claims::default()
        .with_root(format!("t/{}", owner(byte)))
        .with_publish(["**".parse().unwrap()])
        .with_subscribe(["**".parse().unwrap()])
        .with_issued(now)
        .with_expires(now + Duration::from_secs(300));
    key.sign(&claims).unwrap()
}

/// Production numbers unless overridden.
fn book_limits(overrides: &[(&'static str, &'static str)]) -> mjolnir_relay::Limits {
    let mut pairs: Vec<(&str, &str)> = vec![
        ("MJOLNIR_RELAY_MINT_PER_MIN", "120"),
        ("MJOLNIR_RELAY_MINT_FAIL_PER_MIN", "60"),
        ("MJOLNIR_RELAY_MINT_FAIL_BURST", "10"),
        ("MJOLNIR_RELAY_MINT_INFLIGHT", "4"),
        ("MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL", "32"),
        ("MJOLNIR_RELAY_MAX_OWNERS", "4096"),
        ("MJOLNIR_RELAY_MAX_SESSIONS", "64"),
        ("MJOLNIR_RELAY_MAX_PULLS", "48"),
        ("MJOLNIR_RELAY_INGRESS_BPS", "32000000"),
        ("MJOLNIR_RELAY_EGRESS_BPS", "64000000"),
        ("MJOLNIR_RELAY_BURST_MS", "2000"),
        ("MJOLNIR_RELAY_ROOM_BREAKOUT", "64"),
    ];
    for (key, value) in overrides {
        pairs.iter_mut().find(|(k, _)| k == key).expect("known key").1 = value;
    }
    mjolnir_relay::Limits::owner_book_from(&pairs)
}

struct Harness {
    enforcer: Arc<Enforcer>,
    quic: SocketAddr,
    relay_addr: iroh::EndpointAddr,
    client: iroh::Endpoint,
    signing: Key,
    router: iroh::protocol::Router,
    trigger: moq_relay::shutdown::Trigger,
    _dir: tempfile::TempDir,
}

impl Harness {
    async fn start(limits: mjolnir_relay::Limits) -> Self {
        Self::start_with_generation(limits, 1).await
    }

    /// As `main` does: the export generation comes from the state directory.
    async fn start_with_generation(limits: mjolnir_relay::Limits, generation: u64) -> Self {
        let Enforcement::Book(enforcer) = Enforcement::from_limits_with_generation(&limits, generation) else {
            panic!("owner_book limits did not start a book");
        };
        moq_relay::set_lite06_only(true);
        enforcer.install_runtime();

        let dir = tempfile::tempdir().unwrap();
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = rcgen::CertificateParams::new(vec!["localhost".into()]).unwrap().self_signed(&key).unwrap();
        std::fs::write(dir.path().join("cert.pem"), cert.pem()).unwrap();
        std::fs::write(dir.path().join("key.pem"), key.serialize_pem()).unwrap();
        let _ = moq_tokio::crypto::install_default();

        let mut config = moq_relay::Config::default();
        config.listen.bind = Some("127.0.0.1:0".parse().unwrap());
        config.listen.tls.cert = vec![dir.path().join("cert.pem")];
        config.listen.tls.key = vec![dir.path().join("key.pem")];
        config.web.ws = false;
        let mut relay = moq_relay::Relay::load(config).await.unwrap().with_signals(false);
        relay.cluster().set_setup_admit(enforcer.admit_root());
        let quic = relay.quic_addr().unwrap();
        let admissions = relay.admissions().unwrap();
        let cluster = relay.cluster().clone();
        let trigger = relay.shutdown_trigger().clone();
        let ready = relay.ready();
        tokio::spawn(relay.run());
        ready.wait().await.unwrap();

        let signing = Key::generate(Algorithm::EdDSA, None).unwrap();
        let keys = Arc::new(Mutex::new(KeySet { keys: vec![Arc::new(signing.public().unwrap())] }));
        mjolnir_relay::spawn_web_decider(
            admissions,
            keys.clone(),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(true)),
            Duration::from_secs(3600),
        );
        let policy = mjolnir_relay::TokenPolicy {
            keys,
            draining: Arc::new(AtomicBool::new(false)),
            keys_ok: Arc::new(AtomicBool::new(true)),
            max_ttl: Duration::from_secs(3600),
        };
        let alpns = moq_transport_iroh::alpns().into_iter().map(<[u8]>::to_vec).collect();
        let endpoint = iroh::Endpoint::builder(iroh::endpoint::presets::N0)
            .secret_key(iroh::SecretKey::generate())
            .alpns(alpns)
            .relay_mode(iroh::RelayMode::Disabled)
            .bind_addr("127.0.0.1:0".parse::<SocketAddr>().unwrap())
            .unwrap()
            .bind()
            .await
            .unwrap();
        let relay_addr = endpoint.addr();
        let router = mjolnir_relay::IrohSessions::new(cluster)
            .with_policy(policy)
            .with_enforcer(Arc::clone(&enforcer))
            .mount(iroh::protocol::Router::builder(endpoint))
            .spawn();
        let lookup = iroh::address_lookup::MemoryLookup::new();
        lookup.add_endpoint_info(relay_addr.clone());
        let client = iroh::Endpoint::builder(iroh::endpoint::presets::N0)
            .relay_mode(iroh::RelayMode::Disabled)
            .clear_address_lookup()
            .address_lookup(lookup)
            .bind_addr("127.0.0.1:0".parse::<SocketAddr>().unwrap())
            .unwrap()
            .bind()
            .await
            .unwrap();
        Self { enforcer, quic, relay_addr, client, signing, router, trigger, _dir: dir }
    }

    fn view(&self, byte: u8) -> mjolnir_relay::OwnerView {
        self.enforcer.owner_view(&owner(byte)).expect("owner admitted")
    }

    fn root(&self, byte: u8) -> mjolnir_relay::RootBytes {
        self.enforcer.root_bytes(&format!("t/{}", owner(byte))).expect("root remembered")
    }

    async fn web(&self, byte: u8, version: &str, publish: Option<&moq_net::origin::Producer>, read: Option<moq_net::origin::Producer>) -> Result<moq_tokio::Connection, String> {
        let mut web = moq_tokio::connect::Config::default();
        web.version = vec![version.parse().unwrap()];
        web.tls.insecure = Some(true);
        web.bind = Some("127.0.0.1:0".parse().unwrap());
        web.websocket.enabled = Some(false);
        let mut client = web.init(Default::default()).unwrap().with_reconnect(false);
        if let Some(publish) = publish {
            client = client.with_publisher(publish);
        }
        if let Some(read) = read {
            client = client.with_subscriber(read);
        }
        let url: url::Url = format!("https://{}/?jwt={}", self.quic, sign(&self.signing, byte)).parse().unwrap();
        match tokio::time::timeout(Duration::from_secs(8), client.connect(url).established()).await {
            Ok(Ok(session)) => Ok(session),
            Ok(Err(err)) => Err(format!("{err:?}")),
            Err(_) => Err("timeout".into()),
        }
    }

    async fn iroh(&self, byte: u8, alpn: &str, publish: Option<&moq_net::origin::Producer>, read: Option<moq_net::origin::Producer>) -> Result<moq_net::Session, String> {
        let connection =
            self.client.connect(self.relay_addr.clone(), alpn.as_bytes()).await.map_err(|err| format!("dial {err:?}"))?;
        let transport = moq_transport_iroh::Transport::new(connection).map_err(|err| format!("transport {err:?}"))?;
        let url: url::Url = format!("https://127.0.0.1/?jwt={}", sign(&self.signing, byte)).parse().unwrap();
        let mut client = moq_net::Client::new()
            .with_versions(moq_net::Versions::from(vec![alpn.parse::<moq_net::Version>().unwrap()]))
            .with_url(url);
        if let Some(publish) = publish {
            client = client.with_publisher(publish);
        }
        if let Some(read) = read {
            client = client.with_subscriber(read);
        }
        let (session, driver) = tokio::time::timeout(
            Duration::from_secs(8),
            client.connect(moq_net::time::Instant::now(), transport),
        )
        .await
        .map_err(|_| "timeout".to_string())?
        .map_err(|err| format!("{err:?}"))?;
        tokio::spawn(async move {
            let _ = moq_net::time::run(driver).await;
        });
        // A server refusal after SETUP closes within this window.
        match tokio::time::timeout(Duration::from_millis(800), session.closed()).await {
            Ok(err) => Err(format!("{err:?}")),
            Err(_) => Ok(session),
        }
    }

    async fn stop(self) {
        let _ = self.router.shutdown().await;
        self.trigger.start();
    }
}

async fn until(limit: Duration, mut check: impl FnMut() -> bool) -> bool {
    tokio::time::timeout(limit, async {
        while !check() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .is_ok()
}

/// One published track. WebTransport scopes names under the token root; Iroh is absolute.
struct Track {
    _broadcast: moq_net::origin::Route,
    track: moq_net::track::Producer,
    sequence: u64,
}

impl Track {
    /// A fresh origin with one announced track. Keep the origin alive with the track.
    fn new(name: &str) -> (Self, moq_net::origin::Producer) {
        let origin = moq_tokio::origin::spawn();
        let broadcast = origin.route(name, moq_net::origin::RouteOptions::default()).expect("route");
        broadcast.announce().expect("announce");
        let track = broadcast.broadcast().create_track("video", None).expect("track");
        (Self { _broadcast: broadcast, track, sequence: 0 }, origin)
    }

    fn write(&mut self, payload: &[u8]) {
        let at = moq_net::Timestamp::unscaled(self.sequence);
        self.sequence += 1;
        let mut group = self.track.append_group(at).expect("group");
        group.write_frame(at, payload).expect("frame");
        group.finish().expect("finish");
    }
}

async fn subscribe(follow: moq_net::origin::Consumer, name: &str) -> moq_net::track::Subscriber {
    let announced = tokio::time::timeout(Duration::from_secs(8), follow.follow(name, None).expect("follow").available())
        .await
        .expect("announce bound")
        .expect("announce closed")
        .expect("announce");
    announced.track("video").expect("track").subscribe(None).await.expect("local subscribe handle")
}

/// The next frame payload, or a description of why there is none.
async fn next_frame(groups: &mut moq_net::track::Subscriber, limit: Duration) -> Result<Vec<u8>, String> {
    let group = match tokio::time::timeout(limit, groups.recv_group()).await {
        Err(_) => return Err("timeout".into()),
        Ok(Err(err)) => return Err(format!("{err:?}")),
        Ok(Ok(None)) => return Err("ended".into()),
        Ok(Ok(Some(group))) => group,
    };
    let mut group = group;
    match tokio::time::timeout(limit, group.read_frame()).await {
        Err(_) => Err("frame timeout".into()),
        Ok(Err(err)) => Err(format!("{err:?}")),
        Ok(Ok(None)) => Err("group ended".into()),
        Ok(Ok(Some(frame))) => Ok(frame.payload.to_vec()),
    }
}

/// Payloads of known size N cost N on ingress and N on egress, on both
/// transports, and are charged to the verified root. Other profiles are
/// refused before SETUP and take no session slot.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn known_n_on_webtransport_and_iroh() {
    let _serial = serial();
    let h = Harness::start(book_limits(&[])).await;
    const N: usize = 32;
    let (a, b) = (0x11, 0x22);

    // WebTransport owner A.
    let (mut track_a, origin_a) = Track::new("known");
    let pub_a = h.web(a, "moq-lite-06", Some(&origin_a), None).await.expect("A publisher");
    let reader_a = moq_tokio::origin::spawn();
    let follow_a = reader_a.consume();
    let read_a = h.web(a, "moq-lite-06", None, Some(reader_a)).await.expect("A reader");
    let mut groups_a = subscribe(follow_a, "known").await;
    track_a.write(&[0xA1; N]);
    assert_eq!(next_frame(&mut groups_a, Duration::from_secs(8)).await.unwrap(), vec![0xA1; N]);

    // Iroh owner B.
    let name_b = format!("t/{}/known", owner(b));
    let (mut track_b, origin_b) = Track::new(&name_b);
    let pub_b = h.iroh(b, "moq-lite-06", Some(&origin_b), None).await.expect("B publisher");
    let reader_b = moq_tokio::origin::spawn();
    let follow_b = reader_b.consume();
    let read_b = h.iroh(b, "moq-lite-06", None, Some(reader_b)).await.expect("B reader");
    let mut groups_b = subscribe(follow_b, &name_b).await;
    track_b.write(&[0xB2; N]);
    assert_eq!(next_frame(&mut groups_b, Duration::from_secs(8)).await.unwrap(), vec![0xB2; N]);

    for owner_byte in [a, b] {
        let settled = until(Duration::from_secs(8), || {
            let root = h.root(owner_byte);
            root.ingress.settled == N as u64 && root.egress.settled == N as u64
        })
        .await;
        let view = h.view(owner_byte);
        assert!(settled, "owner {owner_byte:#x} root {:?} totals {:?}", h.root(owner_byte), view.totals);
        assert!(view.totals.conserved(), "{:?}", view.totals);
        assert_eq!(view.totals.settled, 2 * N as u64);
        assert_eq!(view.totals.live_outstanding, 0);
        assert_eq!(view.totals.parked_debt, 0);
        assert_eq!(view.sessions, 2);
        assert_eq!(view.pulls, 1, "one reader session holds one pull");
        assert_eq!(view.retained, mjolnir_relay::RootBytes::default());
    }

    // The snapshot a consumer assembles carries the same known N per root,
    // with the process generation, and no token.
    let snapshot = mjolnir_relay::export::construct(h.enforcer.book(), 1, 0).expect("snapshot");
    let token = sign(&h.signing, a);
    assert!(snapshot.lines().all(|line| !line.windows(20).any(|w| w == &token.as_bytes()[..20])));
    let mut assembler = mjolnir_relay::export::Assembler::default();
    let whole = snapshot
        .lines()
        .filter_map(|line| assembler.push(line).expect("valid batch"))
        .last()
        .expect("complete snapshot");
    assert_eq!(whole.process_generation, 1);
    for owner_byte in [a, b] {
        let root = format!("t/{}", owner(owner_byte));
        let room = whole.rooms().find(|room| room.root == root).expect("room");
        assert_eq!(room.ingress[0], N as u64, "{root}");
        assert_eq!(room.egress[0], N as u64, "{root}");
        let summary = whole.owners().find(|o| o.owner == owner(owner_byte)).expect("owner");
        assert_eq!(summary.settled, 2 * N as u64);
        assert_eq!(summary.live, 0);
    }

    // lite-05 on either transport is refused before SETUP and takes no slot.
    let lite05_web = h.web(a, "moq-lite-05", None, None).await;
    assert!(lite05_web.is_err(), "webtransport lite-05 was admitted");
    let lite05_iroh = h.iroh(b, "moq-lite-05", None, None).await;
    assert!(lite05_iroh.is_err(), "iroh lite-05 was admitted");
    assert_eq!(h.view(a).sessions, 2);
    assert_eq!(h.view(b).sessions, 2);

    // Closing every session releases slots, pulls, and root leases once.
    drop(groups_a);
    drop(groups_b);
    drop((pub_a, read_a, pub_b, read_b));
    for owner_byte in [a, b] {
        let root = format!("t/{}", owner(owner_byte));
        let released = until(Duration::from_secs(8), || {
            let view = h.view(owner_byte);
            view.sessions == 0 && view.pulls == 0 && h.enforcer.root_sessions(&root) == Some(0)
        })
        .await;
        assert!(released, "owner {owner_byte:#x} view {:?}", h.view(owner_byte));
        assert!(h.view(owner_byte).totals.conserved());
    }
    h.stop().await;
}

/// One session slot per owner, shared by WebTransport and Iroh. A refused
/// setup reserves nothing. Release on close lets the same owner reconnect on
/// the other transport. Another owner is not affected.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn session_cap_spans_both_transports() {
    let _serial = serial();
    let h = Harness::start(book_limits(&[("MJOLNIR_RELAY_MAX_SESSIONS", "1")])).await;
    let (a, b) = (0x31, 0x32);

    let web_a = h.web(a, "moq-lite-06", None, None).await.expect("A webtransport");
    assert!(until(Duration::from_secs(5), || h.view(a).sessions == 1).await);
    let iroh_a = h.iroh(a, "moq-lite-06", None, None).await;
    assert!(iroh_a.is_err(), "same owner iroh admitted beside webtransport");
    let web_a2 = h.web(a, "moq-lite-06", None, None).await;
    assert!(web_a2.is_err(), "second webtransport admitted");
    assert_eq!(h.view(a).sessions, 1);
    assert_eq!(h.view(a).totals.reserved, 0);

    let iroh_b = h.iroh(b, "moq-lite-06", None, None).await.expect("B iroh beside A");
    assert_eq!(h.view(b).sessions, 1);

    drop(web_a);
    assert!(until(Duration::from_secs(8), || h.view(a).sessions == 0).await, "webtransport close kept A's slot");
    let iroh_a = h.iroh(a, "moq-lite-06", None, None).await.expect("A iroh after release");
    assert_eq!(h.view(a).sessions, 1);
    assert!(h.web(a, "moq-lite-06", None, None).await.is_err(), "webtransport beside A iroh");
    iroh_a.abort(moq_net::Error::Cancel);
    drop(iroh_a);
    assert!(until(Duration::from_secs(8), || h.view(a).sessions == 0).await, "iroh close kept A's slot");
    let web_a3 = h.web(a, "moq-lite-06", None, None).await.expect("A webtransport after iroh");
    assert_eq!(h.view(a).sessions, 1);
    assert_eq!(h.view(b).sessions, 1);
    assert_eq!(h.enforcer.root_sessions(&format!("t/{}", owner(a))), Some(1));
    drop((web_a3, iroh_b));
    h.stop().await;
}

/// The pull cap refuses the request, not the session: the refused SUBSCRIBE
/// ends without payload and the session stays up. A local subscribe handle is
/// not admission. A released pull admits the next reader.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pull_cap_refuses_the_request_and_keeps_the_session() {
    let _serial = serial();
    let h = Harness::start(book_limits(&[("MJOLNIR_RELAY_MAX_PULLS", "1")])).await;
    let (a, b) = (0x41, 0x42);
    let (mut track_a, origin_a) = Track::new("room");
    let _pub_a = h.web(a, "moq-lite-06", Some(&origin_a), None).await.expect("A publisher");
    let (mut track_b, origin_b) = Track::new("room");
    let _pub_b = h.web(b, "moq-lite-06", Some(&origin_b), None).await.expect("B publisher");

    let reader_1 = moq_tokio::origin::spawn();
    let follow_1 = reader_1.consume();
    let read_1 = h.web(a, "moq-lite-06", None, Some(reader_1)).await.expect("A reader 1");
    let mut groups_1 = subscribe(follow_1, "room").await;
    assert!(until(Duration::from_secs(5), || h.view(a).pulls == 1).await, "first pull not held");

    let reader_2 = moq_tokio::origin::spawn();
    let follow_2 = reader_2.consume();
    let read_2 = h.web(a, "moq-lite-06", None, Some(reader_2)).await.expect("A reader 2 session");
    // Terminal for this request. TRACK_INFO is a separate stream, so the client
    // may first hand back a local handle; that handle is not admission. Either
    // the SUBSCRIBE fails, or its handle ends with Unauthorized and no payload.
    let announced_2 = tokio::time::timeout(Duration::from_secs(8), follow_2.follow("room", None).expect("follow").available())
        .await
        .expect("announce bound")
        .expect("announce closed")
        .expect("announce");
    let mut pending = None;
    let refused = match tokio::time::timeout(Duration::from_secs(8), announced_2.track("video").expect("track").subscribe(None)).await {
        Ok(Ok(mut handle)) => {
            let ended = next_frame(&mut handle, Duration::from_secs(5)).await;
            pending = Some(handle);
            ended.expect_err("pull-capped reader received payload")
        }
        Ok(Err(err)) => format!("{err:?}"),
        Err(_) => panic!("pull-capped SUBSCRIBE did not end"),
    };
    eprintln!("PULL_REFUSAL local_handle={} ended={refused}", pending.is_some());
    assert!(refused.contains("Unauthorized"), "refused subscribe ended as {refused}");

    let reader_b = moq_tokio::origin::spawn();
    let follow_b = reader_b.consume();
    let _read_b = h.web(b, "moq-lite-06", None, Some(reader_b)).await.expect("B reader");
    let mut groups_b = subscribe(follow_b, "room").await;

    track_a.write(&[0x01; 24]);
    track_b.write(&[0x02; 24]);
    assert_eq!(next_frame(&mut groups_1, Duration::from_secs(8)).await.unwrap(), vec![0x01; 24]);
    assert_eq!(next_frame(&mut groups_b, Duration::from_secs(8)).await.unwrap(), vec![0x02; 24]);
    let open = tokio::time::timeout(Duration::from_millis(500), read_2.closed()).await;
    assert!(open.is_err(), "pull refusal closed the session: {open:?}");
    assert_eq!(h.view(a).pulls, 1);
    assert_eq!(h.view(a).sessions, 3);
    // Egress was charged once, to the admitted reader only.
    assert!(until(Duration::from_secs(8), || h.root(a).egress.settled == 24).await, "{:?}", h.root(a));

    drop(groups_1);
    drop(read_1);
    assert!(until(Duration::from_secs(8), || h.view(a).pulls == 0).await, "closing reader 1 kept its pull");
    let reader_3 = moq_tokio::origin::spawn();
    let follow_3 = reader_3.consume();
    let _read_3 = h.web(a, "moq-lite-06", None, Some(reader_3)).await.expect("A reader 3");
    let mut groups_3 = subscribe(follow_3, "room").await;
    // The new reader may first see the cached group; it then sees the next one.
    track_a.write(&[0x03; 24]);
    let mut seen = Vec::new();
    for _ in 0..2 {
        match next_frame(&mut groups_3, Duration::from_secs(8)).await {
            Ok(payload) if payload == vec![0x03; 24] => {
                seen.push(payload);
                break;
            }
            Ok(payload) => seen.push(payload),
            Err(err) => panic!("reader 3 after release: {err} (seen {seen:?})"),
        }
    }
    assert_eq!(seen.last(), Some(&vec![0x03; 24]));
    assert!(h.view(a).totals.conserved());
    h.stop().await;
}

/// An egress reserve over the owner's residue refuses before the frame is
/// handed to the stream and aborts only that reader. The same owner's
/// publisher, and another owner on Iroh, keep going. After refill, the same
/// owner reconnects and receives a later frame.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn egress_refusal_aborts_only_that_reader_and_refills() {
    let _serial = serial();
    // Egress: 32 bit/s for 10 s is a 40-byte burst refilling 4 bytes per second.
    let h = Harness::start(book_limits(&[
        ("MJOLNIR_RELAY_EGRESS_BPS", "32"),
        ("MJOLNIR_RELAY_INGRESS_BPS", "8000000"),
        ("MJOLNIR_RELAY_BURST_MS", "10000"),
    ]))
    .await;
    const N: usize = 16;
    let (a, b) = (0x51, 0x52);

    let (mut track_a, origin_a) = Track::new("room");
    let pub_a = h.web(a, "moq-lite-06", Some(&origin_a), None).await.expect("A publisher");
    let reader_1 = moq_tokio::origin::spawn();
    let follow_1 = reader_1.consume();
    let read_1 = h.web(a, "moq-lite-06", None, Some(reader_1)).await.expect("A reader");
    let mut groups_1 = subscribe(follow_1, "room").await;

    let name_b = format!("t/{}/room", owner(b));
    let (mut track_b, origin_b) = Track::new(&name_b);
    let pub_b = h.iroh(b, "moq-lite-06", Some(&origin_b), None).await.expect("B publisher");
    let reader_b = moq_tokio::origin::spawn();
    let follow_b = reader_b.consume();
    let read_b = h.iroh(b, "moq-lite-06", None, Some(reader_b)).await.expect("B reader");
    let mut groups_b = subscribe(follow_b, &name_b).await;

    for byte in [0xA1, 0xA2] {
        track_a.write(&[byte; N]);
        assert_eq!(next_frame(&mut groups_1, Duration::from_secs(8)).await.unwrap(), vec![byte; N]);
    }
    // 8 bytes of residue left (plus a few refilled): the third frame does not fit.
    track_a.write(&[0xA3; N]);
    let closed = tokio::time::timeout(Duration::from_secs(5), read_1.closed()).await;
    assert!(closed.is_ok(), "over-residue reader was not closed");
    let after = next_frame(&mut groups_1, Duration::from_millis(500)).await;
    assert_ne!(after.as_deref().ok(), Some(&[0xA3; N][..]), "refused frame was delivered");

    // Owner B on Iroh still flows, and A's publisher is still up.
    track_b.write(&[0xB1; N]);
    assert_eq!(next_frame(&mut groups_b, Duration::from_secs(8)).await.unwrap(), vec![0xB1; N]);
    let pub_a_open = tokio::time::timeout(Duration::from_millis(300), pub_a.closed()).await;
    assert!(pub_a_open.is_err(), "A publisher closed: {pub_a_open:?}");
    assert!(until(Duration::from_secs(8), || h.view(a).sessions == 1).await, "A reader slot kept: {:?}", h.view(a));
    // Frames 1 and 2 were written. Their acks may land after the reset, so a
    // written frame is settled or parked, never released and never live.
    // Frame 3 was refused before handoff: no egress receipt exists for it.
    let resolved = until(Duration::from_secs(8), || {
        let e = h.root(a).egress;
        e.settled + e.parked == 2 * N as u64 && h.view(a).totals.live_outstanding == 0
    })
    .await;
    let view_a = h.view(a);
    assert!(resolved, "egress {:?} totals {:?}", h.root(a).egress, view_a.totals);
    assert_eq!(h.root(a).egress.released, 0);
    assert!(h.root(a).egress.settled >= N as u64, "{:?}", h.root(a).egress);
    assert!(view_a.totals.conserved(), "{:?}", view_a.totals);
    assert_eq!(h.root(a).ingress, mjolnir_relay::FlowBytes { settled: 3 * N as u64, released: 0, parked: 0 });
    let refused_egress = view_a.totals.reserved - 3 * N as u64;
    assert_eq!(refused_egress, 2 * N as u64, "a refused reserve was recorded");

    // Refill: 4 bytes per second. Reconnect after the burst is back.
    tokio::time::sleep(Duration::from_secs(9)).await;
    let reader_2 = moq_tokio::origin::spawn();
    let follow_2 = reader_2.consume();
    let read_2 = h.web(a, "moq-lite-06", None, Some(reader_2)).await.expect("A reader after refill");
    let mut groups_2 = subscribe(follow_2, "room").await;
    let first = next_frame(&mut groups_2, Duration::from_secs(8)).await.expect("cached frame after refill");
    assert_eq!(first, vec![0xA3; N], "the reconnected reader gets the cached object");
    tokio::time::sleep(Duration::from_secs(5)).await;
    track_a.write(&[0xA4; N]);
    assert_eq!(next_frame(&mut groups_2, Duration::from_secs(8)).await.unwrap(), vec![0xA4; N]);
    let still = tokio::time::timeout(Duration::from_millis(300), read_2.closed()).await;
    assert!(still.is_err(), "reconnected reader closed: {still:?}");
    // Reader 2 is still open, so the cached frame 3 and frame 4 settle.
    assert!(
        until(Duration::from_secs(8), || {
            let e = h.root(a).egress;
            e.settled + e.parked == 4 * N as u64 && e.settled >= 3 * N as u64
        })
        .await,
        "{:?}",
        h.root(a)
    );
    for owner_byte in [a, b] {
        assert!(h.view(owner_byte).totals.conserved(), "{:?}", h.view(owner_byte).totals);
    }
    drop((groups_b, read_b, pub_b, read_2, pub_a));
    h.stop().await;
}

/// A reader that goes away mid-frame.
///
/// Barrier, not a sleep: the abort happens only after the book shows the
/// reader's egress receipt live (reserved beyond the ingress frame, live bytes
/// outstanding, root egress not fully settled). After that, the delivered
/// prefix settles, bytes the stream never took are released, and written bytes
/// nobody acknowledged are parked. How the remainder splits between released
/// and parked depends on how far QUIC got before the reset; that split is
/// printed, and the exact settle/release/park mapping is proven in the unit
/// tests. Asserted here: nothing stays live, every byte of the egress receipt
/// is accounted exactly once, and owner and root totals conserve.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelled_reader_resolves_every_egress_byte_once() {
    let _serial = serial();
    let h = Harness::start(book_limits(&[])).await;
    const BIG: u64 = 6_000_000;
    let a = 0x61;
    let (mut track_a, origin_a) = Track::new("room");
    let _pub_a = h.web(a, "moq-lite-06", Some(&origin_a), None).await.expect("A publisher");
    let reader = moq_tokio::origin::spawn();
    let follow = reader.consume();
    let read = h.web(a, "moq-lite-06", None, Some(reader)).await.expect("A reader");
    let groups = subscribe(follow, "room").await;
    assert!(until(Duration::from_secs(5), || h.view(a).pulls == 1).await);

    track_a.write(&vec![0x5A; BIG as usize]);
    let mut observed = None;
    let barrier = until(Duration::from_secs(10), || {
        let view = h.view(a);
        let egress = h.root(a).egress;
        let live = view.totals.reserved > BIG && view.totals.live_outstanding > 0 && egress.settled < BIG;
        if live {
            observed = Some((view.totals, egress));
        }
        live
    })
    .await;
    read.abort(moq_net::Error::Cancel);
    drop(groups);
    drop(read);
    let (at_abort, egress_at_abort) = observed.expect("egress receipt was never observed live before the abort");
    assert!(barrier);

    let quiet = until(Duration::from_secs(10), || {
        let view = h.view(a);
        view.sessions == 1 && view.pulls == 0 && view.totals.live_outstanding == 0
    })
    .await;
    let view = h.view(a);
    let root = h.root(a);
    eprintln!(
        "CANCEL_SPLIT at_abort={at_abort:?} egress_at_abort={egress_at_abort:?} final_egress={:?} final_totals={:?}",
        root.egress, view.totals
    );
    assert!(quiet, "receipts stayed live: {:?}", view.totals);
    assert!(view.totals.conserved(), "{:?}", view.totals);
    // Egress reserves the whole frame at handoff. Ingress reserves each chunk
    // as it arrives, and the relay drops the upstream when its only reader goes.
    assert_eq!(root.egress.settled + root.egress.released + root.egress.parked, BIG);
    assert!(root.egress.settled >= egress_at_abort.settled);
    assert!(root.ingress.settled > 0 && root.ingress.settled <= BIG, "{:?}", root.ingress);
    assert_eq!((root.ingress.released, root.ingress.parked), (0, 0));
    assert_eq!(view.totals.reserved, BIG + root.ingress.settled);
    assert_eq!(view.retained, mjolnir_relay::RootBytes::default());
    assert_eq!(view.totals.settled, root.ingress.settled + root.egress.settled);
    assert_eq!(view.totals.terminally_released, root.egress.released);
    assert_eq!(view.totals.parked_debt, root.egress.parked);
    h.stop().await;
}

// -- Relay restart after traffic (final-status missing row 4) ---------------
//
// Each relay life is a separate OS process (this test binary re-executed with
// `RESTART_CHILD`), with the product wiring above and the production
// generation source: `next_process_generation(state_dir)`, then
// `Enforcement::from_limits_with_generation`, as `main` does. The first life
// carries a known N for owner A and exits without a clean shutdown; the second
// starts on the same state directory, carries M for the same owner, and
// exports. Nothing of the first life may appear in the second's snapshot.

const RESTART_CHILD: &str = "MJ_OWNER_BOOK_RESTART_CHILD";
const RESTART_TEST: &str = "relay_restart_after_traffic_exports_a_new_generation_and_only_its_own_totals";

fn restart_child(dir: &str, bytes: usize) -> ! {
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build().unwrap();
    runtime.block_on(async move {
        let generation = mjolnir_relay::export::next_process_generation(std::path::Path::new(dir)).unwrap();
        let h = Harness::start_with_generation(book_limits(&[]), generation).await;
        let a = 0x33;
        let (mut track, origin) = Track::new("restart");
        let _pub = h.web(a, "moq-lite-06", Some(&origin), None).await.expect("publisher");
        let reader = moq_tokio::origin::spawn();
        let follow = reader.consume();
        let _read = h.web(a, "moq-lite-06", None, Some(reader)).await.expect("reader");
        let mut groups = subscribe(follow, "restart").await;
        track.write(&vec![0x5A; bytes]);
        assert_eq!(next_frame(&mut groups, Duration::from_secs(8)).await.unwrap(), vec![0x5A; bytes]);
        let root = format!("t/{}", owner(a));
        let settled = until(Duration::from_secs(8), || {
            let r = h.root(a);
            r.ingress.settled == bytes as u64 && r.egress.settled == bytes as u64
        })
        .await;
        assert!(settled, "root {:?}", h.root(a));
        let snapshot = mjolnir_relay::export::construct(h.enforcer.book(), 1, 0).expect("snapshot");
        let mut assembler = mjolnir_relay::export::Assembler::default();
        let whole = snapshot.lines().filter_map(|line| assembler.push(line).expect("valid")).last().expect("whole");
        let summary = whole.owners().find(|o| o.owner == owner(a)).expect("owner");
        let room = whole.rooms().find(|r| r.root == root).expect("room");
        eprintln!(
            "RESTART_LIFE generation={} owners={} settled={} ingress={} egress={}",
            whole.process_generation,
            whole.owners().count(),
            summary.settled,
            room.ingress[0],
            room.egress[0]
        );
    });
    // No clean shutdown: the process just ends, as a crash or kill would.
    std::process::exit(0);
}

fn restart_life(dir: &std::path::Path, bytes: usize) -> [u64; 5] {
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", RESTART_TEST, "--nocapture", "--test-threads=1"])
        .env(RESTART_CHILD, format!("{}:{bytes}", dir.display()))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let started = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if started.elapsed() > Duration::from_secs(60) {
            let _ = child.kill();
            panic!("relay life did not finish");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut err = String::new();
    std::io::Read::read_to_string(child.stderr.as_mut().unwrap(), &mut err).unwrap();
    assert!(status.success(), "relay life failed: {err}");
    let line = err.lines().find(|l| l.starts_with("RESTART_LIFE ")).unwrap_or_else(|| panic!("no result: {err}"));
    let mut values = line.split_whitespace().skip(1).map(|kv| kv.split_once('=').unwrap().1.parse::<u64>().unwrap());
    std::array::from_fn(|_| values.next().unwrap())
}

#[test]
fn relay_restart_after_traffic_exports_a_new_generation_and_only_its_own_totals() {
    if let Ok(spec) = std::env::var(RESTART_CHILD) {
        let (dir, bytes) = spec.rsplit_once(':').unwrap();
        restart_child(dir, bytes.parse().unwrap());
    }
    let _serial = serial();
    let state = tempfile::tempdir().unwrap();
    const N: usize = 48;
    const M: usize = 7;
    // [generation, owners, settled, ingress, egress]
    let first = restart_life(state.path(), N);
    let record = std::fs::read_to_string(state.path().join("owner-book-generation")).unwrap();
    assert_eq!(record.trim(), first[0].to_string(), "persisted generation of the first life");
    assert_eq!(first[1..], [1, 2 * N as u64, N as u64, N as u64], "first life carried N");

    let second = restart_life(state.path(), M);
    let record = std::fs::read_to_string(state.path().join("owner-book-generation")).unwrap();
    assert_eq!(record.trim(), second[0].to_string(), "persisted generation of the second life");
    assert!(second[0] > first[0], "restart did not advance the generation: {first:?} then {second:?}");
    eprintln!("RESTART first={first:?} second={second:?} (generation, owners, settled, ingress, egress)");
    // Only the second life's own bytes: totals restarted from zero and no
    // receipt of the first life was replayed into the new book.
    assert_eq!(second[1..], [1, 2 * M as u64, M as u64, M as u64], "second life {second:?}");
}
