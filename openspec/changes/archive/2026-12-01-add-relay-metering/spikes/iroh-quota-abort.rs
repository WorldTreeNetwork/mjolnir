//! Scratch fixture. Loopback Iroh, RelayMode::Disabled, negotiated moq-lite-06.
//! The reader egress reserve returns None before the chunk is handed off.
//! Meter::refuse fires the SessionGate held for IrohSessions::run. That closes
//! only the offending reader. The same owner's publisher stays up. The other
//! owner's reader receives a new 32-byte payload. After the book allows the
//! size again, a new reader on the same owner receives a later frame.
//! This does not repeat the accepted known-N profile matrix.
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use moq_auth::{Algorithm, Claims, Key, KeySet};
use moq_net::stats::{Flow, IssuerId, Notice, Permit, PermitIssuer, Reserve};

const KNOWN_N: u64 = 32;
const REFUSED: [u8; 32] = [0xA5; 32];
const LATER: [u8; 32] = [0xB6; 32];

fn owner_text(raw: [u8; 32]) -> String {
    bs58::encode(raw).into_string()
}

fn owner_bytes(text: &str) -> [u8; 32] {
    let raw = bs58::decode(text).into_vec().expect("owner");
    raw.as_slice().try_into().expect("32")
}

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
    begins: BTreeMap<u64, u32>,
    ends: BTreeMap<u64, u32>,
    edges: Vec<(u64, bool)>,
    refused: Vec<u64>,
}

struct Book {
    issuer: PermitIssuer,
    limited: u64,
    armed: AtomicBool,
    inner: Mutex<Inner>,
}

impl Book {
    fn new(limited: u64) -> Arc<Self> {
        Arc::new(Self {
            issuer: PermitIssuer::new(),
            limited,
            armed: AtomicBool::new(false),
            inner: Mutex::new(Inner {
                next: 0,
                ingress: BTreeMap::new(),
                egress: BTreeMap::new(),
                begins: BTreeMap::new(),
                ends: BTreeMap::new(),
                edges: Vec::new(),
                refused: Vec::new(),
            }),
        })
    }

    fn arm(&self) {
        self.armed.store(true, Ordering::SeqCst);
    }

    fn disarm(&self) {
        self.armed.store(false, Ordering::SeqCst);
    }

    fn notes(&self, account: u64, egress: bool) -> Vec<u64> {
        let inner = self.inner.lock().expect("book");
        let map = if egress { &inner.egress } else { &inner.ingress };
        map.get(&account).cloned().unwrap_or_default()
    }

    fn count(&self, account: u64, ends: bool) -> u32 {
        let inner = self.inner.lock().expect("book");
        let map = if ends { &inner.ends } else { &inner.begins };
        map.get(&account).copied().unwrap_or(0)
    }

    fn falses(&self, account: u64) -> usize {
        self.inner
            .lock()
            .expect("book")
            .edges
            .iter()
            .filter(|(id, active)| *id == account && !*active)
            .count()
    }

