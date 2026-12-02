//! Scratch fixture. Negotiated moq-lite-06 WebTransport relay.
//! One verified owner publishes a 32-byte datagram. Two reader sessions of that
//! owner subscribe before the payload. The armed reader's handoff is a labeled
//! transport error after reserve. The other reader's real send delivers the payload.
//! This is not the scripted `DatagramSend` unit and not a saturated live queue.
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
    next: u64,
    id: Option<u64>,
    owner: [u8; 32],
}

impl OwnerTable {
    fn new(owner: [u8; 32]) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            next: 1,
            id: None,
            owner,
        }))
    }

    fn assign(&mut self, owner: [u8; 32]) -> Option<u64> {
        if owner != self.owner {
            return None;
        }
        if let Some(id) = self.id {
            return Some(id);
        }
        let id = self.next;
        self.next = self.next.checked_add(1)?;
        self.id = Some(id);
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

#[derive(Clone, Debug)]
struct Ev {
    flow: Flow,
    range: u64,
    len: u64,
    kind: &'static str,
}

struct Book {
    issuer: PermitIssuer,
    account: u64,
    events: Mutex<Vec<Ev>>,
}

impl Book {
    fn new(account: u64) -> Arc<Self> {
        Arc::new(Self {
            issuer: PermitIssuer::new(),
            account,
            events: Mutex::new(Vec::new()),
        })
    }

    fn of(&self, flow: Flow, kind: &str) -> Vec<Ev> {
        self.events
            .lock()
            .expect("book")
            .iter()
            .filter(|ev| ev.flow == flow && ev.kind == kind)
            .cloned()
            .collect()
    }
}

impl Reserve for Book {
    fn issuer(&self) -> IssuerId {
        self.issuer.id()
    }

    fn reserve(&self, account: u64, range: u64, len: u64, flow: Flow) -> Option<Permit> {
        assert_eq!(account, self.account, "datagram reserve left the verified owner");
        let mut events = self.events.lock().expect("book");
        events.push(Ev {
            flow,
            range,
            len,
            kind: "reserve",
        });
        let index = events.len() as u32;
        drop(events);
        Some(self.issuer.issue(index, 1, account, range, len, flow))
    }

    fn commit(&self, notice: Notice) {
        self.notice(notice, "commit");
    }

    fn settle(&self, notice: Notice) {
        self.notice(notice, "settle");
    }

    fn release(&self, notice: Notice) {
        self.notice(notice, "release");
    }

    fn refuse(&self, account: u64) {
        panic!("datagram composition does not refuse a reserve: {account}");
    }

    fn begin_pull(&self, _account: u64) -> bool {
        true
    }

    fn end_pull(&self, _account: u64) {}

    fn session_pull(&self, _account: u64, _held: bool) {}
}

impl Book {
    fn notice(&self, notice: Notice, kind: &'static str) {
        if notice.receipt().issuer() != self.issuer.id() {
            return;
        }
        let account = notice.receipt().account();
        assert_eq!(account, self.account, "{kind} left the verified owner");
        self.events.lock().expect("book").push(Ev {
            flow: notice.receipt().flow(),
            range: notice.receipt().range(),
            len: notice.amount(),
            kind,
        });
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

fn lens(events: &[Ev]) -> Vec<u64> {
    events.iter().map(|ev| ev.len).collect()
}

async fn reader(url: &url::Url) -> (moq_tokio::Connection, moq_net::datagram::Consumer) {
    let origin = moq_tokio::origin::spawn();
    let follow = origin.consume();
    let session = tokio::time::timeout(
        Duration::from_secs(8),
        web_client().with_subscriber(origin).connect(url.clone()).established(),
    )
    .await
    .expect("reader bound")
    .expect("reader");
    let announced = tokio::time::timeout(
        Duration::from_secs(8),
        follow.follow("grams", None).expect("follow").available(),
    )
    .await
    .expect("announce bound")
    .expect("announce closed")
    .expect("announce");
    let live = announced.datagrams("tone").expect("datagrams");
    tokio::time::timeout(Duration::from_secs(8), live.info())
        .await
        .expect("info bound")
        .expect("info");
    (session, live)
}

#[tokio::test(flavor = "current_thread")]
async fn negotiated_datagram_handoff_releases_one_reader() {
    let raw = [0x31; 32];
    let who = owner_text(raw);
    let table = OwnerTable::new(raw);
    let account = table.lock().expect("owners").assign(raw).unwrap();
    let book = Book::new(account);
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
    let token = sign(&signing, &format!("t/{who}"));
    let url: url::Url = format!("https://{}/?jwt={token}", relay.quic).parse().unwrap();

    let publisher = moq_tokio::origin::spawn();
    let broadcast = publisher
        .route("grams", moq_net::origin::RouteOptions::default())
        .expect("route");
    broadcast.announce().expect("announce");
    let mut grams = broadcast
        .broadcast()
        .create_datagrams("tone", moq_net::datagram::Info::default())
        .expect("datagrams");
    let publishing = tokio::time::timeout(
        Duration::from_secs(8),
        web_client().with_publisher(&publisher).connect(url.clone()).established(),
    )
    .await
    .expect("publisher bound")
    .expect("publisher");

    let (failed, mut failed_live) = reader(&url).await;
    let (other, mut other_live) = reader(&url).await;
    // LABELED INJECTION: the next reader handoff built for this payload.
    // Both subscriptions already exist. The id is claimed once, at DatagramSend::new.
    moq_net::datagram_compose::arm_next_handoff();

    grams
        .append(moq_net::Timestamp::unscaled(0), PAYLOAD.as_slice())
        .expect("append");
    let (first_recv, second_recv) = tokio::join!(
        tokio::time::timeout(Duration::from_secs(8), failed_live.recv()),
        tokio::time::timeout(Duration::from_secs(8), other_live.recv()),
    );
    let payload_of = |recv: &Result<Result<Option<moq_net::datagram::Datagram>, moq_net::Error>, tokio::time::error::Elapsed>| match recv {
        Ok(Ok(Some(datagram))) => Some(datagram.payload.clone()),
        _ => None,
    };
    let first_payload = payload_of(&first_recv);
    let second_payload = payload_of(&second_recv);
    let ids = moq_net::datagram_compose::handoff_ids();
    let delivered = [
        first_payload.as_ref().map(|p| p.as_ref() == PAYLOAD.as_slice()),
        second_payload.as_ref().map(|p| p.as_ref() == PAYLOAD.as_slice()),
    ];
    // Subscribe order is not handoff order. arm_next claims the next DatagramSend::new
    // after both info() calls. On current_thread that was the second reader (2026-12-01
    // red: ids [1, 2, 3], first received, second elapsed). The contract is one full
    // payload and one miss, plus the book below. A third construction that never
    // reserves is recorded, not treated as a second take.
    let got = delivered.iter().filter(|d| **d == Some(true)).count();
    let missed = delivered.iter().filter(|d| d.is_none()).count();
    assert_eq!(
        (got, missed, delivered.len()),
        (1, 1, 2),
        "expected one reader to receive the payload and one to miss\nids={ids:?}\ndelivered={delivered:?}\nfirst={first_recv:?}\nsecond={second_recv:?}\nbook={:?}",
        book.events.lock().expect("book")
    );

    let failed_closed = tokio::time::timeout(Duration::from_millis(400), failed.closed()).await;
    let other_closed = tokio::time::timeout(Duration::from_millis(400), other.closed()).await;
    let publishing_closed = tokio::time::timeout(Duration::from_millis(400), publishing.closed()).await;
    assert!(failed_closed.is_err(), "armed reader session closed: {failed_closed:?}");
    assert!(other_closed.is_err(), "unaffected reader session closed: {other_closed:?}");
    assert!(publishing_closed.is_err(), "publisher session closed: {publishing_closed:?}");

    let ingress_commit = book.of(Flow::DatagramIngress, "commit");
    let ingress_release = book.of(Flow::DatagramIngress, "release");
    let egress_commit = book.of(Flow::DatagramEgress, "commit");
    let egress_release = book.of(Flow::DatagramEgress, "release");
    let ingress_reserve = book.of(Flow::DatagramIngress, "reserve");
    let egress_reserve = book.of(Flow::DatagramEgress, "reserve");
    let settle = book
        .events
        .lock()
        .expect("book")
        .iter()
        .filter(|ev| ev.kind == "settle")
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(lens(&ingress_reserve), vec![KNOWN_N], "ingress reserve {ingress_reserve:?}");
    assert_eq!(lens(&ingress_commit), vec![KNOWN_N], "ingress commit {ingress_commit:?}");
    assert!(ingress_release.is_empty(), "reader failure refunded ingress {ingress_release:?}");
    assert_eq!(lens(&egress_reserve), vec![KNOWN_N, KNOWN_N], "egress reserve {egress_reserve:?}");
    assert_eq!(lens(&egress_release), vec![KNOWN_N], "armed handoff release {egress_release:?}");
    assert_eq!(lens(&egress_commit), vec![KNOWN_N], "unaffected egress {egress_commit:?}");
    assert!(settle.is_empty(), "datagram path settled {settle:?}");
    for ev in ingress_reserve
        .iter()
        .chain(&ingress_commit)
        .chain(&egress_reserve)
        .chain(&egress_commit)
        .chain(&egress_release)
    {
        assert_eq!(ev.range, 0, "known datagram was not sequence 0: {ev:?}");
    }
    let outstanding = ingress_reserve.len() + egress_reserve.len()
        - ingress_commit.len()
        - egress_commit.len()
        - ingress_release.len()
        - egress_release.len();
    assert_eq!(outstanding, 0, "a datagram permit stayed outstanding");
    assert!(admission.counts(&who).sessions >= 3, "sessions {}", admission.counts(&who).sessions);

    drop(failed);
    drop(other);
    drop(publishing);
    relay.trigger.start();
}
