//! Scratch fixture. Negotiated moq-lite-06 WebTransport. Owner A's 32-byte
//! reader egress reserve returns None before the chunk is handed to the
//! writer. `meter.refuse` runs the book's callback and then the weak gate
//! aborts only that reader session. Owner B's reader still receives the
//! same size payload. A's setup count and pull end once.
//!
//! Request-local fetch `Unauthorized` (review b677d830) leaves the session
//! up. This close is the session abort, and its error is Cancel.
//! Datagram lifetime, coalesced pulls, and a shared-owner first/last race
//! are not this fixture.
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use moq_auth::{Algorithm, Claims, Key, KeySet};
use moq_net::stats::{Flow, IssuerId, Notice, Permit, PermitIssuer, Reserve};

const KNOWN_N: u64 = 32;
const PAYLOAD: [u8; 32] = [0xA5; 32];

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

fn web_client() -> moq_tokio::Client {
    let mut web = moq_tokio::connect::Config::default();
    web.version = vec![version_of("moq-lite-06")];
    web.tls.insecure = Some(true);
    web.bind = Some("127.0.0.1:0".parse().unwrap());
    web.websocket.enabled = Some(false);
    web.init(Default::default()).unwrap().with_reconnect(false)
}

struct RelayHandle {
    quic: std::net::SocketAddr,
    trigger: moq_relay::shutdown::Trigger,
}

async fn load_relay(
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
        let mut guard = admission_cb.decide(root).map_err(|_| moq_relay::AdmitFail::Other)?;
        guard.setup().map_err(|_| moq_relay::AdmitFail::Other)?;
        Ok(Box::new(Hold { guard }) as Box<dyn moq_relay::SetupHold>)
    }));
    RelayHandle { quic, trigger }
}

fn close_text(result: Result<Result<(), moq_tokio::Error>, tokio::time::error::Elapsed>) -> String {
    match result {
        Ok(Ok(())) => "ok".into(),
        Ok(Err(err)) => format!("{err:?}"),
        Err(_) => "timeout".into(),
    }
}

#[tokio::test]
async fn quota_abort_closes_only_the_offending_reader() {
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
    let relay = load_relay(dir.path(), &admission, &keys, &leases).await;

    let token_a = sign(&signing, &format!("t/{who_a}"));
    let token_b = sign(&signing, &format!("t/{who_b}"));
    let url_a: url::Url = format!("https://{}/?jwt={token_a}", relay.quic).parse().unwrap();
    let url_b: url::Url = format!("https://{}/?jwt={token_b}", relay.quic).parse().unwrap();

    let publisher_a = moq_tokio::origin::spawn();
    let broadcast_a = publisher_a.route("known-a", moq_net::origin::RouteOptions::default()).expect("route a");
    broadcast_a.announce().expect("announce a");
    let track_a = broadcast_a.broadcast().create_track("video", None).expect("track a");
    let publishing_a = tokio::time::timeout(
        Duration::from_secs(8),
        web_client().with_publisher(&publisher_a).connect(url_a.clone()).established(),
    )
    .await
    .expect("pub a bound")
    .expect("pub a");

    let publisher_b = moq_tokio::origin::spawn();
    let broadcast_b = publisher_b.route("known-b", moq_net::origin::RouteOptions::default()).expect("route b");
    broadcast_b.announce().expect("announce b");
    let track_b = broadcast_b.broadcast().create_track("video", None).expect("track b");
    let publishing_b = tokio::time::timeout(
        Duration::from_secs(8),
        web_client().with_publisher(&publisher_b).connect(url_b.clone()).established(),
    )
    .await
    .expect("pub b bound")
    .expect("pub b");

    let reader_a = moq_tokio::origin::spawn();
    let follow_a = reader_a.consume();
    let reading_a = tokio::time::timeout(
        Duration::from_secs(8),
        web_client().with_subscriber(reader_a).connect(url_a).established(),
    )
    .await
    .expect("reader a bound")
    .expect("reader a");
    let reader_b = moq_tokio::origin::spawn();
    let follow_b = reader_b.consume();
    let reading_b = tokio::time::timeout(
        Duration::from_secs(8),
        web_client().with_subscriber(reader_b).connect(url_b).established(),
    )
    .await
    .expect("reader b bound")
    .expect("reader b");

    let announced_a = tokio::time::timeout(Duration::from_secs(8), follow_a.follow("known-a", None).expect("follow").available())
        .await
        .expect("a announce bound")
        .expect("a announce closed")
        .expect("a announce");
    let mut groups_a = announced_a.track("video").expect("track").subscribe(None).await.expect("a subscribe");
    let announced_b = tokio::time::timeout(Duration::from_secs(8), follow_b.follow("known-b", None).expect("follow").available())
        .await
        .expect("b announce bound")
        .expect("b announce closed")
        .expect("b announce");
    let mut groups_b = announced_b.track("video").expect("track").subscribe(None).await.expect("b subscribe");
    let sessions_a = admission.counts(&who_a).sessions;
    let sessions_b = admission.counts(&who_b).sessions;
    let ends_before = book.count(id_a, true);
    let falses_before = book.falses(id_a);
    assert!(sessions_a >= 2, "A sessions before payload {sessions_a}");
    assert!(sessions_b >= 2, "B sessions before payload {sessions_b}");
    book.arm();

    let mut group_a = track_a.append_group(moq_net::Timestamp::unscaled(0)).expect("group a");
    group_a.write_frame(moq_net::Timestamp::unscaled(0), PAYLOAD.as_slice()).expect("frame a");
    group_a.finish().expect("finish a");

    let closed_a = close_text(tokio::time::timeout(Duration::from_secs(5), reading_a.closed()).await);
    assert!(closed_a.contains("Cancel"), "offending reader closed as {closed_a}");
    assert!(!closed_a.contains("Unauthorized"), "quota close was fetch Unauthorized: {closed_a}");

    let handed = tokio::time::timeout(Duration::from_secs(2), groups_a.recv_group()).await;
    if let Ok(Ok(Some(mut got))) = handed {
        let frame = tokio::time::timeout(Duration::from_secs(2), got.read_frame()).await;
        if let Ok(Ok(Some(frame))) = frame {
            assert_ne!(frame.payload.as_ref(), PAYLOAD.as_slice(), "refused payload was delivered");
            panic!("refused reader received a frame");
        }
    }

    let mut group_b = track_b.append_group(moq_net::Timestamp::unscaled(0)).expect("group b");
    group_b.write_frame(moq_net::Timestamp::unscaled(0), PAYLOAD.as_slice()).expect("frame b");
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
    assert_eq!(frame_b.payload.as_ref(), PAYLOAD.as_slice());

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
    assert!(released.is_ok(), "A sessions {} ends {} begins {}", admission.counts(&who_a).sessions, book.count(id_a, true), book.count(id_a, false));
    assert_eq!(admission.counts(&who_b).sessions, sessions_b, "B setup changed");
    assert_eq!(book.falses(id_a), falses_before + 1, "A session pull did not release once");
    assert!(!book.notes(id_a, true).contains(&KNOWN_N), "A egress settled the refused payload {:?}", book.notes(id_a, true));
    assert!(book.notes(id_b, true).contains(&KNOWN_N), "B egress {:?}", book.notes(id_b, true));
    assert!(book.refused().contains(&id_a), "refuse callback {:?}", book.refused());
    assert!(!book.refused().contains(&id_b), "B was refused {:?}", book.refused());

    drop(reading_b);
    drop(publishing_a);
    drop(publishing_b);
    relay.trigger.start();
    let _ = (raw_a, who_b, id_b);
}