    fn refused(&self) -> Vec<u64> {
        self.inner.lock().expect("book").refused.clone()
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
        if self.armed.load(Ordering::SeqCst) && account == self.limited && flow == Flow::Egress && len == KNOWN_N {
            return None;
        }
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

    fn refuse(&self, account: u64) {
        self.inner.lock().expect("book").refused.push(account);
    }

    fn begin_pull(&self, account: u64) -> bool {
        *self.inner.lock().expect("book").begins.entry(account).or_default() += 1;
        true
    }

    fn end_pull(&self, account: u64) {
        *self.inner.lock().expect("book").ends.entry(account).or_default() += 1;
    }

    fn session_pull(&self, account: u64, held: bool) {
        self.inner.lock().expect("book").edges.push((account, held));
    }
}

fn version_of(name: &str) -> moq_net::Version {
    name.parse().expect(name)
}

struct RelayHandle {
    trigger: moq_relay::shutdown::Trigger,
    cluster: moq_relay::cluster::Cluster,
}

async fn load_cluster(
    cert: &std::path::Path,
    admission: &Arc<mjolnir_relay::Admission>,
    keys: &Arc<Mutex<KeySet>>,
    leases: &Arc<Mutex<Vec<moq_auth::lease::Producer>>>,
) -> RelayHandle {
    let mut config = moq_relay::Config::default();
    config.listen.bind = Some("127.0.0.1:0".parse().unwrap());
    config.listen.tls.cert = vec![cert.join("cert.pem")];
    config.listen.tls.key = vec![cert.join("key.pem")];
    config.web.ws = false;
    let mut relay = moq_relay::Relay::load(config).await.unwrap().with_signals(false);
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
        let mut guard = admission_cb.decide(root).map_err(|_| moq_relay::AdmitFail::Other)?;
        guard.setup().map_err(|_| moq_relay::AdmitFail::Other)?;
        Ok(Box::new(Hold { guard }) as Box<dyn moq_relay::SetupHold>)
    }));
    RelayHandle { trigger, cluster }
}

fn close_text(result: Result<moq_net::Error, tokio::time::error::Elapsed>) -> String {
    match result {
        Ok(err) => format!("{err:?}"),
        Err(_) => "timeout".into(),
    }
}

async fn iroh_connect(
    endpoint: &iroh::Endpoint,
    relay: iroh::EndpointAddr,
    token: &str,
    publisher: Option<&moq_net::origin::Producer>,
    subscriber: Option<moq_net::origin::Producer>,
) -> Result<moq_net::Session, String> {
    let connection = endpoint
        .connect(relay, b"moq-lite-06")
        .await
        .map_err(|err| format!("dial {err:?}"))?;
    let transport = moq_transport_iroh::Transport::new(connection).map_err(|err| format!("transport {err:?}"))?;
    let url: url::Url = format!("https://127.0.0.1/?jwt={token}").parse().unwrap();
    let mut client = moq_net::Client::new()
        .with_versions(moq_net::Versions::from(vec![version_of("moq-lite-06")]))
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
    match tokio::time::timeout(Duration::from_millis(800), session.closed()).await {
        Ok(err) => Err(format!("{err:?}")),
        Err(_) => Ok(session),
    }
}

async fn subscribed(
    follow: moq_net::origin::Consumer,
    name: &str,
    publishing: &moq_net::Session,
    reading: &moq_net::Session,
) -> moq_net::track::Subscriber {
    let mut pending = follow.follow(name, None).expect("follow");
    let available = pending.available();
    tokio::pin!(available);
    let announced = tokio::time::timeout(Duration::from_secs(8), async {
        tokio::select! {
            announced = &mut available => announced,
            err = publishing.closed() => panic!("publisher closed before announce: {err:?}"),
            err = reading.closed() => panic!("reader closed before announce: {err:?}"),
        }
    })
    .await
    .expect("announce bound")
    .expect("announce closed")
    .expect("announce");
    announced.track("video").expect("track").subscribe(None).await.expect("subscribe")
}

