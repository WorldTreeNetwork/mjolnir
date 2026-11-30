//! Scratch fixture. moq-lite-06 is the only accepted version while the profile
//! flag is on. The flag is off at process start: a lite-05 session is accepted
//! and sends no payload. A relay loaded after the flag is on refuses lite-05
//! before the session is established. Iroh reads the same flag at each
//! handshake. Both lite-06 paths charge one 32-byte object through the shared
//! full-owner table. Ingress and each reader egress are the notice amounts.
//! Datagram and pull refusal are not this fixture.
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use moq_auth::{Algorithm, Claims, Key, KeySet};
use moq_net::stats::{Flow, IssuerId, Notice, Permit, PermitIssuer, Receipt, Reserve};

const KNOWN_N: u64 = 32;
const PAYLOAD: [u8; 32] = [0xA5; 32];

fn owner_text(raw: [u8; 32]) -> String {
    bs58::encode(raw).into_string()
}

fn owner_bytes(text: &str) -> [u8; 32] {
    let raw = bs58::decode(text).into_vec().expect("owner");
    raw.as_slice().try_into().expect("32")
}

/// Same algorithm as the accepted account-owner fixture. This test does not
/// repeat the cap, overflow, or shared-prefix proof.
struct OwnerTable {
    cap: usize,
    next: u64,
    by_owner: BTreeMap<[u8; 32], u64>,
}

impl OwnerTable {
    fn new(cap: usize) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            cap,
            next: 1,
            by_owner: BTreeMap::new(),
        }))
    }

    fn assign(&mut self, owner: [u8; 32]) -> Option<u64> {
        if let Some(id) = self.by_owner.get(&owner) {
            return Some(*id);
        }
        if self.by_owner.len() >= self.cap {
            return None;
        }
        let id = self.next;
        self.next = self.next.checked_add(1)?;
        self.by_owner.insert(owner, id);
        Some(id)
    }
}

fn sign(key: &Key, root: &str) -> String {
    let now = kio::clock::wall();
    let claims = Claims::default()
        .with_root(root)
        .with_publish(["**".parse().unwrap()])
        .with_subscribe(["**".parse().unwrap()])
        .with_issued(now)
        .with_expires(now + Duration::from_secs(120));
    key.sign(&claims).unwrap()
}

struct Hold {
    guard: mjolnir_relay::Guard,
}

impl moq_relay::SetupHold for Hold {
    fn admitted(&mut self) -> Result<(), ()> {
        self.guard.ok().map_err(|_| ())?;
        self.guard.run().map_err(|_| ())?;
        Ok(())
    }
}

struct Inner {
    next: u32,
    ingress: BTreeMap<u64, Vec<u64>>,
    egress: BTreeMap<u64, Vec<u64>>,
}

struct Book {
    issuer: PermitIssuer,
    inner: Mutex<Inner>,
}

impl Book {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            issuer: PermitIssuer::new(),
            inner: Mutex::new(Inner {
                next: 0,
                ingress: BTreeMap::new(),
                egress: BTreeMap::new(),
            }),
        })
    }

    fn debug(&self) -> String {
        let inner = self.inner.lock().expect("book");
        format!("ingress={:?} egress={:?}", inner.ingress, inner.egress)
    }

    fn notes(&self, account: u64, egress: bool) -> Vec<u64> {
        let inner = self.inner.lock().expect("book");
        let map = if egress { &inner.egress } else { &inner.ingress };
        map.get(&account).cloned().unwrap_or_default()
    }

    fn note(&self, notice: &Notice, settle: bool) {
        if notice.receipt().issuer() != self.issuer.id() {
            return;
        }
        let flow = notice.receipt().flow();
        let egress = flow == Flow::Egress || flow == Flow::DatagramEgress;
        if settle != egress {
            return;
        }
        let account = notice.receipt().account();
        let mut inner = self.inner.lock().expect("book");
        let map = if egress { &mut inner.egress } else { &mut inner.ingress };
        map.entry(account).or_default().push(notice.amount());
    }
}

