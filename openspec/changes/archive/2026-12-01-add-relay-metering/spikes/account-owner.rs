//! Verified canonical owner is the observer account.
//!
//! `Session::observer` still allocates `NEXT_ACCOUNT` when no map is installed.
//! This fixture installs `set_account_of`. The callback calls product
//! `owner_of_root` on the grant root `cluster::scope` already holds. It does not
//! read a token payload and it does not use `token.label`. `charge_known` is not
//! called. Known-N is a 32-byte object written through a real publisher.
//!
//! The account id is an opaque `u64` allocated from a process-owned table.
//! The key is the full 32-byte owner. A prefix of those bytes is not an identity.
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

/// Process-owned map from the full 32-byte owner to an opaque account id.
/// Same owner returns the same id. The table does not evict. It refuses when
/// it is full or when the next id would overflow `u64`.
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

    fn len(&self) -> usize {
        self.by_owner.len()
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

#[test]
fn owner_table_keeps_full_identity_and_refuses_when_full() {
    let mut table = OwnerTable {
        cap: 2,
        next: 1,
        by_owner: BTreeMap::new(),
    };
    let first = [0x11; 32];
    let mut second = [0x11; 32];
    second[31] = 0x22;
    let third = [0x33; 32];
    assert_eq!(&first[..8], &second[..8]);
    assert_ne!(first, second);
    let a = table.assign(first).expect("first");
    let b = table.assign(second).expect("second");
    assert_ne!(a, b);
    assert_eq!(table.assign(first), Some(a), "same owner is retained");
    assert_eq!(table.assign(third), None, "full table refuses");
    assert_eq!(table.len(), 2, "a refusal does not evict");
    assert_eq!(table.assign(second), Some(b));

    table.next = u64::MAX;
    let mut overflow = [0x44; 32];
    overflow[0] = 0x45;
    // Cap is already full, so widen it and show the counter itself refuses.
    table.cap = 3;
    assert_eq!(table.assign(overflow), None, "checked overflow refuses");
    assert_eq!(table.len(), 2);
    assert_eq!(table.next, u64::MAX);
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

    fn accounts(&self) -> Vec<u64> {
        let inner = self.inner.lock().expect("book");
        let mut ids: Vec<u64> = inner.ingress.keys().chain(inner.egress.keys()).copied().collect();
        ids.sort_unstable();
        ids.dedup();
        ids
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

fn known(notes: &[u64]) -> usize {
    notes.iter().filter(|n| **n == KNOWN_N).count()
}

fn web_client() -> moq_tokio::Client {
    let mut web = moq_tokio::connect::Config::default();
    web.tls.insecure = Some(true);
    web.bind = Some("127.0.0.1:0".parse().unwrap());
    web.websocket.enabled = Some(false);
    web.init(Default::default()).unwrap().with_reconnect(false)
}

async fn publish(quic: std::net::SocketAddr, root: &str, token: &str, name: &str) {
    let publisher = moq_tokio::origin::spawn();
    let broadcast = publisher
        .route(name, moq_net::origin::RouteOptions::default())
        .expect("route");
    broadcast.announce().expect("announce route");
    let track = broadcast.broadcast().create_track("video", None).expect("track");
    let subscriber = moq_tokio::origin::spawn();
    let subscribed = subscriber.consume();
    // The grant already names the root. An empty dial path stays inside it.
    // Putting the root in the path as well is a second join and is not required.
    let url: url::Url = format!("https://{quic}/?jwt={token}").parse().unwrap();
    let publishing = tokio::time::timeout(
        Duration::from_secs(8),
        web_client()
            .with_publisher(&publisher)
            .connect(url.clone())
            .established(),
    )
    .await
    .expect("publish bound")
    .expect("publish");
    if let Ok(closed) = tokio::time::timeout(Duration::from_millis(200), publishing.closed()).await {
        panic!("publisher connection closed before a reader: {closed:?}");
    }
    let reading = tokio::time::timeout(
        Duration::from_secs(8),
        web_client()
            .with_subscriber(subscriber)
            .connect(url)
            .established(),
    )
    .await
    .expect("read bound")
    .expect("read");
    if let Ok(closed) = tokio::time::timeout(Duration::from_millis(200), reading.closed()).await {
        panic!("subscriber connection closed before announce: {closed:?}");
    }
    let announced = tokio::time::timeout(
        Duration::from_secs(8),
        subscribed.follow(name, None).expect("follow").available(),
    )
    .await
    .expect("announce bound")
    .expect("announce closed")
    .expect("announce");
    let inbound = announced.track("video").expect("track");
    let mut groups = tokio::time::timeout(Duration::from_secs(8), inbound.subscribe(None))
        .await
        .expect("subscribe bound")
        .expect("subscribe");
    let mut group = track.append_group(moq_net::Timestamp::unscaled(0)).expect("group");
    group
        .write_frame(moq_net::Timestamp::unscaled(0), PAYLOAD.as_slice())
        .expect("frame");
    group.finish().expect("finish");
    let mut got = tokio::time::timeout(Duration::from_secs(8), groups.recv_group())
        .await
        .expect("group bound")
        .expect("group err")
        .expect("group");
    let frame = tokio::time::timeout(Duration::from_secs(8), got.read_frame())
        .await
        .expect("frame bound")
        .expect("frame err")
        .expect("frame");
    assert_eq!(frame.payload.as_ref(), PAYLOAD.as_slice(), "{name}");
    drop(reading);
    drop(publishing);
    drop(subscribed);
    drop(publisher);
}

#[tokio::test]
async fn verified_owner_is_the_account_for_real_known_n() {
    let book = Book::new();
    moq_relay::install_observer(book.clone());
    let mut raw_a = [0x11; 32];
    let mut raw_twin = [0x11; 32];
    raw_twin[31] = 0x22;
    assert_eq!(&raw_a[..8], &raw_twin[..8]);
    assert_ne!(raw_a, raw_twin);
    let who_a = owner_text(raw_a);
    let who_twin = owner_text(raw_twin);
    let table = OwnerTable::new(8);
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

    let mut config = moq_relay::Config::default();
    config.listen.bind = Some("127.0.0.1:0".parse().unwrap());
    config.listen.tls.cert = vec![dir.path().join("cert.pem")];
    config.listen.tls.key = vec![dir.path().join("key.pem")];
    config.web.ws = false;
    let mut relay = moq_relay::Relay::load(config).await.unwrap().with_signals(false);
    let quic = relay.quic_addr().unwrap();
    let admissions = relay.admissions().unwrap();
    let cluster = relay.cluster().clone();
    let trigger = relay.shutdown_trigger().clone();
    let ready = relay.ready();
    tokio::spawn(relay.run());
    ready.wait().await.unwrap();

    let signing = Key::generate(Algorithm::EdDSA, None).unwrap();
    let keys = Arc::new(Mutex::new(KeySet {
        keys: vec![Arc::new(signing.public().unwrap())],
    }));
    let admission = mjolnir_relay::Admission::new(mjolnir_relay::Limits {
        mode: mjolnir_relay::Mode::Sessions,
        max_sessions: 8,
        max_owners: 8,
    });
    let keys_decider = Arc::clone(&keys);
    tokio::spawn(async move {
        let mut admissions = admissions;
        // `grant` documents that the decider keeps the producer. Dropping it
        // ends the lease with Reason::Dropped, which the session reports as
        // Unauthorized. The consumer alone is not the live grant.
        let mut leases = Vec::new();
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
            leases.push(producer);
            incoming.grant(consumer);
        }
    });

    let admission_cb = Arc::clone(&admission);
    cluster.set_setup_admit(Arc::new(move |root| {
        let mut guard = admission_cb
            .decide(root)
            .map_err(|_| moq_relay::AdmitFail::Other)?;
        guard.setup().map_err(|_| moq_relay::AdmitFail::Other)?;
        Ok(Box::new(Hold { guard }) as Box<dyn moq_relay::SetupHold>)
    }));

    let mut web = moq_tokio::connect::Config::default();
    web.tls.insecure = Some(true);
    web.bind = Some("127.0.0.1:0".parse().unwrap());
    let web = web.init(Default::default()).unwrap().with_reconnect(false);

    let bad = sign(&signing, "t/not-an-owner/room");
    let bad_url: url::Url = format!("https://{quic}/?jwt={bad}").parse().unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(5), web.connect(bad_url).established())
            .await
            .expect("bad bound")
            .is_err(),
        "assess refuses a non-canonical owner"
    );
    assert!(book.accounts().is_empty(), "assess refusal reserved nothing");
    assert_eq!(
        table.lock().expect("owners").len(),
        0,
        "a malformed root allocates no account"
    );
    assert!(mjolnir_relay::owner_of_root("t/not-an-owner/room").is_err());
    let (account_a, account_twin) = {
        let mut owners = table.lock().expect("owners");
        let account_a = owners.assign(raw_a).expect("A");
        let account_twin = owners.assign(raw_twin).expect("twin");
        assert_ne!(account_a, account_twin);
        assert_eq!(owners.assign(raw_a), Some(account_a));
        (account_a, account_twin)
    };
    for root in [
        format!("t/{who_a}/room"),
        format!("t/{who_a}/~open/studio"),
        format!("t/{who_a}/extra/room"),
    ] {
        let (id, _) = mjolnir_relay::owner_of_root(&root).expect("root");
        assert_eq!(owner_bytes(&id), raw_a);
    }

    let roots = [
        format!("t/{who_a}/room"),
        format!("t/{who_a}/~open/studio"),
        format!("t/{who_a}/extra/room"),
    ];
    for (index, root) in roots.iter().enumerate() {
        let token = sign(&signing, root);
        publish(quic, root, &token, &format!("shape-{index}")).await;
    }
    let other = format!("t/{who_twin}/room");
    let token_twin = sign(&signing, &other);
    publish(quic, &other, &token_twin, "other").await;

    let landed = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let ready = known(&book.notes(account_a, false)) >= 3
                && known(&book.notes(account_twin, false)) >= 1;
            if ready {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        landed.is_ok(),
        "known-N did not land on the verified accounts: {}",
        book.debug()
    );

    let ingress_a = book.notes(account_a, false);
    let ingress_twin = book.notes(account_twin, false);
    assert_eq!(known(&ingress_a), 3, "three root shapes share owner A: {ingress_a:?}");
    assert_eq!(
        known(&ingress_twin),
        1,
        "a distinct owner that shares the first eight bytes is its own account: {ingress_twin:?}"
    );
    assert!(
        book.accounts().iter().all(|id| *id == account_a || *id == account_twin),
        "accounts {:?} are only the verified owners",
        book.accounts()
    );
    assert_eq!(table.lock().expect("owners").len(), 2, "no other owner was allocated");
    let released = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if admission.counts(&who_a).sessions == 0 && admission.counts(&who_twin).sessions == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        released.is_ok(),
        "setup guards did not release: A={} twin={}",
        admission.counts(&who_a).sessions,
        admission.counts(&who_twin).sessions
    );
    trigger.start();
}