#[tokio::test]
async fn iroh_quota_abort_closes_only_the_offending_reader() {
    let mut raw_a = [0x31; 32];
    let mut raw_b = [0x31; 32];
    raw_b[31] = 0x42;
    let who_a = owner_text(raw_a);
    let who_b = owner_text(raw_b);
    let table = OwnerTable::new(8);
    let id_a = table.lock().expect("owners").assign(raw_a).unwrap();
    let id_b = table.lock().expect("owners").assign(raw_b).unwrap();
    assert_ne!(id_a, id_b);
    let book = Book::new(id_a);
    moq_relay::install_observer(book.clone());
    moq_relay::set_lite06_only(true);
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
    let relay = load_cluster(dir.path(), &admission, &keys, &leases).await;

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
    let router = mjolnir_relay::IrohSessions::new(relay.cluster.clone())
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

    let name_a = format!("t/{who_a}/known-a");
    let name_b = format!("t/{who_b}/known-b");
    let token_a = sign(&signing, &format!("t/{who_a}"));
    let token_b = sign(&signing, &format!("t/{who_b}"));

    let publisher_a = moq_tokio::origin::spawn();
    let broadcast_a = publisher_a.route(&name_a, moq_net::origin::RouteOptions::default()).expect("route a");
    let track_a = broadcast_a.broadcast().create_track("video", None).expect("track a");
    let publishing_a = iroh_connect(&client_endpoint, relay_addr.clone(), &token_a, Some(&publisher_a), None)
        .await
        .expect("iroh publish a");
    broadcast_a.announce().expect("announce a");

    let publisher_b = moq_tokio::origin::spawn();
    let broadcast_b = publisher_b.route(&name_b, moq_net::origin::RouteOptions::default()).expect("route b");
    let track_b = broadcast_b.broadcast().create_track("video", None).expect("track b");
    let publishing_b = iroh_connect(&client_endpoint, relay_addr.clone(), &token_b, Some(&publisher_b), None)
        .await
        .expect("iroh publish b");
    broadcast_b.announce().expect("announce b");

    let reader_a = moq_tokio::origin::spawn();
    let follow_a = reader_a.consume();
    let reading_a = iroh_connect(&client_endpoint, relay_addr.clone(), &token_a, None, Some(reader_a))
        .await
        .expect("iroh read a");
    let reader_b = moq_tokio::origin::spawn();
    let follow_b = reader_b.consume();
    let reading_b = iroh_connect(&client_endpoint, relay_addr.clone(), &token_b, None, Some(reader_b))
        .await
        .expect("iroh read b");

    let mut groups_a = subscribed(follow_a, &name_a, &publishing_a, &reading_a).await;
    let mut groups_b = subscribed(follow_b, &name_b, &publishing_b, &reading_b).await;
    let sessions_a = admission.counts(&who_a).sessions;
    let sessions_b = admission.counts(&who_b).sessions;
    let ends_before = book.count(id_a, true);
    let falses_before = book.falses(id_a);
    assert!(sessions_a >= 2, "A sessions before payload {sessions_a}");
    assert!(sessions_b >= 2, "B sessions before payload {sessions_b}");
    book.arm();

    let mut group_a = track_a.append_group(moq_net::Timestamp::unscaled(0)).expect("group a");
    group_a.write_frame(moq_net::Timestamp::unscaled(0), REFUSED.as_slice()).expect("frame a");
    group_a.finish().expect("finish a");

    let closed_a = close_text(tokio::time::timeout(Duration::from_secs(5), reading_a.closed()).await);
    assert!(closed_a.contains("Cancel"), "offending reader closed as {closed_a}");
    assert!(!closed_a.contains("Unauthorized"), "quota close was fetch Unauthorized: {closed_a}");
    assert_ne!(closed_a, "timeout", "reader close waited out instead of a server abort");

    let handed = tokio::time::timeout(Duration::from_secs(2), groups_a.recv_group()).await;
    if let Ok(Ok(Some(mut got))) = handed {
        let frame = tokio::time::timeout(Duration::from_secs(2), got.read_frame()).await;
        if let Ok(Ok(Some(frame))) = frame {
            assert_ne!(frame.payload.as_ref(), REFUSED.as_slice(), "refused payload was delivered");
            panic!("refused reader received a frame");
        }
    }

    let mut group_b = track_b.append_group(moq_net::Timestamp::unscaled(0)).expect("group b");
    group_b.write_frame(moq_net::Timestamp::unscaled(0), REFUSED.as_slice()).expect("frame b");
    group_b.finish().expect("finish b");
    let mut got_b = tokio::time::timeout(Duration::from_secs(8), groups_b.recv_group())
        .await
        .expect("B group bound")
        .expect("B group err")
        .expect("B group");
    let frame_b = tokio::time::timeout(Duration::from_secs(8), got_b.read_frame())
        .await
        .expect("B frame bound")
        .expect("B frame err")
        .expect("B frame");
    assert_eq!(frame_b.payload.as_ref(), REFUSED.as_slice());

    let pub_a = close_text(tokio::time::timeout(Duration::from_millis(400), publishing_a.closed()).await);
    let read_b = close_text(tokio::time::timeout(Duration::from_millis(400), reading_b.closed()).await);
    let pub_b = close_text(tokio::time::timeout(Duration::from_millis(400), publishing_b.closed()).await);
    assert_eq!(pub_a, "timeout", "A publisher closed: {pub_a}");
    assert_eq!(read_b, "timeout", "B reader closed: {read_b}");
    assert_eq!(pub_b, "timeout", "B publisher closed: {pub_b}");

    let released = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if admission.counts(&who_a).sessions + 1 == sessions_a && book.count(id_a, true) == ends_before + 1 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        released.is_ok(),
        "A sessions {} ends {} begins {}",
        admission.counts(&who_a).sessions,
        book.count(id_a, true),
        book.count(id_a, false)
    );
    assert_eq!(admission.counts(&who_b).sessions, sessions_b, "B setup changed");
    assert_eq!(book.falses(id_a), falses_before + 1, "A session pull did not release once");
    assert!(!book.notes(id_a, true).contains(&KNOWN_N), "A egress committed the refused payload {:?}", book.notes(id_a, true));
    assert!(book.notes(id_b, true).contains(&KNOWN_N), "B egress {:?}", book.notes(id_b, true));
    assert!(book.refused().contains(&id_a), "refuse callback {:?}", book.refused());
    assert!(!book.refused().contains(&id_b), "B was refused {:?}", book.refused());

    book.disarm();
    let reader_again = moq_tokio::origin::spawn();
    let follow_again = reader_again.consume();
    let reading_again = iroh_connect(&client_endpoint, relay_addr, &token_a, None, Some(reader_again))
        .await
        .expect("iroh read a again");
    let mut groups_again = subscribed(follow_again, &name_a, &publishing_a, &reading_again).await;
    let mut got_cached = tokio::time::timeout(Duration::from_secs(8), groups_again.recv_group())
        .await
        .expect("cached group bound")
        .expect("cached group err")
        .expect("cached group");
    let frame_cached = tokio::time::timeout(Duration::from_secs(8), got_cached.read_frame())
        .await
        .expect("cached frame bound")
        .expect("cached frame err")
        .expect("cached frame");
    assert_eq!(frame_cached.payload.as_ref(), REFUSED.as_slice(), "reconnected reader did not receive the object");
    let mut later = track_a.append_group(moq_net::Timestamp::unscaled(1)).expect("later group");
    later.write_frame(moq_net::Timestamp::unscaled(1), LATER.as_slice()).expect("later frame");
    later.finish().expect("later finish");
    let mut got_later = tokio::time::timeout(Duration::from_secs(8), groups_again.recv_group())
        .await
        .expect("later group bound")
        .expect("later group err")
        .expect("later group");
    let frame_later = tokio::time::timeout(Duration::from_secs(8), got_later.read_frame())
        .await
        .expect("later frame bound")
        .expect("later frame err")
        .expect("later frame");
    assert_eq!(frame_later.payload.as_ref(), LATER.as_slice(), "publisher did not deliver a frame after the budget returned");
    let again_open = close_text(tokio::time::timeout(Duration::from_millis(400), reading_again.closed()).await);
    assert_eq!(again_open, "timeout", "reconnected reader closed: {again_open}");
    assert!(book.notes(id_a, true).contains(&KNOWN_N), "post-budget egress {:?}", book.notes(id_a, true));

    drop(reading_b);
    drop(reading_again);
    drop(publishing_a);
    drop(publishing_b);
    drop(router);
    relay.trigger.start();
    let _ = (raw_a, who_b, id_b);
}