impl Reserve for Book {
    fn issuer(&self) -> IssuerId {
        self.issuer.id()
    }

    fn reserve(&self, account: u64, range: u64, len: u64, flow: Flow) -> Option<Permit> {
        let mut inner = self.inner.lock().expect("book");
        let index = inner.next;
        inner.next = inner.next.checked_add(1)?;
        drop(inner);
        Some(self.issuer.issue(index, 1, account, range, len, flow))
    }

    fn commit(&self, notice: Notice) {
        self.note(&notice, false);
    }

    fn settle(&self, notice: Notice) {
        self.note(&notice, true);
    }

    fn release(&self, _notice: Notice) {}

    fn begin_pull(&self, _account: u64) -> bool {
        true
    }

    fn end_pull(&self, _account: u64) {}
}

fn version_of(name: &str) -> moq_net::Version {
    name.parse().expect(name)
}

fn web_client(version: Option<&str>) -> moq_tokio::Client {
    let mut web = moq_tokio::connect::Config::default();
    if let Some(version) = version {
        web.version = vec![version_of(version)];
    }
    web.tls.insecure = Some(true);
    web.bind = Some("127.0.0.1:0".parse().unwrap());
    web.websocket.enabled = Some(false);
    web.init(Default::default()).unwrap().with_reconnect(false)
}

struct RelayHandle {
    quic: std::net::SocketAddr,
    trigger: moq_relay::shutdown::Trigger,
    cluster: moq_relay::cluster::Cluster,
}

async fn load_relay(cert: &std::path::Path, admission: &Arc<mjolnir_relay::Admission>, keys: &Arc<Mutex<KeySet>>, leases: &Arc<Mutex<Vec<moq_auth::lease::Producer>>>) -> RelayHandle {
    let mut config = moq_relay::Config::default();
    config.listen.bind = Some("127.0.0.1:0".parse().unwrap());
    config.listen.tls.cert = vec![cert.join("cert.pem")];
    config.listen.tls.key = vec![cert.join("key.pem")];
    config.web.ws = false;
    let mut relay = moq_relay::Relay::load(config).await.unwrap().with_signals(false);
    let quic = relay.quic_addr().unwrap();
    let admissions = relay.admissions().unwrap();
    let cluster = relay.cluster().clone();
    let trigger = relay.shutdown_trigger().clone();
    let ready = relay.ready();
    tokio::spawn(relay.run());
    ready.wait().await.unwrap();

    let keys_decider = Arc::clone(keys);
    let leases_decider = Arc::clone(leases);
    tokio::spawn(async move {
        let mut admissions = admissions;
        while let Some(incoming) = admissions.next().await {
            let path = incoming.request.path.clone();
            let token = incoming.request.query.as_deref().and_then(|query| {
                query.split('&').find_map(|pair| {
                    let (key, value) = pair.split_once('=')?;
                    (key == "jwt").then(|| value.to_string())
                })
            });
            let set = keys_decider.lock().expect("keys").clone();
            let grant = match mjolnir_relay::web_grant(
                incoming.attached(),
                token.as_deref(),
                &path,
                &set,
                Duration::from_secs(3600),
            ) {
                Ok(grant) => grant,
                Err(err) => {
                    incoming.refuse(moq_relay::auth::Error::Forbidden(err.to_string()));
                    continue;
                }
            };
            let (producer, consumer) = moq_auth::lease::Producer::new(grant);
            leases_decider.lock().expect("leases").push(producer);
            incoming.grant(consumer);
        }
    });

    let admission_cb = Arc::clone(admission);
    cluster.set_setup_admit(Arc::new(move |root| {
        let mut guard = admission_cb
            .decide(root)
            .map_err(|_| moq_relay::AdmitFail::Other)?;
        guard.setup().map_err(|_| moq_relay::AdmitFail::Other)?;
        Ok(Box::new(Hold { guard }) as Box<dyn moq_relay::SetupHold>)
    }));
    RelayHandle { quic, trigger, cluster }
}

