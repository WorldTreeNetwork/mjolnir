//! Scratch fixture. Loopback Iroh, RelayMode::Disabled, negotiated moq-lite-06.
//! One verified owner. Remote datagram ingress of 32 bytes. Two readers.
//! The next handoff after both info() calls is a labeled pre-send injection,
//! not an Iroh transport Err. The other reader receives the payload.
//! Iroh `Connection::send_datagram` (1.4.1) returns `Result` and documents that
//! queued datagrams may be dropped without that call returning Err.
//! `moq-transport-iroh` `Transport::send_datagram` forwards that call and ignores
//! `SendOptions`. `max_datagram_size` is the connection maximum, or 0.
use std::sync::atomic::{AtomicU64, Ordering};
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
    slot: u32,
    kind: &'static str,
}

struct Book {
    issuer: PermitIssuer,
    account: u64,
    events: Mutex<Vec<Ev>>,
    begins: AtomicU64,
    ends: AtomicU64,
    edges_true: AtomicU64,
    edges_false: AtomicU64,
}

impl Book {
    fn new(account: u64) -> Arc<Self> {
        Arc::new(Self {
            issuer: PermitIssuer::new(),
            account,
            events: Mutex::new(Vec::new()),
            begins: AtomicU64::new(0),
            ends: AtomicU64::new(0),
            edges_true: AtomicU64::new(0),
            edges_false: AtomicU64::new(0),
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
        let slot = events.len() as u32 + 1;
        events.push(Ev {
            flow,
            range,
            len,
            slot,
            kind: "reserve",
        });
        drop(events);
        Some(self.issuer.issue(slot, 1, account, range, len, flow))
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

    fn begin_pull(&self, account: u64) -> bool {
        assert_eq!(account, self.account, "begin_pull left the owner");
        self.begins.fetch_add(1, Ordering::SeqCst);
        true
    }

    fn end_pull(&self, account: u64) {
        assert_eq!(account, self.account, "end_pull left the owner");
        self.ends.fetch_add(1, Ordering::SeqCst);
    }

    fn session_pull(&self, account: u64, held: bool) {
        assert_eq!(account, self.account, "session_pull left the owner");
        if held {
            self.edges_true.fetch_add(1, Ordering::SeqCst);
        } else {
            self.edges_false.fetch_add(1, Ordering::SeqCst);
        }
    }
}

impl Book {
    fn notice(&self, notice: Notice, kind: &'static str) {
        if notice.receipt().issuer() != self.issuer.id() {
            return;
        }
        assert_eq!(notice.receipt().account(), self.account, "{kind} left the owner");
        self.events.lock().expect("book").push(Ev {
            flow: notice.receipt().flow(),
            range: notice.receipt().range(),
            len: notice.amount(),
            slot: notice.receipt().slot(),
            kind,
        });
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

fn lens(events: &[Ev]) -> Vec<u64> {
    events.iter().map(|ev| ev.len).collect()
}

#[tokio::test(flavor = "current_thread")]
async fn iroh_datagram_handoff_releases_one_reader() {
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
        table_cb.lock().expect("owners").assign(owner_bytes(&owner))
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

    let token = sign(&signing, &format!("t/{who}"));
    let publisher = moq_tokio::origin::spawn();
    let broadcast = publisher
        .route(&format!("t/{who}/grams"), moq_net::origin::RouteOptions::default())
        .expect("route");
    broadcast.announce().expect("announce");
    let mut grams = broadcast
        .broadcast()
        .create_datagrams("tone", moq_net::datagram::Info::default())
        .expect("datagrams");
    let publishing = iroh_connect(&client_endpoint, relay_addr.clone(), &token, Some(&publisher), None)
        .await
        .expect("publish");

    async fn reader(
        endpoint: &iroh::Endpoint,
        relay: iroh::EndpointAddr,
        token: &str,
        name: &str,
    ) -> (moq_net::Session, moq_net::datagram::Consumer) {
        let origin = moq_tokio::origin::spawn();
        let follow = origin.consume();
        let session = iroh_connect(endpoint, relay, token, None, Some(origin))
            .await
            .expect("read");
        let announced = tokio::time::timeout(
            Duration::from_secs(8),
            follow.follow(name, None).expect("follow").available(),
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

    let name = format!("t/{who}/grams");
    let (first, mut first_live) = reader(&client_endpoint, relay_addr.clone(), &token, &name).await;
    let (second, mut second_live) = reader(&client_endpoint, relay_addr.clone(), &token, &name).await;
    // LABELED INJECTION. Not an Iroh SendDatagramError.
    moq_net::datagram_compose::arm_next_handoff();
    grams
        .append(moq_net::Timestamp::unscaled(0), PAYLOAD.as_slice())
        .expect("append");
    let (first_recv, second_recv) = tokio::join!(
        tokio::time::timeout(Duration::from_secs(8), first_live.recv()),
        tokio::time::timeout(Duration::from_secs(8), second_live.recv()),
    );
    let payload_of = |recv: &Result<Result<Option<moq_net::datagram::Datagram>, moq_net::Error>, tokio::time::error::Elapsed>| match recv {
        Ok(Ok(Some(datagram))) => Some(datagram.payload.clone()),
        _ => None,
    };
    let delivered = [
        payload_of(&first_recv).as_ref().map(|p| p.as_ref() == PAYLOAD.as_slice()),
        payload_of(&second_recv).as_ref().map(|p| p.as_ref() == PAYLOAD.as_slice()),
    ];
    let rows = moq_net::datagram_compose::handoff_rows();
    println!("HANDOFF {rows:?}");
    let got = delivered.iter().filter(|d| **d == Some(true)).count();
    let missed = delivered.iter().filter(|d| d.is_none()).count();
    assert_eq!((got, missed), (1, 1), "one payload and one miss\n{delivered:?}\n{first_recv:?}\n{second_recv:?}");

    for session in [&first, &second, &publishing] {
        assert!(
            tokio::time::timeout(Duration::from_millis(400), session.closed()).await.is_err(),
            "session closed"
        );
    }

    let ingress_commit = book.of(Flow::DatagramIngress, "commit");
    let ingress_release = book.of(Flow::DatagramIngress, "release");
    let egress_commit = book.of(Flow::DatagramEgress, "commit");
    let egress_release = book.of(Flow::DatagramEgress, "release");
    let ingress_reserve = book.of(Flow::DatagramIngress, "reserve");
    let egress_reserve = book.of(Flow::DatagramEgress, "reserve");
    assert_eq!(lens(&ingress_reserve), vec![KNOWN_N], "{ingress_reserve:?}");
    assert_eq!(lens(&ingress_commit), vec![KNOWN_N], "{ingress_commit:?}");
    assert!(ingress_release.is_empty(), "ingress refund {ingress_release:?}");
    assert_eq!(lens(&egress_reserve), vec![KNOWN_N, KNOWN_N], "{egress_reserve:?}");
    assert_eq!(lens(&egress_release), vec![KNOWN_N], "{egress_release:?}");
    assert_eq!(lens(&egress_commit), vec![KNOWN_N], "{egress_commit:?}");
    assert!(book.of(Flow::DatagramIngress, "settle").is_empty());
    assert!(book.of(Flow::DatagramEgress, "settle").is_empty());
    for ev in ingress_reserve.iter().chain(&egress_reserve).chain(&egress_commit).chain(&egress_release) {
        assert_eq!(ev.range, 0, "{ev:?}");
    }
    let outstanding = ingress_reserve.len() + egress_reserve.len()
        - ingress_commit.len()
        - egress_commit.len()
        - ingress_release.len()
        - egress_release.len();
    assert_eq!(outstanding, 0);

    let injected: Vec<_> = rows.iter().filter(|row| row.outcome == "injected_presend").collect();
    let sent: Vec<_> = rows.iter().filter(|row| row.outcome == "send_ok").collect();
    assert_eq!(injected.len(), 1, "trace {rows:?}");
    // Scope::is_tagged is false on the delegated consumer scope. The permit is the account signal.
    assert_eq!(injected[0].permit_tracked, Some(true), "injection was not a relay permit {rows:?}");
    assert!(!injected[0].dialer, "injection hit the dialer {rows:?}");
    assert_eq!(injected[0].account, Some(account), "{rows:?}");
    assert_eq!(injected[0].side, "egress");
    assert!(injected[0].path.ends_with("/grams"), "{}", injected[0].path);
    assert_eq!(egress_release[0].slot, injected[0].slot.expect("slot"), "release slot {rows:?} {egress_release:?}");
    let tracked_ok: Vec<_> = sent.iter().copied().filter(|row| row.permit_tracked == Some(true)).collect();
    assert_eq!(tracked_ok.len(), 1, "tracked sends {rows:?}");
    assert_eq!(tracked_ok[0].account, Some(account));
    assert!(!tracked_ok[0].dialer);
    assert_eq!(egress_commit[0].slot, tracked_ok[0].slot.expect("slot"), "commit slot {rows:?}");
    assert_ne!(injected[0].id, tracked_ok[0].id);
    let idle = rows.iter().filter(|row| row.outcome == "constructed").count();
    assert_eq!(idle, 0, "a constructed handoff never sent {rows:?}");
    let upstream = rows.iter().filter(|row| row.dialer && !row.tracked).count();
    println!("UPSTREAM_UNTRACKED {upstream} ROWS {}", rows.len());

    assert!(admission.counts(&who).sessions >= 3, "sessions {}", admission.counts(&who).sessions);
    let began = book.begins.load(Ordering::SeqCst);
    let opened = book.edges_true.load(Ordering::SeqCst);
    assert!(began > 0 && opened > 0, "pull never began {began} {opened}");

    drop(first_live);
    drop(second_live);
    drop(first);
    drop(second);
    drop(publishing);
    drop(grams);
    drop(publisher);
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let sessions = admission.counts(&who).sessions;
            let ends = book.ends.load(Ordering::SeqCst);
            let closed = book.edges_false.load(Ordering::SeqCst);
            if sessions == 0 && ends == began && closed == opened {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("admission and pull did not release");
    let rows = moq_net::datagram_compose::handoff_rows();
    println!("HANDOFF_DROPPED {rows:?}");
    assert!(rows.iter().all(|row| row.dropped), "a handoff was not dropped {rows:?}");
    assert!(
        rows.iter().any(|row| {
            row.dialer && row.permit_tracked == Some(false) && row.outcome == "send_ok" && row.path.is_empty()
        }),
        "upstream untracked sender missing {rows:?}"
    );

    drop(router);
    drop(client_endpoint);
    relay.trigger.start();
}