async fn dial_outcome(quic: std::net::SocketAddr, token: &str, version: Option<&str>) -> Result<(), String> {
    let url: url::Url = format!("https://{quic}/?jwt={token}").parse().unwrap();
    match tokio::time::timeout(Duration::from_secs(8), web_client(version).connect(url).established()).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(err)) => Err(format!("{err:?}")),
        Err(_) => Err("timeout".into()),
    }
}

async fn iroh_connect(
    endpoint: &iroh::Endpoint,
    relay: iroh::EndpointAddr,
    alpn: &[u8],
    version: &str,
    token: &str,
    publisher: Option<&moq_net::origin::Producer>,
    subscriber: Option<moq_net::origin::Producer>,
) -> Result<moq_net::Session, String> {
    let connection = endpoint
        .connect(relay, alpn)
        .await
        .map_err(|err| format!("dial {err:?}"))?;
    let transport = moq_transport_iroh::Transport::new(connection).map_err(|err| format!("transport {err:?}"))?;
    let url: url::Url = format!("https://127.0.0.1/?jwt={token}").parse().unwrap();
    let mut client = moq_net::Client::new()
        .with_versions(moq_net::Versions::from(vec![version_of(version)]))
        .with_url(url);
    if let Some(publisher) = publisher {
        client = client.with_publisher(publisher);
    }
    if let Some(subscriber) = subscriber {
        client = client.with_subscriber(subscriber);
    }
    let (session, driver) = client
        .connect(moq_net::time::Instant::now(), transport)
        .await
        .map_err(|err| format!("{err:?}"))?;
    tokio::spawn(async move {
        let _ = moq_net::time::run(driver).await;
    });
    // `connect` returns the session before the peer's answer. A refused
    // handshake shows up as `closed` once the driver runs.
    match tokio::time::timeout(Duration::from_millis(500), session.closed()).await {
        Ok(err) => Err(format!("{err:?}")),
        Err(_) => Ok(session),
    }
}

async fn wait_notes(book: &Book, account: u64, egress: bool, want: &[u64]) -> bool {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let mut got = book.notes(account, egress);
            got.sort_unstable();
            let mut expected = want.to_vec();
            expected.sort_unstable();
            if got == expected {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .is_ok()
}

#[tokio::test]
async fn lite06_profile_charges_known_n_on_wt_and_iroh() {
    let book = Book::new();
    moq_relay::install_observer(book.clone());
    moq_relay::set_lite06_only(false);
    assert!(!moq_relay::lite06_only());

    let mut raw_a = [0x31; 32];
    let mut raw_b = [0x31; 32];
    raw_b[31] = 0x42;
    let who_a = owner_text(raw_a);
    let who_b = owner_text(raw_b);
    let table = OwnerTable::new(8);
    let id_a = table.lock().expect("owners").assign(raw_a).unwrap();
    let id_b = table.lock().expect("owners").assign(raw_b).unwrap();
    assert_ne!(id_a, id_b);
    let table_cb = Arc::clone(&table);
    moq_relay::set_account_of(Arc::new(move |root| {
        let (owner, _) = mjolnir_relay::owner_of_root(root).ok()?;
        let raw = owner_bytes(&owner);
        table_cb.lock().expect("owners").assign(raw)
    }));

    let dir = tempfile::tempdir().unwrap();
    let key = rcgen::KeyPair::generate().unwrap();
    let params = rcgen::CertificateParams::new(vec!["localhost".into()]).unwrap();
    let cert = params.self_signed(&key).unwrap();
    std::fs::write(dir.path().join("cert.pem"), cert.pem()).unwrap();
    std::fs::write(dir.path().join("key.pem"), key.serialize_pem()).unwrap();
    moq_tokio::crypto::install_default().unwrap();

    let signing = Key::generate(Algorithm::EdDSA, None).unwrap();
    let keys = Arc::new(Mutex::new(KeySet {
        keys: vec![Arc::new(signing.public().unwrap())],
    }));
    let admission = mjolnir_relay::Admission::new(mjolnir_relay::Limits {
        mode: mjolnir_relay::Mode::Sessions,
        max_sessions: 8,
        max_owners: 8,
    });
    let leases = Arc::new(Mutex::new(Vec::new()));
    let baseline = load_relay(dir.path(), &admission, &keys, &leases).await;

    let probe = sign(&signing, &format!("t/{who_a}"));
    dial_outcome(baseline.quic, &probe, Some("moq-lite-05"))
        .await
        .expect("flag off accepts lite-05 and sends no payload");
    assert!(book.notes(id_a, false).is_empty(), "flag-off connect charged ingress {}", book.debug());
    assert!(book.notes(id_a, true).is_empty(), "flag-off connect charged egress {}", book.debug());

    let alpns = moq_transport_iroh::alpns().into_iter().map(<[u8]>::to_vec).collect();
    let server_endpoint = iroh::Endpoint::builder(iroh::endpoint::presets::N0)
        .secret_key(iroh::SecretKey::generate())
        .alpns(alpns)
        .relay_mode(iroh::RelayMode::Disabled)
        .bind_addr("127.0.0.1:0".parse::<std::net::SocketAddr>().unwrap())
        .unwrap()
        .bind()
        .await
        .unwrap();
    let relay_addr = server_endpoint.addr();
    let policy = mjolnir_relay::TokenPolicy {
        keys: Arc::clone(&keys),
        draining: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        keys_ok: Arc::new(std::sync::atomic::AtomicBool::new(true)),
        max_ttl: Duration::from_secs(3600),
    };
    let router = mjolnir_relay::IrohSessions::new(baseline.cluster.clone())
        .with_policy(policy)
        .with_admission(Arc::clone(&admission))
        .mount(iroh::protocol::Router::builder(server_endpoint))
        .spawn();

    let lookup = iroh::address_lookup::MemoryLookup::new();
    lookup.add_endpoint_info(relay_addr.clone());
    let client_endpoint = iroh::Endpoint::builder(iroh::endpoint::presets::N0)
        .relay_mode(iroh::RelayMode::Disabled)
        .clear_address_lookup()
        .address_lookup(lookup)
        .bind_addr("127.0.0.1:0".parse::<std::net::SocketAddr>().unwrap())
        .unwrap()
        .bind()
        .await
        .unwrap();

    let iroh_probe = sign(&signing, &format!("t/{who_a}"));
    let off = iroh_connect(
        &client_endpoint,
        relay_addr.clone(),
        b"moq-lite-05",
        "moq-lite-05",
        &iroh_probe,
        None,
        None,
    )
    .await;
    assert!(off.is_ok(), "flag off iroh lite-05 refused: {off:?}");
    drop(off);
    assert!(book.notes(id_a, false).is_empty() && book.notes(id_a, true).is_empty(), "{}", book.debug());

    moq_relay::set_lite06_only(true);
    let limited = load_relay(dir.path(), &admission, &keys, &leases).await;
    let refused = dial_outcome(limited.quic, &probe, Some("moq-lite-05")).await;
    let refused = refused.expect_err("lite-05 on a relay loaded with the flag");
    // The lite-06 listen list omits the lite-05 ALPN, so QUIC rejects the
    // handshake before SETUP. moq-tokio surfaces that as Stream(Cancel).
    assert_eq!(refused, "MoqNet(Stream(Cancel))", "wt lite-05 refusal was {refused}");
    let iroh_refused = iroh_connect(
        &client_endpoint,
        relay_addr.clone(),
        b"moq-lite-05",
        "moq-lite-05",
        &iroh_probe,
        None,
        None,
    )
    .await;
    let iroh_refused = iroh_refused.expect_err("iroh lite-05 after the flag");
    // The handler returns Error::Version before SETUP. The client session
    // observes that close as Cancel.
    assert_eq!(iroh_refused, "Cancel", "iroh lite-05 refusal was {iroh_refused}");
    assert!(book.debug().contains("ingress={}") || book.notes(id_a, false).is_empty(), "{}", book.debug());

    let name = "known-a";
    let publisher = moq_tokio::origin::spawn();
    let broadcast = publisher.route(name, moq_net::origin::RouteOptions::default()).expect("route");
    broadcast.announce().expect("announce route");
    let track = broadcast.broadcast().create_track("video", None).expect("track");
    let token_a = sign(&signing, &format!("t/{who_a}"));
    let url: url::Url = format!("https://{}/?jwt={token_a}", limited.quic).parse().unwrap();
    let publishing = tokio::time::timeout(
        Duration::from_secs(8),
        web_client(Some("moq-lite-06")).with_publisher(&publisher).connect(url.clone()).established(),
    )
    .await
    .expect("publish bound")
    .expect("publish");
    let reader_a = moq_tokio::origin::spawn();
    let reader_b = moq_tokio::origin::spawn();
    let follow_a = reader_a.consume();
    let follow_b = reader_b.consume();
    let reading_a = tokio::time::timeout(
        Duration::from_secs(8),
        web_client(Some("moq-lite-06")).with_subscriber(reader_a).connect(url.clone()).established(),
    )
    .await
    .expect("reader a bound")
    .expect("reader a");
    let reading_b = tokio::time::timeout(
        Duration::from_secs(8),
        web_client(Some("moq-lite-06")).with_subscriber(reader_b).connect(url).established(),
    )
    .await
    .expect("reader b bound")
    .expect("reader b");
    let ready_a = tokio::spawn(async move {
        let announced = tokio::time::timeout(Duration::from_secs(8), follow_a.follow(name, None).expect("follow").available())
            .await
            .expect("a announce bound")
            .expect("a announce closed")
            .expect("a announce");
        announced.track("video").expect("track").subscribe(None).await.expect("a subscribe")
    });
    let ready_b = tokio::spawn(async move {
        let announced = tokio::time::timeout(Duration::from_secs(8), follow_b.follow(name, None).expect("follow").available())
            .await
            .expect("b announce bound")
            .expect("b announce closed")
            .expect("b announce");
        announced.track("video").expect("track").subscribe(None).await.expect("b subscribe")
    });
    let mut groups_a = ready_a.await.expect("reader a task");
    let mut groups_b = ready_b.await.expect("reader b task");
    let mut group = track.append_group(moq_net::Timestamp::unscaled(0)).expect("group");
    group.write_frame(moq_net::Timestamp::unscaled(0), PAYLOAD.as_slice()).expect("frame");
    group.finish().expect("finish");
    for (label, groups) in [("a", &mut groups_a), ("b", &mut groups_b)] {
        let mut got = tokio::time::timeout(Duration::from_secs(8), groups.recv_group())
            .await
            .unwrap_or_else(|_| panic!("{label} group bound"))
            .unwrap_or_else(|err| panic!("{label} group err {err:?}"))
            .unwrap_or_else(|| panic!("{label} group"));
        let frame = tokio::time::timeout(Duration::from_secs(8), got.read_frame())
            .await
            .unwrap_or_else(|_| panic!("{label} frame bound"))
            .unwrap_or_else(|err| panic!("{label} frame err {err:?}"))
            .unwrap_or_else(|| panic!("{label} frame"));
        assert_eq!(frame.payload.as_ref(), PAYLOAD.as_slice(), "{label}");
    }
    assert!(
        wait_notes(&book, id_a, false, &[KNOWN_N]).await,
        "wt ingress notes {} full {}",
        format!("{:?}", book.notes(id_a, false)),
        book.debug()
    );
    assert!(
        wait_notes(&book, id_a, true, &[KNOWN_N, KNOWN_N]).await,
        "wt egress notes {} full {}",
        format!("{:?}", book.notes(id_a, true)),
        book.debug()
    );
    drop(reading_a);
    drop(reading_b);
    drop(publishing);

    // Iroh scopes the origin to `t/<owner>/**`. A relative name stays outside
    // that grant and the session stays open with no announcement. WT rebases
    // the same relative name onto the token root, so it keeps `known-a`.
    let name_b = format!("t/{who_b}/known-b");
    let iroh_pub = moq_tokio::origin::spawn();
    let iroh_broadcast = iroh_pub.route(&name_b, moq_net::origin::RouteOptions::default()).expect("route");
    let iroh_track = iroh_broadcast.broadcast().create_track("video", None).expect("track");
    let token_b = sign(&signing, &format!("t/{who_b}"));
    let iroh_publishing = iroh_connect(
        &client_endpoint,
        relay_addr.clone(),
        b"moq-lite-06",
        "moq-lite-06",
        &token_b,
        Some(&iroh_pub),
        None,
    )
    .await
    .expect("iroh publish");
    iroh_broadcast.announce().expect("announce");
    let iroh_reader = moq_tokio::origin::spawn();
    let iroh_follow = iroh_reader.consume();
    let iroh_reading = iroh_connect(
        &client_endpoint,
        relay_addr,
        b"moq-lite-06",
        "moq-lite-06",
        &token_b,
        None,
        Some(iroh_reader),
    )
    .await
    .expect("iroh read");
    let mut pending = iroh_follow.follow(&name_b, None).expect("follow");
    let follow = pending.available();
    tokio::pin!(follow);
    let announced = tokio::time::timeout(Duration::from_secs(8), async {
        tokio::select! {
            announced = &mut follow => announced,
            err = iroh_publishing.closed() => panic!("iroh publisher closed before announce: {err:?}"),
            err = iroh_reading.closed() => panic!("iroh reader closed before announce: {err:?}"),
        }
    })
    .await
    .expect("iroh announce bound")
    .expect("iroh announce closed")
    .expect("iroh announce");
    let mut iroh_groups = announced.track("video").expect("track").subscribe(None).await.expect("iroh subscribe");
    let mut iroh_group = iroh_track.append_group(moq_net::Timestamp::unscaled(0)).expect("group");
    iroh_group.write_frame(moq_net::Timestamp::unscaled(0), PAYLOAD.as_slice()).expect("frame");
    iroh_group.finish().expect("finish");
    let mut got = tokio::time::timeout(Duration::from_secs(8), iroh_groups.recv_group())
        .await
        .expect("iroh group bound")
        .expect("iroh group err")
        .expect("iroh group");
    let frame = tokio::time::timeout(Duration::from_secs(8), got.read_frame())
        .await
        .expect("iroh frame bound")
        .expect("iroh frame err")
        .expect("iroh frame");
    assert_eq!(frame.payload.as_ref(), PAYLOAD.as_slice());
    assert!(
        wait_notes(&book, id_b, false, &[KNOWN_N]).await,
        "iroh ingress {} full {} last_account {}",
        format!("{:?}", book.notes(id_b, false)),
        book.debug(),
        moq_relay::last_account()
    );
    assert!(
        wait_notes(&book, id_b, true, &[KNOWN_N]).await,
        "iroh egress {} full {}",
        format!("{:?}", book.notes(id_b, true)),
        book.debug()
    );
    assert_eq!(book.notes(id_a, false), vec![KNOWN_N], "other owner changed A ingress {}", book.debug());
    let mut a_egress = book.notes(id_a, true);
    a_egress.sort_unstable();
    assert_eq!(a_egress, vec![KNOWN_N, KNOWN_N], "other owner changed A egress {}", book.debug());
    drop(iroh_reading);
    drop(iroh_publishing);
    drop(router);
    limited.trigger.start();
    baseline.trigger.start();
    let _ = (raw_a, who_b);
}
