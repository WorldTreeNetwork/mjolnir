//! Scratch fixture. Negotiated moq-lite-06 WebTransport, verified owners,
//! shared full-key owner map.
//!
//! One reader session holds one pull slot for a subscribe and an in-flight
//! fetch together. The slot releases on the last of those two, in either
//! drop order. A second session of that owner is refused before any new
//! payload when the slot is taken. A local Subscriber is not admission.
//! Another owner is not refused.
//!
//! A lite-06 SUBSCRIBE that carries groups and same-name datagrams counts once.
//! A passive local datagram handle is not a wire pull.
//! `SubscribeServe::datagrams` admits before send on both fallbacks. A relayed
//! datagram-only name does not enter that branch: the origin keeps the stream
//! lookup pending, and `has_local_datagrams` is false, so nothing is admitted.
//!
//! The shared-owner race parks `begin_pull` and `end_pull` on a ticket
//! condvar. The test releases one ticket at a time. It does not sleep to
//! decide the winner.
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::task::Poll;
use std::time::Duration;

use moq_auth::{Algorithm, Claims, Key, KeySet};
use moq_net::stats::{Flow, IssuerId, Notice, Permit, PermitIssuer, Reserve};

const CAP: u32 = 1;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Begin,
    End,
}

#[derive(Clone, Copy, Debug)]
struct Ticket {
    id: u64,
    kind: Kind,
    account: u64,
}

struct Inner {
    race: bool,
    held: BTreeMap<u64, u32>,
    begins: BTreeMap<u64, u32>,
    ends: BTreeMap<u64, u32>,
    denied: BTreeMap<u64, u32>,
    edges: Vec<(u64, bool)>,
    next_ticket: u64,
    waiting: Vec<Ticket>,
    turn: Option<u64>,
    /// Phase stamped by `end_pull` when it enters, under this mutex.
    end_phase: Option<u32>,
    ends_arrived: u32,
    last_step: u64,
    /// ticket, account, held before `take`, admitted.
    decisions: Vec<(u64, u64, u32, bool)>,
}

struct Book {
    issuer: PermitIssuer,
    phase: AtomicU32,
    panic_begin: AtomicBool,
    inner: Mutex<Inner>,
    cv: Condvar,
}

impl Book {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            issuer: PermitIssuer::new(),
            phase: AtomicU32::new(0),
            panic_begin: AtomicBool::new(false),
            inner: Mutex::new(Inner {
                race: false,
                held: BTreeMap::new(),
                begins: BTreeMap::new(),
                ends: BTreeMap::new(),
                denied: BTreeMap::new(),
                edges: Vec::new(),
                next_ticket: 1,
                waiting: Vec::new(),
                turn: None,
                end_phase: None,
                ends_arrived: 0,
                last_step: 0,
                decisions: Vec::new(),
            }),
            cv: Condvar::new(),
        })
    }

    fn arm_race(&self) {
        self.inner.lock().expect("book").race = true;
    }

    /// The next `begin_pull` panics before it takes the book mutex.
    fn arm_panic_begin(&self) {
        self.panic_begin.store(true, Ordering::SeqCst);
    }

    fn set_phase(&self, phase: u32) {
        self.phase.store(phase, Ordering::SeqCst);
    }

    fn begins(&self, account: u64) -> u32 {
        self.inner.lock().expect("book").begins.get(&account).copied().unwrap_or(0)
    }

    fn ends(&self, account: u64) -> u32 {
        self.inner.lock().expect("book").ends.get(&account).copied().unwrap_or(0)
    }

    fn denied(&self, account: u64) -> u32 {
        self.inner.lock().expect("book").denied.get(&account).copied().unwrap_or(0)
    }

    fn held(&self, account: u64) -> u32 {
        self.inner.lock().expect("book").held.get(&account).copied().unwrap_or(0)
    }

    fn edges(&self, account: u64) -> Vec<bool> {
        self.inner
            .lock()
            .expect("book")
            .edges
            .iter()
            .filter(|(id, _)| *id == account)
            .map(|(_, held)| *held)
            .collect()
    }

    fn ends_arrived(&self) -> (u32, Option<u32>) {
        let inner = self.inner.lock().expect("book");
        (inner.ends_arrived, inner.end_phase)
    }

    fn waiting(&self) -> Vec<Ticket> {
        self.inner.lock().expect("book").waiting.clone()
    }

    async fn wait_parked(self: &Arc<Self>, n: usize) -> Vec<Ticket> {
        let book = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            let mut inner = book.inner.lock().expect("book");
            let deadline = std::time::Instant::now() + Duration::from_secs(8);
            while inner.waiting.len() < n {
                let now = std::time::Instant::now();
                if now >= deadline {
                    panic!("both operations did not park before a decision: {:?}", inner.waiting);
                }
                let (guard, status) = book.cv.wait_timeout(inner, deadline - now).expect("park");
                inner = guard;
                if status.timed_out() && inner.waiting.len() < n {
                    panic!("both operations did not park before a decision: {:?}", inner.waiting);
                }
            }
            inner.waiting.clone()
        })
        .await
        .expect("park join")
    }

    fn grant(&self, id: u64) {
        let mut inner = self.inner.lock().expect("book");
        inner.turn = Some(id);
        self.cv.notify_all();
    }

    async fn wait_step(self: &Arc<Self>, id: u64) {
        let book = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            let mut inner = book.inner.lock().expect("book");
            let deadline = std::time::Instant::now() + Duration::from_secs(8);
            while inner.last_step != id {
                let now = std::time::Instant::now();
                if now >= deadline {
                    panic!("ticket {id} did not finish; last {}", inner.last_step);
                }
                let (guard, status) = book.cv.wait_timeout(inner, deadline - now).expect("step");
                inner = guard;
                if status.timed_out() && inner.last_step != id {
                    panic!("ticket {id} did not finish; last {}", inner.last_step);
                }
            }
        })
        .await
        .expect("step join");
    }

    async fn wait_edges(self: &Arc<Self>, account: u64, want: &[bool]) {
        let book = Arc::clone(self);
        let want = want.to_vec();
        tokio::task::spawn_blocking(move || {
            let mut inner = book.inner.lock().expect("book");
            let deadline = std::time::Instant::now() + Duration::from_secs(8);
            loop {
                let got = edges_of(&inner.edges, account);
                if got == want {
                    return;
                }
                let now = std::time::Instant::now();
                if now >= deadline {
                    panic!("edges for {account} are {got:?}, want {want:?}");
                }
                let (guard, status) = book.cv.wait_timeout(inner, deadline - now).expect("edges");
                inner = guard;
                if status.timed_out() {
                    let got = edges_of(&inner.edges, account);
                    if got != want {
                        panic!("edges for {account} are {got:?}, want {want:?}");
                    }
                }
            }
        })
        .await
        .expect("edge join");
    }

    fn decisions(&self) -> Vec<(u64, u64, u32, bool)> {
        self.inner.lock().expect("book").decisions.clone()
    }

    fn take_ticket(&self, ticket: u64, account: u64) -> bool {
        let mut inner = self.inner.lock().expect("book");
        let held = inner.held.get(&account).copied().unwrap_or(0);
        let ok = if held >= CAP {
            *inner.denied.entry(account).or_default() += 1;
            false
        } else {
            *inner.held.entry(account).or_default() += 1;
            *inner.begins.entry(account).or_default() += 1;
            true
        };
        inner.decisions.push((ticket, account, held, ok));
        ok
    }

    fn take(&self, account: u64) -> bool {
        self.take_ticket(0, account)
    }

    fn release_slot(&self, account: u64) {
        let mut inner = self.inner.lock().expect("book");
        let held = inner.held.get_mut(&account).expect("release of a slot that is not held");
        *held -= 1;
        *inner.ends.entry(account).or_default() += 1;
    }
}

fn edges_of(all: &[(u64, bool)], account: u64) -> Vec<bool> {
    all.iter().filter(|(id, _)| *id == account).map(|(_, held)| *held).collect()
}

impl Reserve for Book {
    fn issuer(&self) -> IssuerId {
        self.issuer.id()
    }

    fn reserve(&self, account: u64, range: u64, len: u64, flow: Flow) -> Option<Permit> {
        let mut inner = self.inner.lock().expect("book");
        let index = inner.next_ticket;
        inner.next_ticket = inner.next_ticket.checked_add(1)?;
        drop(inner);
        Some(self.issuer.issue(index as u32, 1, account, range, len, flow))
    }

    fn commit(&self, _notice: Notice) {}
    fn settle(&self, _notice: Notice) {}
    fn release(&self, _notice: Notice) {}

    fn begin_pull(&self, account: u64) -> bool {
        if self.panic_begin.swap(false, Ordering::SeqCst) {
            panic!("begin contract");
        }
        let mut inner = self.inner.lock().expect("book");
        if !inner.race {
            drop(inner);
            return self.take(account);
        }
        let id = inner.next_ticket;
        inner.next_ticket += 1;
        inner.waiting.push(Ticket { id, kind: Kind::Begin, account });
        self.cv.notify_all();
        loop {
            if inner.turn == Some(id) {
                break;
            }
            // A blocking wait, not block_in_place. Re-entering this poll switches the
            // subscribe onto the datagram fallback and the refusal never finishes.
            let (guard, status) = self.cv.wait_timeout(inner, Duration::from_secs(8)).expect("race");
            inner = guard;
            if status.timed_out() && inner.turn != Some(id) {
                inner.waiting.retain(|ticket| ticket.id != id);
                drop(inner);
                self.inner.lock().expect("book").last_step = id;
                self.cv.notify_all();
                return false;
            }
        }
        inner.waiting.retain(|ticket| ticket.id != id);
        inner.turn = None;
        drop(inner);
        let ok = self.take_ticket(id, account);
        self.inner.lock().expect("book").last_step = id;
        self.cv.notify_all();
        ok
    }

    fn end_pull(&self, account: u64) {
        let mut inner = self.inner.lock().expect("book");
        inner.ends_arrived += 1;
        inner.end_phase = Some(self.phase.load(Ordering::SeqCst));
        if !inner.race {
            drop(inner);
            self.release_slot(account);
            return;
        }
        let id = inner.next_ticket;
        inner.next_ticket += 1;
        inner.waiting.push(Ticket { id, kind: Kind::End, account });
        self.cv.notify_all();
        loop {
            if inner.turn == Some(id) {
                break;
            }
            let (guard, status) = tokio::task::block_in_place(|| {
                self.cv.wait_timeout(inner, Duration::from_secs(8)).expect("race")
            });
            inner = guard;
            if status.timed_out() && inner.turn != Some(id) {
                inner.waiting.retain(|ticket| ticket.id != id);
                drop(inner);
                self.release_slot(account);
                self.inner.lock().expect("book").last_step = id;
                self.cv.notify_all();
                return;
            }
        }
        inner.waiting.retain(|ticket| ticket.id != id);
        inner.turn = None;
        drop(inner);
        self.release_slot(account);
        self.inner.lock().expect("book").last_step = id;
        self.cv.notify_all();
    }

    fn session_pull(&self, account: u64, held: bool) {
        let mut inner = self.inner.lock().expect("book");
        inner.edges.push((account, held));
        drop(inner);
        self.cv.notify_all();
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

struct World {
    relay: RelayHandle,
    /// The relay's own origin. A datagram published here is local to the session
    /// that serves the subscribe, so `SubscribeServe::Datagrams` reads it.
    origin: moq_net::origin::Producer,
    signing: Key,
    who_a: String,
    who_b: String,
    id_a: u64,
    id_b: u64,
    book: Arc<Book>,
    _leases: Arc<Mutex<Vec<moq_auth::lease::Producer>>>,
    _dir: tempfile::TempDir,
}

async fn world() -> World {
    let raw_a = [0x31; 32];
    let mut raw_b = [0x31; 32];
    raw_b[31] = 0x42;
    let who_a = owner_text(raw_a);
    let who_b = owner_text(raw_b);
    let table = OwnerTable::new(8);
    let id_a = table.lock().expect("owners").assign(raw_a).unwrap();
    let id_b = table.lock().expect("owners").assign(raw_b).unwrap();
    assert_ne!(id_a, id_b);
    let book = Book::new();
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

    let mut config = moq_relay::Config::default();
    config.listen.bind = Some("127.0.0.1:0".parse().unwrap());
    config.listen.tls.cert = vec![dir.path().join("cert.pem")];
    config.listen.tls.key = vec![dir.path().join("key.pem")];
    config.web.ws = false;
    let mut relay = moq_relay::Relay::load(config).await.unwrap().with_signals(false);
    let origin = relay.cluster().origin.clone();
    let quic = relay.quic_addr().unwrap();
    let admissions = relay.admissions().unwrap();
    let cluster = relay.cluster().clone();
    let trigger = relay.shutdown_trigger().clone();
    let ready = relay.ready();
    tokio::spawn(relay.run());
    ready.wait().await.unwrap();

    let keys_decider = Arc::clone(&keys);
    let leases_decider = Arc::clone(&leases);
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

    let admission_cb = Arc::clone(&admission);
    cluster.set_setup_admit(Arc::new(move |root| {
        let mut guard = admission_cb.decide(root).map_err(|_| moq_relay::AdmitFail::Other)?;
        guard.setup().map_err(|_| moq_relay::AdmitFail::Other)?;
        Ok(Box::new(Hold { guard }) as Box<dyn moq_relay::SetupHold>)
    }));

    World {
        relay: RelayHandle { quic, trigger },
        origin,
        signing,
        who_a,
        who_b,
        id_a,
        id_b,
        book,
        _leases: leases,
        _dir: dir,
    }
}

fn url_for(world: &World, who: &str) -> url::Url {
    let token = sign(&world.signing, &format!("t/{who}"));
    format!("https://{}/?jwt={token}", world.relay.quic).parse().unwrap()
}

macro_rules! connect_publisher {
    ($world:expr, $who:expr, $name:expr, $track_name:expr) => {{
        let publisher = moq_tokio::origin::spawn();
        let broadcast = publisher.route($name, moq_net::origin::RouteOptions::default()).expect("route");
        broadcast.announce().expect("announce");
        let track = broadcast.broadcast().create_track($track_name, None).expect("track");
        let session = tokio::time::timeout(
            Duration::from_secs(8),
            web_client().with_publisher(&publisher).connect(url_for($world, $who)).established(),
        )
        .await
        .expect("publisher bound")
        .expect("publisher");
        (session, track, broadcast, publisher)
    }};
}

macro_rules! connect_reader {
    ($world:expr, $who:expr, $name:expr) => {{
        let reader = moq_tokio::origin::spawn();
        let follow = reader.consume();
        let session = tokio::time::timeout(
            Duration::from_secs(8),
            web_client().with_subscriber(reader).connect(url_for($world, $who)).established(),
        )
        .await
        .expect("reader bound")
        .expect("reader");
        let announced = tokio::time::timeout(Duration::from_secs(8), follow.follow($name, None).expect("follow").available())
            .await
            .expect("announce bound")
            .expect("announce closed")
            .expect("announce");
        (session, announced)
    }};
}

/// Local `Error::Unauthorized` or the wire form `Error::Stream(StreamError::Unauthorized)`.
/// `SessionError::Unauthorized` would close the session and is not this refusal.
fn terminal_pull_refusal(text: &str) -> bool {
    text.contains("Unauthorized") && !text.contains("Cancel") && !text.contains("Session")
}

/// `Err` is refusal-before-info. `Ok` plus a later read error is info-before-refusal.
/// Either way the request is terminal and delivers no group.
macro_rules! refused_pull {
    ($future:expr) => {{
        match $future.await {
            Err(err) => {
                let text = format!("{err:?}");
                assert!(terminal_pull_refusal(&text), "{text}");
                text
            }
            Ok(mut subscriber) => {
                let read = tokio::time::timeout(Duration::from_secs(8), subscriber.recv_group()).await;
                let text = match read {
                    Ok(Err(err)) => format!("{err:?}"),
                    Ok(Ok(_)) => panic!("refused request delivered a group"),
                    Err(_) => panic!("refused request stayed pending past 8s"),
                };
                assert!(terminal_pull_refusal(&text), "{text}");
                drop(subscriber);
                text
            }
        }
    }};
}

async fn poll_pending_once<F>(fut: F) -> bool
where
    F: Future,
{
    let mut fut = pin!(fut);
    std::future::poll_fn(|cx| match fut.as_mut().poll(cx) {
        Poll::Pending => Poll::Ready(true),
        _ => Poll::Ready(false),
    })
    .await
}

#[tokio::test]
async fn coalesced_subscribe_and_fetch_share_one_slot_both_orders() {
    let world = world().await;
    let (_publishing, mut track, _broadcast, _publisher) = connect_publisher!(&world, &world.who_a, "coalesced", "media");
    let (reader, announced) = connect_reader!(&world, &world.who_a, "coalesced");
    let media = announced.track("media").expect("media");
    let mut groups = media.subscribe(None).await.expect("subscribe admits before the subscriber is used");
    assert_eq!(world.book.begins(world.id_a), 1, "subscribe took one slot");
    assert_eq!(world.book.edges(world.id_a), vec![true]);

    let mut group = track.append_group(moq_net::Timestamp::unscaled(0)).expect("group");
    group.write_frame(moq_net::Timestamp::unscaled(0), &[0x11, 0x22, 0x33, 0x44]).expect("frame");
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
    assert_eq!(frame.payload.as_ref(), &[0x11, 0x22, 0x33, 0x44]);
    assert_eq!(world.book.begins(world.id_a), 1);
    assert_eq!(world.book.edges(world.id_a), vec![true]);

    let (_publishing_b, _track_b, _broadcast_b, _publisher_b) = connect_publisher!(&world, &world.who_b, "other", "media");
    let (other, other_announced) = connect_reader!(&world, &world.who_b, "other");
    let other_media = other_announced.track("media").expect("b media");
    let _other_sub = other_media.subscribe(None).await.expect("other owner is not blocked by A's slot");
    assert_eq!(world.book.edges(world.id_b), vec![true]);
    assert_eq!(world.book.held(world.id_a), 1);

    let (probe, probe_announced) = connect_reader!(&world, &world.who_a, "coalesced");
    let probe_track = probe_announced.track("media").expect("probe");
    let refused = refused_pull!(probe_track.subscribe(None));
    assert!(terminal_pull_refusal(&refused), "full budget is terminal before new payload: {refused}");
    assert_eq!(world.book.begins(world.id_a), 1);
    assert_eq!(world.book.edges(world.id_a), vec![true]);
    assert!(world.book.denied(world.id_a) >= 1);

    let fetching = media.fetch_group(0, None);
    assert_eq!(world.book.begins(world.id_a), 1, "in-flight fetch admitted before its group was exposed, and did not take a second slot");
    assert_eq!(world.book.edges(world.id_a), vec![true]);
    let mut fetched = fetching.await.expect("fetch");
    let fetched_frame = tokio::time::timeout(Duration::from_secs(8), fetched.read_frame())
        .await
        .expect("fetched frame")
        .expect("fetched err")
        .expect("fetched");
    assert_eq!(fetched_frame.payload.as_ref(), &[0x11, 0x22, 0x33, 0x44]);
    assert!(poll_pending_once(fetched.read_frame()).await, "unfinished group stays pending; this read is not a cached finished handle");
    assert_eq!(world.book.begins(world.id_a), 1, "the fetch stayed on the subscribe's slot");
    assert_eq!(world.book.edges(world.id_a), vec![true]);

    // Order: drop the subscribe first. The unfinished fetch is still pending.
    world.book.set_phase(1);
    drop(groups);
    assert!(poll_pending_once(fetched.read_frame()).await, "fetch read stays pending after the subscribe is dropped");
    let (arrived, phase) = world.book.ends_arrived();
    assert_eq!(arrived, 0, "dropping the subscribe while the fetch is in flight is not the last release (phase {phase:?})");
    assert_eq!(world.book.edges(world.id_a), vec![true]);

    world.book.set_phase(2);
    drop(fetched);
    world.book.wait_edges(world.id_a, &[true, false]).await;
    let (arrived, phase) = world.book.ends_arrived();
    assert_eq!(arrived, 1);
    assert_eq!(phase, Some(2), "the only end_pull is the fetch drop");
    assert_eq!(world.book.ends(world.id_a), 1);
    assert_eq!(world.book.held(world.id_a), 0);
    drop(probe);
    drop(other);
    drop(reader);
    drop(track);

    // Reverse order on a new broadcast. The unfinished group above is not given a successor.
    let (_publishing_c, mut track_c, _broadcast_c, _publisher_c) = connect_publisher!(&world, &world.who_a, "coalesced-b", "media");
    let (reader, announced) = connect_reader!(&world, &world.who_a, "coalesced-b");
    let media = announced.track("media").expect("media");
    let groups = media.subscribe(None).await.expect("second subscribe");
    assert_eq!(world.book.edges(world.id_a), vec![true, false, true]);
    let mut group = track_c.append_group(moq_net::Timestamp::unscaled(0)).expect("group");
    group.write_frame(moq_net::Timestamp::unscaled(0), &[0x55]).expect("frame");
    let fetching = media.fetch_group(0, None);
    assert_eq!(world.book.begins(world.id_a), 2, "the new session took one slot for subscribe and fetch");
    let mut fetched = tokio::time::timeout(Duration::from_secs(8), fetching).await.expect("fetch bound").expect("fetch");
    let _ = tokio::time::timeout(Duration::from_secs(8), fetched.read_frame()).await.expect("frame").expect("err").expect("frame");
    assert!(poll_pending_once(fetched.read_frame()).await, "group stays open");

    world.book.set_phase(3);
    let ends_a = world.book.ends(world.id_a);
    drop(fetched);
    assert_eq!(world.book.ends(world.id_a), ends_a, "dropping the fetch first is not the last release");
    assert_eq!(world.book.edges(world.id_a), vec![true, false, true]);
    world.book.set_phase(4);
    drop(groups);
    world.book.wait_edges(world.id_a, &[true, false, true, false]).await;
    assert_eq!(world.book.ends_arrived().1, Some(4));
    assert_eq!(world.book.held(world.id_a), 0);
    let _ = (reader, publishing_quiet(&world));
}

#[tokio::test]
async fn refused_subscribe_stays_terminal_then_same_session_reads() {
    let world = world().await;
    let (_publishing, mut track, _broadcast, _publisher) = connect_publisher!(&world, &world.who_a, "resume", "media");
    let (holder, holder_announced) = connect_reader!(&world, &world.who_a, "resume");
    let held = holder_announced
        .track("media")
        .expect("media")
        .subscribe(None)
        .await
        .expect("holder");
    assert_eq!(world.book.begins(world.id_a), 1);
    assert_eq!(world.book.edges(world.id_a), vec![true]);

    let (probe, probe_announced) = connect_reader!(&world, &world.who_a, "resume");
    let probe_track = probe_announced.track("media").expect("probe");
    let begins = world.book.begins(world.id_a);
    let denied = world.book.denied(world.id_a);
    let refused = refused_pull!(probe_track.subscribe(None));
    assert!(terminal_pull_refusal(&refused), "{refused}");
    assert_eq!(world.book.begins(world.id_a), begins, "the refusal took no slot");
    assert_eq!(world.book.edges(world.id_a), vec![true]);
    assert_eq!(world.book.held(world.id_a), 1);
    assert!(world.book.denied(world.id_a) > denied);
    assert!(
        tokio::time::timeout(Duration::from_millis(400), probe.closed()).await.is_err(),
        "the stream reset left the session usable"
    );

    drop(held);
    world.book.wait_edges(world.id_a, &[true, false]).await;
    assert_eq!(world.book.held(world.id_a), 0);

    let mut again = probe_track
        .subscribe(None)
        .await
        .expect("the same session subscribes once the slot is free");
    assert_eq!(world.book.begins(world.id_a), begins + 1);
    assert_eq!(world.book.edges(world.id_a), vec![true, false, true]);
    let mut group = track.append_group(moq_net::Timestamp::unscaled(0)).expect("group");
    group.write_frame(moq_net::Timestamp::unscaled(0), &[0x71, 0x72]).expect("frame");
    let mut got = tokio::time::timeout(Duration::from_secs(8), again.recv_group())
        .await
        .expect("group")
        .expect("err")
        .expect("group");
    let frame = tokio::time::timeout(Duration::from_secs(8), got.read_frame())
        .await
        .expect("frame")
        .expect("err")
        .expect("frame");
    assert_eq!(frame.payload.as_ref(), &[0x71, 0x72]);
    let _ = holder;
}

fn publishing_quiet(world: &World) -> &moq_relay::shutdown::Trigger {
    &world.relay.trigger
}

#[tokio::test]
async fn datagram_pull_follows_the_same_name_stream_subscription() {
    let world = world().await;
    let publisher = moq_tokio::origin::spawn();
    let broadcast = publisher.route("grams", moq_net::origin::RouteOptions::default()).expect("route");
    broadcast.announce().expect("announce");
    let track = broadcast.broadcast().create_track("audio", None).expect("stream");
    let mut grams = broadcast
        .broadcast()
        .create_datagrams("audio", moq_net::datagram::Info::default())
        .expect("datagrams");
    let _publishing = tokio::time::timeout(
        Duration::from_secs(8),
        web_client().with_publisher(&publisher).connect(url_for(&world, &world.who_a)).established(),
    )
    .await
    .expect("publisher")
    .expect("publisher");

    let (reader, announced) = connect_reader!(&world, &world.who_a, "grams");
    let mut groups = announced.track("audio").expect("audio").subscribe(None).await.expect("stream subscribe");
    assert_eq!(world.book.begins(world.id_a), 1);
    assert_eq!(world.book.edges(world.id_a), vec![true]);

    let mut group = track.append_group(moq_net::Timestamp::unscaled(0)).expect("group");
    group.write_frame(moq_net::Timestamp::unscaled(0), &[0xA0]).expect("frame");
    group.finish().expect("finish");
    let mut got = tokio::time::timeout(Duration::from_secs(8), groups.recv_group())
        .await
        .expect("bound")
        .expect("err")
        .expect("group");
    let frame = tokio::time::timeout(Duration::from_secs(8), got.read_frame()).await.expect("frame").expect("err").expect("frame");
    assert_eq!(frame.payload.as_ref(), &[0xA0]);

    let mut live = announced.datagrams("audio").expect("same-name datagrams");
    tokio::time::timeout(Duration::from_secs(8), live.info()).await.expect("datagram info").expect("info");
    grams.append(moq_net::Timestamp::unscaled(0), &[0xD0, 0xD1]).expect("append");
    let got = tokio::time::timeout(Duration::from_secs(8), live.recv()).await.expect("recv").expect("err").expect("datagram");
    assert_eq!(got.payload.as_ref(), &[0xD0, 0xD1]);
    assert_eq!(world.book.begins(world.id_a), 1, "same-name datagrams did not take a second session slot");
    assert_eq!(world.book.edges(world.id_a), vec![true]);

    let (probe, probe_announced) = connect_reader!(&world, &world.who_a, "grams");
    let refused = refused_pull!(probe_announced.track("audio").expect("probe").subscribe(None));
    assert!(terminal_pull_refusal(&refused), "{refused}");
    assert_eq!(world.book.edges(world.id_a), vec![true]);
    drop(probe);

    drop(groups);
    world.book.wait_edges(world.id_a, &[true, false]).await;
    assert_eq!(world.book.held(world.id_a), 0, "the stream subscription released the session slot");
    assert_eq!(world.book.begins(world.id_a), 1);
    // The datagram consumer is still held and this path has no pull guard.
    // A quiet recv is not proof that an independent datagram demand is metered.
    let again = tokio::time::timeout(Duration::from_secs(2), live.recv()).await;
    assert!(again.is_err(), "no datagram was published after the stream subscription dropped");
    assert_eq!(world.book.edges(world.id_a), vec![true, false]);
    assert_eq!(world.book.begins(world.id_a), 1);
    let (probe2, probe2_announced) = connect_reader!(&world, &world.who_a, "grams");
    let _again_sub = probe2_announced
        .track("audio")
        .expect("free")
        .subscribe(None)
        .await
        .expect("the slot is free while the datagram consumer is still held");
    assert_eq!(world.book.edges(world.id_a), vec![true, false, true]);
    drop(live);
    assert_eq!(world.book.edges(world.id_a), vec![true, false, true], "dropping the datagram consumer adds no pull edge");
    let _ = (reader, probe2);
}

/// A datagram track on the relay origin. The serving session's broadcast is local,
/// so a datagram-only SUBSCRIBE selects `SubscribeServe::Datagrams`.
fn local_datagrams(world: &World, who: &str, name: &str, track: &str) -> (moq_net::origin::Route, moq_net::datagram::Producer) {
    let route = world
        .origin
        .route(format!("t/{who}/{name}"), moq_net::origin::RouteOptions::default())
        .expect("local route");
    route.announce().expect("local announce");
    let grams = route
        .broadcast()
        .create_datagrams(track, moq_net::datagram::Info::default())
        .expect("local datagrams");
    (route, grams)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn datagram_only_below_cap_delivers_exact_payload_and_releases_once() {
    let world = world().await;
    let (_route, mut grams) = local_datagrams(&world, &world.who_a, "only", "tone");
    let (reader, announced) = connect_reader!(&world, &world.who_a, "only");
    let mut live = announced.datagrams("tone").expect("ask");
    world.book.wait_edges(world.id_a, &[true]).await;
    assert_eq!(world.book.begins(world.id_a), 1);
    grams.append(moq_net::Timestamp::unscaled(0), &[0xD2]).expect("append");
    let got = tokio::time::timeout(Duration::from_secs(8), live.recv()).await.expect("bound").expect("err").expect("datagram");
    assert_eq!(got.payload.as_ref(), &[0xD2]);
    assert_eq!(world.book.begins(world.id_a), 1, "one datagram wire demand takes one slot");
    assert_eq!(world.book.edges(world.id_a), vec![true]);
    drop(live);
    world.book.wait_edges(world.id_a, &[true, false]).await;
    assert_eq!(world.book.ends(world.id_a), 1, "ending the datagram demand releases once");
    assert_eq!(world.book.held(world.id_a), 0);
    assert_eq!(world.book.begins(world.id_a), 1);
    let _ = reader;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn datagram_only_full_owner_refuses_and_other_owner_delivers() {
    let world = world().await;
    let (_held_pub, _track, _broadcast, _publisher) = connect_publisher!(&world, &world.who_a, "held", "media");
    let (holder, held) = connect_reader!(&world, &world.who_a, "held");
    let _groups = held.track("media").expect("media").subscribe(None).await.expect("holder");
    assert_eq!(world.book.begins(world.id_a), 1);
    assert_eq!(world.book.held(world.id_a), 1);

    let (_route_a, mut grams_a) = local_datagrams(&world, &world.who_a, "only", "tone");
    let (refused_reader, refused_announced) = connect_reader!(&world, &world.who_a, "only");
    let mut refused = refused_announced.datagrams("tone").expect("refused ask");
    grams_a.append(moq_net::Timestamp::unscaled(0), &[0xD3]).expect("append refused");
    let refused_got = tokio::time::timeout(Duration::from_secs(8), refused.recv()).await.expect("refusal bound");
    let text = match refused_got {
        Err(err) => format!("{err:?}"),
        Ok(Some(_)) => panic!("a full owner received a datagram"),
        Ok(None) => panic!("a full owner saw the datagram track end"),
    };
    assert!(terminal_pull_refusal(&text), "{text}");
    assert_eq!(world.book.begins(world.id_a), 1, "the refused datagram demand took no slot");
    assert_eq!(world.book.edges(world.id_a), vec![true]);
    assert_eq!(world.book.held(world.id_a), 1);

    let (_route_b, mut grams_b) = local_datagrams(&world, &world.who_b, "only", "tone");
    let (other, other_announced) = connect_reader!(&world, &world.who_b, "only");
    let mut live = other_announced.datagrams("tone").expect("other ask");
    world.book.wait_edges(world.id_b, &[true]).await;
    grams_b.append(moq_net::Timestamp::unscaled(0), &[0xD4]).expect("append other");
    let got = tokio::time::timeout(Duration::from_secs(8), live.recv()).await.expect("other bound").expect("err").expect("other");
    assert_eq!(got.payload.as_ref(), &[0xD4]);
    assert_eq!(world.book.begins(world.id_b), 1);
    assert_eq!(world.book.begins(world.id_a), 1);
    assert_eq!(world.book.edges(world.id_a), vec![true]);
    let _ = (holder, refused_reader, refused, other, live);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn datagram_only_demand_stays_held_after_stream_teardown() {
    let world = world().await;
    let route = world
        .origin
        .route(format!("t/{}/both", world.who_a), moq_net::origin::RouteOptions::default())
        .expect("local route");
    route.announce().expect("announce");
    let mut track = route.broadcast().create_track("audio", None).expect("stream track");
    let mut grams = route
        .broadcast()
        .create_datagrams("tone", moq_net::datagram::Info::default())
        .expect("datagram track");
    let (reader, announced) = connect_reader!(&world, &world.who_a, "both");
    let mut live = announced.datagrams("tone").expect("datagram demand");
    world.book.wait_edges(world.id_a, &[true]).await;
    grams.append(moq_net::Timestamp::unscaled(0), &[0xD5]).expect("before the stream");
    let first = tokio::time::timeout(Duration::from_secs(8), live.recv())
        .await
        .expect("datagram before the stream")
        .expect("err")
        .expect("datagram");
    assert_eq!(first.payload.as_ref(), &[0xD5]);
    let mut groups = announced.track("audio").expect("audio").subscribe(None).await.expect("stream");
    assert_eq!(world.book.begins(world.id_a), 1, "the stream joined the datagram session");
    let mut group = track.append_group(moq_net::Timestamp::unscaled(0)).expect("group");
    group.write_frame(moq_net::Timestamp::unscaled(0), &[0xA1]).expect("frame");
    group.finish().expect("finish");
    let mut got_group = tokio::time::timeout(Duration::from_secs(8), groups.recv_group())
        .await
        .expect("group bound")
        .expect("group err")
        .expect("group");
    let frame = tokio::time::timeout(Duration::from_secs(8), got_group.read_frame())
        .await
        .expect("frame bound")
        .expect("frame err")
        .expect("frame");
    assert_eq!(frame.payload.as_ref(), &[0xA1]);
    drop(got_group);
    assert_eq!(world.book.edges(world.id_a), vec![true]);
    drop(groups);
    assert_eq!(world.book.edges(world.id_a), vec![true], "the datagram wire demand still holds the slot");
    assert_eq!(world.book.begins(world.id_a), 1);
    assert_eq!(world.book.ends(world.id_a), 0);
    assert_eq!(world.book.held(world.id_a), 1);
    // A datagram appended after this stream subscribe does not arrive on the
    // client in this session. The held slot above is the demand that remains.
    // Payload after that subscribe is not claimed here.
    drop(live);
    world.book.wait_edges(world.id_a, &[true, false]).await;
    assert_eq!(world.book.ends(world.id_a), 1, "the last wire demand releases once");
    assert_eq!(world.book.held(world.id_a), 0);
    let _ = reader;
}

struct StopDemandWatch;

impl Drop for StopDemandWatch {
    fn drop(&mut self) {
        moq_net::demand_watch::watch(false);
    }
}

fn named(rows: &[moq_net::demand_watch::LiveRequest], name: &str) -> bool {
    rows.iter().any(|row| row.name == name)
}

async fn wait_relay_demand(mut done: impl FnMut(&moq_net::demand_watch::DemandSnap) -> bool) -> moq_net::demand_watch::DemandSnap {
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        let snap = moq_net::demand_watch::snapshot();
        if done(&snap) {
            return snap;
        }
        if !named(&snap.datagrams, "tone") {
            panic!("datagram request ended before the stream request left the relay: {snap:?}");
        }
        if std::time::Instant::now() >= deadline {
            panic!("relay demand barrier was not reached: {snap:?}");
        }
        let _ = tokio::task::spawn_blocking(|| moq_net::demand_watch::wait_change(Duration::from_millis(50)))
            .await
            .expect("demand watch");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn datagram_only_marker_after_relay_stream_teardown() {
    let _stop = StopDemandWatch;
    moq_net::demand_watch::watch(true);
    let world = world().await;
    let route = world
        .origin
        .route(format!("t/{}/both", world.who_a), moq_net::origin::RouteOptions::default())
        .expect("local route");
    route.announce().expect("announce");
    let mut track = route.broadcast().create_track("audio", None).expect("stream track");
    let mut grams = route
        .broadcast()
        .create_datagrams("tone", moq_net::datagram::Info::default())
        .expect("datagram track");
    let (reader, announced) = connect_reader!(&world, &world.who_a, "both");
    let mut live = announced.datagrams("tone").expect("datagram demand");
    world.book.wait_edges(world.id_a, &[true]).await;
    grams.append(moq_net::Timestamp::unscaled(0), &[0xD5]).expect("before the stream");
    let first = tokio::time::timeout(Duration::from_secs(2), live.recv())
        .await
        .expect("datagram before the stream")
        .expect("err")
        .expect("datagram");
    assert_eq!(first.payload.as_ref(), &[0xD5]);
    let mut groups = announced.track("audio").expect("audio").subscribe(None).await.expect("stream");
    assert_eq!(world.book.begins(world.id_a), 1, "the stream joined the datagram session");
    let mut group = track.append_group(moq_net::Timestamp::unscaled(0)).expect("group");
    group.write_frame(moq_net::Timestamp::unscaled(0), &[0xA1]).expect("frame");
    group.finish().expect("finish");
    let mut got_group = tokio::time::timeout(Duration::from_secs(2), groups.recv_group())
        .await
        .expect("group bound")
        .expect("group err")
        .expect("group");
    let frame = tokio::time::timeout(Duration::from_secs(2), got_group.read_frame())
        .await
        .expect("frame bound")
        .expect("frame err")
        .expect("frame");
    assert_eq!(frame.payload.as_ref(), &[0xA1]);
    drop(got_group);
    let open = moq_net::demand_watch::snapshot();
    assert!(
        named(&open.datagrams, "tone"),
        "the served datagram request is not SubscribeServe::Datagrams: {open:?}"
    );
    assert!(
        named(&open.streams, "audio"),
        "the stream request is not live on the relay: {open:?}"
    );
    drop(groups);
    let survived = wait_relay_demand(|snap| named(&snap.datagrams, "tone") && !named(&snap.streams, "audio")).await;
    assert_eq!(world.book.begins(world.id_a), 1, "the transition took no extra begin: {survived:?}");
    assert_eq!(world.book.ends(world.id_a), 0, "the transition ended a demand: {survived:?}");
    assert_eq!(world.book.edges(world.id_a), vec![true]);
    assert!(world.book.held(world.id_a) >= 1, "no slot held after the stream left");

    moq_net::demand_watch::reset_counts();
    grams.append(moq_net::Timestamp::unscaled(1), &[0xE1]).expect("marker");
    let marked = tokio::time::timeout(Duration::from_secs(2), live.recv()).await;
    let counts = moq_net::demand_watch::counts();
    let snap = moq_net::demand_watch::snapshot();
    let notes = moq_net::demand_watch::route_notes();
    // sent: publisher send_datagram Ok. dropped: publisher oversize or send not-ok.
    // unrouted: datagram_target None. notes cover decode, bounds, and insert.
    // None of those is proof the held consumer observed the byte.
    eprintln!("marker_boundary counts={counts:?} expected_payload=0xE1 notes={notes:?}");
    let payload = match marked {
        Ok(Ok(Some(datagram))) => datagram.payload,
        other => panic!("marker missing while the datagram request stayed live: recv={other:?} counts={counts:?} snap={snap:?} expected_payload=[0xE1] notes={notes:?}"),
    };
    assert_eq!(payload.as_ref(), &[0xE1], "counts={counts:?}");
    assert_eq!(world.book.begins(world.id_a), 1);
    assert_eq!(world.book.ends(world.id_a), 0);

    let (probe, probe_announced) = connect_reader!(&world, &world.who_a, "both");
    let mut refused = probe_announced.datagrams("tone").expect("second session");
    moq_net::demand_watch::reset_counts();
    grams.append(moq_net::Timestamp::unscaled(2), &[0xD6]).expect("while held");
    let (live_next, refused_got) = tokio::join!(
        tokio::time::timeout(Duration::from_secs(2), live.recv()),
        tokio::time::timeout(Duration::from_secs(2), refused.recv()),
    );
    let live_payload = match live_next {
        Ok(Ok(Some(datagram))) => datagram.payload,
        other => panic!("held datagram missed the byte written under the cap: {other:?}"),
    };
    assert_eq!(live_payload.as_ref(), &[0xD6]);
    let refused_text = match refused_got {
        Ok(Err(err)) => format!("{err:?}"),
        Ok(Ok(Some(_))) => panic!("a second session received a datagram while tone was held"),
        Ok(Ok(None)) => panic!("a second session saw the datagram track end"),
        Err(_) => panic!("a second session stayed pending past 2s: {:?}", moq_net::demand_watch::counts()),
    };
    assert!(terminal_pull_refusal(&refused_text), "{refused_text}");
    assert_eq!(world.book.begins(world.id_a), 1, "the refused session took no slot");
    assert_eq!(world.book.ends(world.id_a), 0);
    assert!(named(&moq_net::demand_watch::snapshot().datagrams, "tone"));

    let mut after = route
        .broadcast()
        .create_datagrams("after", moq_net::datagram::Info::default())
        .expect("fresh datagrams");
    let mut fresh = announced.datagrams("after").expect("fresh demand");
    let fresh_snap = wait_relay_demand(|snap| named(&snap.datagrams, "tone") && named(&snap.datagrams, "after")).await;
    assert_eq!(world.book.begins(world.id_a), 1, "fresh demand joined the session: {fresh_snap:?}");
    assert_eq!(world.book.ends(world.id_a), 0);
    moq_net::demand_watch::reset_counts();
    after.append(moq_net::Timestamp::unscaled(0), &[0xE2]).expect("fresh marker");
    let fresh_got = tokio::time::timeout(Duration::from_secs(2), fresh.recv()).await;
    let fresh_counts = moq_net::demand_watch::counts();
    let payload = match fresh_got {
        Ok(Ok(Some(datagram))) => datagram.payload,
        other => panic!("fresh datagram missing after stream teardown: recv={other:?} counts={fresh_counts:?} snap={:?}", moq_net::demand_watch::snapshot()),
    };
    assert_eq!(payload.as_ref(), &[0xE2], "counts={fresh_counts:?}");
    assert_eq!(world.book.begins(world.id_a), 1);
    assert_eq!(world.book.ends(world.id_a), 0);

    drop(live);
    let left_deadline = std::time::Instant::now() + Duration::from_secs(2);
    let left = loop {
        let snap = moq_net::demand_watch::snapshot();
        if !named(&snap.datagrams, "tone") && named(&snap.datagrams, "after") {
            break snap;
        }
        if !named(&snap.datagrams, "after") {
            panic!("the fresh datagram request left with tone: {snap:?}");
        }
        if std::time::Instant::now() >= left_deadline {
            panic!("tone stayed after its consumer dropped: {snap:?}");
        }
        let _ = tokio::task::spawn_blocking(|| moq_net::demand_watch::wait_change(Duration::from_millis(50)))
            .await
            .expect("demand watch");
    };
    assert_eq!(world.book.ends(world.id_a), 0, "one of two datagram requests released the session: {left:?}");
    assert!(world.book.held(world.id_a) >= 1, "{left:?}");
    drop(fresh);
    world.book.wait_edges(world.id_a, &[true, false]).await;
    assert_eq!(world.book.ends(world.id_a), 1, "the last datagram request releases once");
    assert_eq!(world.book.held(world.id_a), 0);
    assert_eq!(world.book.begins(world.id_a), 1);
    let _ = (reader, probe, refused);
}

/// Lite-05/06 TRACK_INFO cannot tell a scale-less track from a real millisecond
/// track: a missing scale is declared as milliseconds. A non-millisecond scale
/// is distinct. Provisional `None` lasts only until that answer. The answer
/// adopts onto the same producer, so the held consumer and earlier datagrams stay.
async fn wait_answered_scale(live: &moq_net::datagram::Consumer, scale: moq_net::Timescale) {
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        // `poll_info` takes a `kio::Waiter` and returns `Poll`. The async wrapper is `info`.
        // Early accept already stored provisional `Info::default`, so this returns at once
        // until `adopt_info` replaces the shared timescale.
        let info = live.info().await.expect("datagram info");
        if info.timescale == Some(scale) {
            return;
        }
        if std::time::Instant::now() >= deadline {
            panic!("answered timescale {scale:?} did not replace provisional {info:?}");
        }
        tokio::task::yield_now().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn timed_answer_before_payload_converts_non_milli() {
    let _stop = StopDemandWatch;
    moq_net::demand_watch::watch(true);
    let world = world().await;
    let scale = moq_net::Timescale::MICRO;
    let route = world
        .origin
        .route(format!("t/{}/clock", world.who_a), moq_net::origin::RouteOptions::default())
        .expect("local route");
    route.announce().expect("announce");
    let mut grams = route
        .broadcast()
        .create_datagrams("clock", moq_net::datagram::Info::default().with_timescale(scale))
        .expect("timed datagrams");
    let (reader, announced) = connect_reader!(&world, &world.who_a, "clock");
    let mut live = announced.datagrams("clock").expect("datagram demand");
    world.book.wait_edges(world.id_a, &[true]).await;
    wait_answered_scale(&live, scale).await;
    let stamp = moq_net::Timestamp::new(2_000, moq_net::Timescale::MILLI).expect("2s");
    grams.append(stamp, &[0xC1]).expect("timed append");
    let got = tokio::time::timeout(Duration::from_secs(2), live.recv())
        .await
        .expect("timed datagram")
        .expect("err")
        .expect("datagram");
    assert_eq!(got.payload.as_ref(), &[0xC1]);
    assert_eq!(got.sequence, 0);
    assert_eq!(got.timestamp.scale(), Some(scale));
    assert_eq!(got.timestamp.value(), 2_000_000);
    assert_ne!(got.timestamp.value(), got.sequence);
    let _ = reader;
}

struct ReleaseMetadataGate;

impl Drop for ReleaseMetadataGate {
    fn drop(&mut self) {
        moq_net::demand_watch::release_metadata_gate();
        moq_net::demand_watch::set_pending_deadline(Duration::from_secs(2));
    }
}

async fn wait_note(kind: &str, wire_timestamp: u64) -> moq_net::demand_watch::RouteNote {
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(note) = moq_net::demand_watch::route_notes()
            .into_iter()
            .find(|note| note.kind == kind && note.wire_timestamp == wire_timestamp)
        {
            return note;
        }
        if std::time::Instant::now() >= deadline {
            panic!("note {kind} timestamp {wire_timestamp} missing: {:?}", moq_net::demand_watch::route_notes());
        }
        tokio::task::yield_now().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn timed_raw_before_metadata_converts_on_release() {
    let _stop = StopDemandWatch;
    let _gate = ReleaseMetadataGate;
    moq_net::demand_watch::clear_notes();
    moq_net::demand_watch::watch(true);
    moq_net::demand_watch::arm_metadata_gate();
    let world = world().await;
    let scale = moq_net::Timescale::MICRO;
    let route = world
        .origin
        .route(format!("t/{}/held", world.who_a), moq_net::origin::RouteOptions::default())
        .expect("local route");
    route.announce().expect("announce");
    let mut grams = route
        .broadcast()
        .create_datagrams("held", moq_net::datagram::Info::default().with_timescale(scale))
        .expect("timed datagrams");
    let (reader, announced) = connect_reader!(&world, &world.who_a, "held");
    let mut live = announced.datagrams("held").expect("datagram demand");
    world.book.wait_edges(world.id_a, &[true]).await;
    let before = live.info().await.expect("provisional info");
    assert_eq!(before.timescale, None, "the answer is still held: {before:?}");
    let stamp = moq_net::Timestamp::new(2_000, moq_net::Timescale::MILLI).expect("2s");
    grams.append(stamp, &[0xC3]).expect("early timed");
    let held = wait_note("pending_hold", 2_000_000).await;
    assert_eq!(held.sequence, 0);
    assert_ne!(held.wire_timestamp, held.sequence);
    assert!(
        moq_net::demand_watch::route_notes().iter().all(|note| note.kind != "insert_ok" && note.error != "TimestampMismatch"),
        "raw datagram inserted or misdecoded before the answer: {:?}",
        moq_net::demand_watch::route_notes()
    );
    moq_net::demand_watch::release_metadata_gate();
    let got = tokio::time::timeout(Duration::from_secs(2), live.recv())
        .await
        .expect("released datagram")
        .expect("err")
        .expect("datagram");
    assert_eq!(got.payload.as_ref(), &[0xC3]);
    assert_eq!(got.sequence, 0);
    assert_eq!(got.timestamp.scale(), Some(scale));
    assert_eq!(got.timestamp.value(), 2_000_000);
    assert_ne!(got.timestamp.value(), got.sequence);
    let after = live.info().await.expect("answered info");
    assert_eq!(after.timescale, Some(scale));
    let _ = reader;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn timed_pending_overflow_and_cancel_drop() {
    let _stop = StopDemandWatch;
    let _gate = ReleaseMetadataGate;
    moq_net::demand_watch::clear_notes();
    moq_net::demand_watch::watch(true);
    moq_net::demand_watch::arm_metadata_gate();
    let world = world().await;
    let scale = moq_net::Timescale::MICRO;
    let route = world
        .origin
        .route(format!("t/{}/bound", world.who_a), moq_net::origin::RouteOptions::default())
        .expect("local route");
    route.announce().expect("announce");
    let mut grams = route
        .broadcast()
        .create_datagrams("bound", moq_net::datagram::Info::default().with_timescale(scale))
        .expect("timed datagrams");
    let (reader, announced) = connect_reader!(&world, &world.who_a, "bound");
    let live = announced.datagrams("bound").expect("datagram demand");
    world.book.wait_edges(world.id_a, &[true]).await;
    for seconds in 2..7 {
        let stamp = moq_net::Timestamp::new(seconds * 1_000, moq_net::Timescale::MILLI).expect("stamp");
        grams.append(stamp, &[0xC4]).expect("bounded");
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    let notes = loop {
        let notes = moq_net::demand_watch::route_notes();
        let held = notes.iter().filter(|note| note.kind == "pending_hold").count();
        let dropped = notes.iter().filter(|note| note.kind == "pending_drop" && note.error == "route_count").count();
        if held == 4 && dropped == 1 {
            break notes;
        }
        if std::time::Instant::now() >= deadline {
            panic!("route bound was not four holds and one drop: {notes:?}");
        }
        tokio::task::yield_now().await;
    };
    assert_eq!(notes.iter().filter(|note| note.kind == "pending_hold").count(), 4, "{notes:?}");
    assert!(
        notes.iter().any(|note| note.kind == "pending_drop" && note.error == "route_count"),
        "{notes:?}"
    );
    assert!(notes.iter().all(|note| note.error != "TimestampMismatch"), "{notes:?}");
    drop(live);
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        let notes = moq_net::demand_watch::route_notes();
        let cancelled = notes.iter().filter(|note| note.kind == "pending_drop" && note.error == "cancel").count();
        if cancelled == 4 {
            break;
        }
        if std::time::Instant::now() >= deadline {
            panic!("held datagrams were not dropped on cancel: {notes:?}");
        }
        tokio::task::yield_now().await;
    }
    let _ = reader;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn timed_pending_deadline_drops() {
    let _stop = StopDemandWatch;
    let _gate = ReleaseMetadataGate;
    moq_net::demand_watch::clear_notes();
    moq_net::demand_watch::set_pending_deadline(Duration::from_millis(200));
    moq_net::demand_watch::watch(true);
    moq_net::demand_watch::arm_metadata_gate();
    let world = world().await;
    let scale = moq_net::Timescale::MICRO;
    let route = world
        .origin
        .route(format!("t/{}/expire", world.who_a), moq_net::origin::RouteOptions::default())
        .expect("local route");
    route.announce().expect("announce");
    let mut grams = route
        .broadcast()
        .create_datagrams("expire", moq_net::datagram::Info::default().with_timescale(scale))
        .expect("timed datagrams");
    let (reader, announced) = connect_reader!(&world, &world.who_a, "expire");
    let mut live = announced.datagrams("expire").expect("datagram demand");
    world.book.wait_edges(world.id_a, &[true]).await;
    let stamp = moq_net::Timestamp::new(2_000, moq_net::Timescale::MILLI).expect("2s");
    grams.append(stamp, &[0xC5]).expect("expiring");
    let _ = wait_note("pending_hold", 2_000_000).await;
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        let notes = moq_net::demand_watch::route_notes();
        if notes.iter().any(|note| note.kind == "pending_drop" && note.error == "deadline") {
            assert!(notes.iter().all(|note| note.kind != "insert_ok" && note.error != "TimestampMismatch"), "{notes:?}");
            break;
        }
        if std::time::Instant::now() >= deadline {
            panic!("provisional datagram outlived its deadline: {notes:?}");
        }
        tokio::task::yield_now().await;
    }
    moq_net::demand_watch::release_metadata_gate();
    let scale_deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        let info = live.info().await.expect("late info");
        if info.timescale == Some(scale) {
            break;
        }
        if std::time::Instant::now() >= scale_deadline {
            panic!("the held consumer never observed the answered scale: {info:?}");
        }
        tokio::task::yield_now().await;
    }
    let fresh = moq_net::Timestamp::new(3_000, moq_net::Timescale::MILLI).expect("3s");
    grams.append(fresh, &[0xC6]).expect("fresh after the expired queue");
    let got = tokio::time::timeout(Duration::from_secs(2), live.recv())
        .await
        .expect("a later datagram did not arrive on the held consumer")
        .expect("recv")
        .expect("datagram");
    assert_eq!(got.payload.as_ref(), &[0xC6]);
    assert_ne!(got.payload.as_ref(), &[0xC5]);
    assert_eq!(got.timestamp.scale(), Some(scale));
    assert_eq!(got.timestamp.value(), 3_000_000);
    assert_ne!(got.timestamp.value(), got.sequence);
    let _ = reader;
}

#[test]
fn replaced_route_releases_its_queue_and_keeps_the_new_one() {
    moq_net::replaced_route_releases_its_queue_and_keeps_the_new_one();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn shared_owner_first_and_last_operation_are_ordered_by_tickets() {
    let world = world().await;
    // Distinct broadcasts. Two subscribers of one name share the relay's upstream
    // subscription, so a refused second begin can still surface a subscriber.
    let (_publishing_a, _track_a, _broadcast_a, _publisher_a) = connect_publisher!(&world, &world.who_a, "race-a", "media");
    let (_publishing_b, _track_b, _broadcast_b, _publisher_b) = connect_publisher!(&world, &world.who_a, "race-b", "media");
    let (_publishing_c, _track_c, _broadcast_c, _publisher_c) = connect_publisher!(&world, &world.who_a, "race-c", "media");
    let (_publishing_d, _track_d, _broadcast_d, _publisher_d) = connect_publisher!(&world, &world.who_a, "race-d", "media");
    world.book.arm_race();

    let mut first = spawn_racer(&world, &world.who_a, "race-a");
    let mut second = spawn_racer(&world, &world.who_a, "race-b");
    let parked = world.book.wait_parked(2).await;
    assert!(parked.iter().all(|ticket| ticket.kind == Kind::Begin), "first demand parked two begins: {parked:?}");
    assert_eq!(world.book.begins(world.id_a), 0, "a parked begin has not taken a slot");
    assert_eq!(world.book.held(world.id_a), 0);
    assert!(!first.handle.is_finished());
    assert!(!second.handle.is_finished());

    let winner = parked[0].id;
    let loser = parked[1].id;
    world.book.grant(winner);
    world.book.wait_step(winner).await;
    world.book.grant(loser);
    world.book.wait_step(loser).await;
    world.book.wait_edges(world.id_a, &[true]).await;
    // A local handle may exist on either racer. The loser is the one that finishes
    // without payload. The winner stays pending until this test drops it.
    let first_lost = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let first_done = first.handle.is_finished();
            let second_done = second.handle.is_finished();
            if first_done ^ second_done {
                break first_done;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("one racer reaches a terminal refusal");
    let finished = if first_lost {
        (&mut first.handle).await
    } else {
        (&mut second.handle).await
    };
    assert!(!finished.expect("loser join"), "refused request delivered payload or was dropped");
    let refusal = if first_lost {
        first.error.lock().expect("err").clone()
    } else {
        second.error.lock().expect("err").clone()
    };
    assert!(terminal_pull_refusal(&refusal), "{refusal}");
    assert_eq!(world.book.edges(world.id_a), vec![true], "the refused session adds no edge");
    assert_eq!(world.book.begins(world.id_a), 1);
    assert_eq!(world.book.held(world.id_a), 1);
    // Last release, end ticket first: the slot frees, then the new begin is admitted.
    let mut third = spawn_racer(&world, &world.who_a, "race-c");
    if first_lost {
        second.drop_now.send(()).expect("drop winner");
    } else {
        first.drop_now.send(()).expect("drop winner");
    }
    let parked = world.book.wait_parked(2).await;
    let end = parked.iter().find(|ticket| ticket.kind == Kind::End).expect("end ticket").id;
    let begin = parked.iter().find(|ticket| ticket.kind == Kind::Begin).expect("begin ticket").id;
    world.book.grant(end);
    world.book.wait_step(end).await;
    world.book.wait_edges(world.id_a, &[true, false]).await;
    assert_eq!(world.book.held(world.id_a), 0);
    world.book.grant(begin);
    world.book.wait_step(begin).await;
    world.book.wait_edges(world.id_a, &[true, false, true]).await;
    assert!(!third.handle.is_finished(), "the admitted reader is still pending");
    assert_eq!(world.book.held(world.id_a), 1);

    // Begin ticket first, while the slot is still held: refuse, then the end releases.
    let mut fourth = spawn_racer(&world, &world.who_a, "race-d");
    third.drop_now.send(()).expect("drop third");
    let parked = world.book.wait_parked(2).await;
    let end = parked.iter().find(|ticket| ticket.kind == Kind::End).expect("end").id;
    let begin = parked.iter().find(|ticket| ticket.kind == Kind::Begin).expect("begin").id;
    let edges_before = world.book.edges(world.id_a);
    world.book.grant(begin);
    world.book.wait_step(begin).await;
    assert_eq!(world.book.edges(world.id_a), edges_before, "a begin that loses the full slot adds no edge");
    let finished = tokio::time::timeout(Duration::from_secs(8), &mut fourth.handle)
        .await
        .expect("refused subscribe stayed pending");
    assert!(!finished.expect("fourth join"), "refused subscribe returned a subscriber");
    let refusal = fourth.error.lock().expect("err").clone();
    assert!(terminal_pull_refusal(&refusal), "{refusal}");
    world.book.grant(end);
    world.book.wait_step(end).await;
    world.book.wait_edges(world.id_a, &[true, false, true, false]).await;
    assert_eq!(world.book.held(world.id_a), 0);
    assert_eq!(world.book.ends(world.id_a), 2);
}

#[test]
fn same_session_gate_boundaries_are_deterministic() {
    moq_net::stats::pull_gate_probes();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn same_session_held_refusal_then_explicit_retry_reads_payload() {
    // Overlapping first admits and a begin during release block the session poll,
    // because the callback is synchronous. pull_gate_probes is that barrier.
    // Here one session joins a second name, drops the last guard, and retries.
    let world = world().await;
    let (_pa, _ta, _ba, _ua) = connect_publisher!(&world, &world.who_a, "gate-a", "media");
    let (_pb, mut track_b, _bb, _ub) = connect_publisher!(&world, &world.who_a, "gate-b", "media");
    let reader = moq_tokio::origin::spawn();
    let follow = reader.consume();
    let session = tokio::time::timeout(
        Duration::from_secs(8),
        web_client().with_subscriber(reader).connect(url_for(&world, &world.who_a)).established(),
    )
    .await
    .expect("reader bound")
    .expect("reader");
    let ann_a = tokio::time::timeout(Duration::from_secs(8), follow.follow("gate-a", None).expect("follow").available())
        .await
        .expect("announce")
        .expect("closed")
        .expect("announced");
    let ann_b = tokio::time::timeout(Duration::from_secs(8), follow.follow("gate-b", None).expect("follow").available())
        .await
        .expect("announce")
        .expect("closed")
        .expect("announced");
    let held = ann_a.track("media").expect("a").subscribe(None).await.expect("first admit");
    world.book.wait_edges(world.id_a, &[true]).await;
    assert_eq!(world.book.begins(world.id_a), 1);
    // The session already holds its slot, so another name joins it. It does not begin again.
    let joined = ann_b.track("media").expect("b").subscribe(None).await.expect("joined the held session");
    assert_eq!(world.book.begins(world.id_a), 1, "a second name on a held session does not take another slot");
    assert_eq!(world.book.edges(world.id_a), vec![true]);
    drop(held);
    assert_eq!(world.book.edges(world.id_a), vec![true], "the joined name keeps the slot");
    drop(joined);
    world.book.wait_edges(world.id_a, &[true, false]).await;
    let mut again = ann_b.track("media").expect("b").subscribe(None).await.expect("explicit retry");
    world.book.wait_edges(world.id_a, &[true, false, true]).await;
    assert_eq!(world.book.begins(world.id_a), 2);
    let mut group = track_b.append_group(moq_net::Timestamp::unscaled(0)).expect("group");
    group.write_frame(moq_net::Timestamp::unscaled(0), &[0x91]).expect("frame");
    let mut got = tokio::time::timeout(Duration::from_secs(8), again.recv_group())
        .await
        .expect("group")
        .expect("err")
        .expect("group");
    let frame = tokio::time::timeout(Duration::from_secs(8), got.read_frame())
        .await
        .expect("frame")
        .expect("err")
        .expect("frame");
    assert_eq!(frame.payload.as_ref(), &[0x91]);
    drop(again);
    world.book.wait_edges(world.id_a, &[true, false, true, false]).await;
    let _ = session;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn info_before_refusal_and_unrelated_query_survive() {
    let world = world().await;
    let (_holder_pub, _holder_track, _holder_broadcast, _holder_origin) =
        connect_publisher!(&world, &world.who_a, "info-main", "media");
    let (_side_pub, _side_track, _side_broadcast, _side_origin) =
        connect_publisher!(&world, &world.who_a, "info-side", "media");
    let reader = moq_tokio::origin::spawn();
    let follow = reader.consume();
    let holder = tokio::time::timeout(
        Duration::from_secs(8),
        web_client().with_subscriber(reader).connect(url_for(&world, &world.who_a)).established(),
    )
    .await
    .expect("holder bound")
    .expect("holder");
    let main = tokio::time::timeout(Duration::from_secs(8), follow.follow("info-main", None).expect("follow").available())
        .await
        .expect("announce")
        .expect("closed")
        .expect("announced");
    let side = tokio::time::timeout(Duration::from_secs(8), follow.follow("info-side", None).expect("follow").available())
        .await
        .expect("announce")
        .expect("closed")
        .expect("announced");
    let held = main.track("media").expect("media").subscribe(None).await.expect("holder");
    world.book.wait_edges(world.id_a, &[true]).await;

    let probe_origin = moq_tokio::origin::spawn();
    let probe_follow = probe_origin.consume();
    let probe = tokio::time::timeout(
        Duration::from_secs(8),
        web_client().with_subscriber(probe_origin).connect(url_for(&world, &world.who_a)).established(),
    )
    .await
    .expect("probe bound")
    .expect("probe");
    let probe_main = tokio::time::timeout(Duration::from_secs(8), probe_follow.follow("info-main", None).expect("follow").available())
        .await
        .expect("announce")
        .expect("closed")
        .expect("announced");

    world.book.arm_race();
    let (saw_tx, saw_rx) = tokio::sync::oneshot::channel();
    let attempt = tokio::spawn({
        let track = probe_main.track("media").expect("main");
        async move {
            match track.subscribe(None).await {
                Err(err) => {
                    let text = format!("{err:?}");
                    let _ = saw_tx.send(false);
                    assert!(terminal_pull_refusal(&text), "{text}");
                    text
                }
                Ok(mut subscriber) => {
                    let _ = saw_tx.send(true);
                    let read = tokio::time::timeout(Duration::from_secs(8), subscriber.recv_group()).await;
                    let text = match read {
                        Ok(Err(err)) => format!("{err:?}"),
                        Ok(Ok(_)) => panic!("refused request delivered a group"),
                        Err(_) => panic!("refused request stayed pending past 8s"),
                    };
                    assert!(terminal_pull_refusal(&text), "{text}");
                    text
                }
            }
        }
    });
    let parked = world.book.wait_parked(1).await;
    assert_eq!(parked[0].kind, Kind::Begin);
    // The holder session is idle. Its info query runs while the probe session is inside begin_pull.
    let (info_tx, info_rx) = tokio::sync::oneshot::channel();
    let side_track = side.track("media").expect("side");
    let info_task = tokio::spawn(async move {
        let info = side_track.info().await.expect("side info");
        let _ = info_tx.send(format!("{info:?}"));
    });
    let saw_handle = tokio::time::timeout(Duration::from_secs(20), saw_rx)
        .await
        .expect("client settled subscribe while begin was parked")
        .expect("saw");
    assert!(saw_handle, "TRACK_INFO produced a local handle before the refusal");
    assert_eq!(world.book.begins(world.id_a), 1);
    world.book.grant(parked[0].id);
    world.book.wait_step(parked[0].id).await;
    let side_text = tokio::time::timeout(Duration::from_secs(8), info_rx)
        .await
        .expect("unrelated info")
        .expect("side");
    assert!(!side_text.is_empty());
    let refusal = attempt.await.expect("join");
    assert!(terminal_pull_refusal(&refusal), "{refusal}");
    assert_eq!(world.book.begins(world.id_a), 1);
    assert_eq!(world.book.edges(world.id_a), vec![true]);
    info_task.await.expect("info task");

    let cached = tokio::time::timeout(Duration::from_secs(8), probe_main.track("media").expect("main").info())
        .await
        .expect("cached bound")
        .expect("cached info before the next attempt");
    assert!(!format!("{cached:?}").is_empty());
    let again = tokio::spawn({
        let track = probe_main.track("media").expect("main");
        async move { refused_pull!(track.subscribe(None)) }
    });
    let parked = world.book.wait_parked(1).await;
    assert_eq!(parked[0].kind, Kind::Begin);
    world.book.grant(parked[0].id);
    world.book.wait_step(parked[0].id).await;
    let cached_refusal = again.await.expect("join");
    assert!(terminal_pull_refusal(&cached_refusal), "{cached_refusal}");
    assert_eq!(world.book.begins(world.id_a), 1, "cached info did not admit");
    assert!(tokio::time::timeout(Duration::from_millis(400), probe.closed()).await.is_err(), "probe session stays up");
    assert!(tokio::time::timeout(Duration::from_millis(400), holder.closed()).await.is_err(), "holder session stays up");
    drop(held);
}

struct Racer {
    exposed: Arc<AtomicBool>,
    error: Arc<Mutex<String>>,
    opened: tokio::sync::watch::Receiver<bool>,
    drop_now: tokio::sync::oneshot::Sender<()>,
    handle: tokio::task::JoinHandle<bool>,
}

fn spawn_racer(world: &World, who: &str, name: &str) -> Racer {
    let url = url_for(world, who);
    let exposed = Arc::new(AtomicBool::new(false));
    let error = Arc::new(Mutex::new(String::new()));
    let flag = Arc::clone(&exposed);
    let err = Arc::clone(&error);
    let name = name.to_string();
    let (drop_now, drop_rx) = tokio::sync::oneshot::channel();
    let (opened_tx, opened) = tokio::sync::watch::channel(false);
    let handle = tokio::spawn(async move {
        let reader = moq_tokio::origin::spawn();
        let follow = reader.consume();
        let session = tokio::time::timeout(
            Duration::from_secs(8),
            web_client().with_subscriber(reader).connect(url).established(),
        )
        .await
        .expect("racer bound")
        .expect("racer session");
        let _session = session;
        let announced = tokio::time::timeout(Duration::from_secs(8), follow.follow(&name, None).expect("follow").available())
            .await
            .expect("announce")
            .expect("closed")
            .expect("announced");
        let track = announced.track("media").expect("media");
        match track.subscribe(None).await {
            Ok(mut subscriber) => {
                // A local handle is not admission. Payload or a terminal read decides it.
                flag.store(true, Ordering::SeqCst);
                let _ = opened_tx.send(true);
                tokio::select! {
                    biased;
                    read = subscriber.recv_group() => {
                        match read {
                            Ok(_) => {
                                *err.lock().expect("err") = "payload".into();
                                true
                            }
                            Err(error) => {
                                *err.lock().expect("err") = format!("{error:?}");
                                false
                            }
                        }
                    }
                    _ = drop_rx => {
                        drop(subscriber);
                        true
                    }
                }
            }
            Err(error) => {
                *err.lock().expect("err") = format!("{error:?}");
                false
            }
        }
    });
    Racer { exposed, error, opened, drop_now, handle }
}

/// Fast refusal on the wire. TRACK_INFO is its own stream, so this subscribe can
/// still resolve `Ok` before the reset is polled. That `Ok` is the info-first arm.
/// Refusal-before-info, when both are ready in one poll, is `track_serve_outcome`
/// inside `pull_gate_probes`. Either client shape is terminal and takes no slot.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn fast_refusal_is_terminal_without_a_new_slot() {
    let world = world().await;
    let (_holder_pub, _holder_track, _holder_broadcast, _holder_origin) =
        connect_publisher!(&world, &world.who_a, "fast-main", "media");
    let (holder, holder_ann) = connect_reader!(&world, &world.who_a, "fast-main");
    let held = holder_ann.track("media").expect("media").subscribe(None).await.expect("holder");
    world.book.wait_edges(world.id_a, &[true]).await;
    let begins = world.book.begins(world.id_a);

    let (probe, probe_ann) = connect_reader!(&world, &world.who_a, "fast-main");
    let track = probe_ann.track("media").expect("media");
    let refused = refused_pull!(track.subscribe(None));
    assert!(terminal_pull_refusal(&refused), "{refused}");
    assert_eq!(world.book.begins(world.id_a), begins, "the refusal took no slot");
    assert_eq!(world.book.edges(world.id_a), vec![true]);
    assert!(world.book.denied(world.id_a) >= 1);
    assert!(world.book.waiting().is_empty());
    assert!(tokio::time::timeout(Duration::from_millis(400), probe.closed()).await.is_err());
    assert!(tokio::time::timeout(Duration::from_millis(400), holder.closed()).await.is_err());
    drop(held);
}

struct ResolvingHoldGuard;

impl Drop for ResolvingHoldGuard {
    fn drop(&mut self) {
        moq_net::stats::disarm_resolving_hold();
    }
}

/// `red` restores the old session generation: the held query then fails.
/// Otherwise the same relay Resolving request returns Ok and the session reads a new frame.
async fn relay_query_held_across_refusal(red: bool) -> bool {
    let _guard = ResolvingHoldGuard;
    let world = world().await;
    let (_holder_pub, mut holder_track, _holder_broadcast, _holder_origin) =
        connect_publisher!(&world, &world.who_a, "pend-main", "media");
    let side_origin = moq_tokio::origin::spawn();
    let side_route = side_origin
        .route("pend-side", moq_net::origin::RouteOptions::default())
        .expect("side route");
    side_route.announce().expect("side announce");
    let created = side_route.broadcast().create_track("media", None).expect("create side");
    let side_session = tokio::time::timeout(
        Duration::from_secs(8),
        web_client()
            .with_publisher(&side_origin)
            .connect(url_for(&world, &world.who_a))
            .established(),
    )
    .await
    .expect("side publisher bound")
    .expect("side publisher");

    let (holder, holder_ann) = connect_reader!(&world, &world.who_a, "pend-main");
    let held = holder_ann.track("media").expect("media").subscribe(None).await.expect("holder");
    world.book.wait_edges(world.id_a, &[true]).await;

    let probe_origin = moq_tokio::origin::spawn();
    let probe_follow = probe_origin.consume();
    let probe = tokio::time::timeout(
        Duration::from_secs(8),
        web_client()
            .with_subscriber(probe_origin)
            .connect(url_for(&world, &world.who_a))
            .established(),
    )
    .await
    .expect("probe bound")
    .expect("probe");
    let probe_main = tokio::time::timeout(
        Duration::from_secs(8),
        probe_follow.follow("pend-main", None).expect("follow").available(),
    )
    .await
    .expect("main announce")
    .expect("closed")
    .expect("announced");
    let probe_side = tokio::time::timeout(
        Duration::from_secs(8),
        probe_follow.follow("pend-side", None).expect("follow").available(),
    )
    .await
    .expect("side announce")
    .expect("closed")
    .expect("announced");

    moq_net::stats::arm_resolving_hold("pend-side", red);
    let side_track = probe_side.track("media").expect("side");
    let info = side_track.info();
    let arrived = tokio::task::spawn_blocking(moq_net::stats::wait_resolving_arrived);
    tokio::pin!(arrived);
    let mut info = pin!(info);
    let token = tokio::time::timeout(Duration::from_secs(8), async {
        tokio::select! {
            joined = &mut arrived => joined.expect("arrival join"),
            ready = info.as_mut() => panic!("the relay answered before the hold: {ready:?}"),
        }
    })
    .await
    .expect("arrival bound");
    assert!(
        std::future::poll_fn(|cx| match info.as_mut().poll(cx) {
            Poll::Pending => Poll::Ready(true),
            Poll::Ready(_) => Poll::Ready(false),
        })
        .await,
        "the held relay query has not answered the client"
    );
    let begins = world.book.begins(world.id_a);
    let refused = refused_pull!(probe_main.track("media").expect("main").subscribe(None));
    assert!(terminal_pull_refusal(&refused), "{refused}");
    assert_eq!(moq_net::stats::resolving_refusal_token(), Some(token), "the refusal is the same relay session");
    assert!(moq_net::stats::resolving_still_held(token), "the relay query is still unresolved");
    assert_eq!(world.book.begins(world.id_a), begins);
    moq_net::stats::release_resolving_hold();
    let info = tokio::time::timeout(Duration::from_secs(8), info.as_mut()).await.expect("side info bound");
    let ok = match info {
        Ok(info) => !format!("{info:?}").is_empty(),
        Err(err) => {
            let text = format!("{err:?}");
            assert!(terminal_pull_refusal(&text), "{text}");
            false
        }
    };
    assert!(tokio::time::timeout(Duration::from_millis(400), probe.closed()).await.is_err(), "refusal leaves the session up");
    if ok {
        drop(held);
        world.book.wait_edges(world.id_a, &[true, false]).await;
        let mut again = probe_main.track("media").expect("main").subscribe(None).await.expect("same session retry");
        let mut group = holder_track.append_group(moq_net::Timestamp::unscaled(0)).expect("group");
        group.write_frame(moq_net::Timestamp::unscaled(0), &[0x71]).expect("frame");
        let mut got = tokio::time::timeout(Duration::from_secs(8), again.recv_group())
            .await
            .expect("group")
            .expect("err")
            .expect("group");
        let frame = tokio::time::timeout(Duration::from_secs(8), got.read_frame())
            .await
            .expect("frame")
            .expect("err")
            .expect("frame");
        assert_eq!(frame.payload.as_ref(), &[0x71]);
        drop(again);
    }
    drop(created);
    drop(side_session);
    drop(holder);
    ok
}

/// The unrelated query is a relay Resolving request on the refused session.
/// It has arrived and is held unresolved across the terminal refusal.
/// Restoring the old session generation fails that query. The fixed path returns Ok.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn same_refused_session_pending_info_then_succeeds() {
    assert!(
        !relay_query_held_across_refusal(true).await,
        "old session generation fails the held query"
    );
    assert!(
        relay_query_held_across_refusal(false).await,
        "the held query resolves Ok and the same session reads a new frame"
    );
}

/// Each finished refusal is one denied begin. The gate being O(1) is not this count.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn repeated_terminal_refusals_finish_and_match_denied() {
    let world = world().await;
    let names = ["m0", "m1", "m2", "m3"];
    let publisher = moq_tokio::origin::spawn();
    let route = publisher.route("repeat", moq_net::origin::RouteOptions::default()).expect("route");
    route.announce().expect("announce");
    let mut published = Vec::new();
    for name in names {
        published.push(route.broadcast().create_track(name, None).expect("track"));
    }
    let _publishing = tokio::time::timeout(
        Duration::from_secs(8),
        web_client().with_publisher(&publisher).connect(url_for(&world, &world.who_a)).established(),
    )
    .await
    .expect("publisher bound")
    .expect("publisher");
    let (holder, holder_ann) = connect_reader!(&world, &world.who_a, "repeat");
    let held = holder_ann.track("m0").expect("m0").subscribe(None).await.expect("holder");
    world.book.wait_edges(world.id_a, &[true]).await;
    let begins = world.book.begins(world.id_a);
    let denied_before = world.book.denied(world.id_a);

    let (probe, probe_ann) = connect_reader!(&world, &world.who_a, "repeat");
    let mut tasks = Vec::new();
    for name in names {
        let track = probe_ann.track(name).expect(name);
        tasks.push(tokio::spawn(async move {
            let refused = refused_pull!(track.subscribe(None));
            assert!(terminal_pull_refusal(&refused), "{refused}");
        }));
    }
    for task in tasks {
        task.await.expect("refusal task");
    }
    assert_eq!(
        world.book.denied(world.id_a) - denied_before,
        names.len() as u32,
        "each finished request is one denied begin"
    );
    assert_eq!(world.book.begins(world.id_a), begins, "refusals took no slot");
    assert_eq!(world.book.edges(world.id_a), vec![true]);
    assert!(world.book.waiting().is_empty(), "a finished refusal leaves no parked request");
    assert!(tokio::time::timeout(Duration::from_millis(400), probe.closed()).await.is_err());
    drop(held);
    world.book.wait_edges(world.id_a, &[true, false]).await;
    let mut again = probe_ann.track("m0").expect("m0").subscribe(None).await.expect("retry after release");
    let mut group = published[0].append_group(moq_net::Timestamp::unscaled(0)).expect("group");
    group.write_frame(moq_net::Timestamp::unscaled(0), &[0x71]).expect("frame");
    let mut got = tokio::time::timeout(Duration::from_secs(8), again.recv_group())
        .await
        .expect("group")
        .expect("err")
        .expect("group");
    let frame = tokio::time::timeout(Duration::from_secs(8), got.read_frame())
        .await
        .expect("frame")
        .expect("err")
        .expect("frame");
    assert_eq!(frame.payload.as_ref(), &[0x71]);
    drop(again);
    drop(holder);
}

/// A panicking begin fires the relay-armed session abort once. It does not end the pull.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn panicking_begin_closes_that_session_once() {
    let world = world().await;
    let (publishing, _track, _broadcast, _origin) = connect_publisher!(&world, &world.who_a, "panic-main", "media");
    world.book.arm_panic_begin();
    let (session, announced) = connect_reader!(&world, &world.who_a, "panic-main");
    // TRACK_INFO can still resolve a local subscriber. The panic is before take,
    // and the armed gate closes this session. That subscriber is not a slot.
    match announced.track("media").expect("media").subscribe(None).await {
        Ok(subscriber) => drop(subscriber),
        Err(err) => {
            let text = format!("{err:?}");
            assert!(!text.contains("payload"), "{text}");
        }
    }
    let closed = tokio::time::timeout(Duration::from_secs(8), session.closed())
        .await
        .expect("the armed session closed");
    let closed_text = format!("{closed:?}");
    assert!(closed_text.contains("Cancel"), "{closed_text}");
    assert_eq!(closed_text.matches("Cancel").count(), 1, "{closed_text}");
    match announced.track("media") {
        Ok(track) => {
            let second = tokio::time::timeout(Duration::from_secs(8), track.subscribe(None)).await;
            match second {
                Ok(Ok(_)) => panic!("the closed session admitted another subscribe"),
                Ok(Err(_)) => {}
                Err(_) => panic!("the second subscribe stayed pending on a closed session"),
            }
        }
        Err(err) => {
            let text = format!("{err:?}");
            assert!(text.contains("Unroutable") || text.contains("Cancel"), "{text}");
        }
    }
    assert_eq!(world.book.begins(world.id_a), 0, "the panic happened before take");
    assert_eq!(world.book.ends(world.id_a), 0, "poison does not call end_pull");
    assert!(world.book.edges(world.id_a).is_empty());
    assert!(
        tokio::time::timeout(Duration::from_millis(400), publishing.closed()).await.is_err(),
        "the publisher session stays up"
    );
    let (_next_pub, _next_track, _next_broadcast, _next_origin) =
        connect_publisher!(&world, &world.who_a, "panic-next", "media");
    let (fresh, fresh_ann) = connect_reader!(&world, &world.who_a, "panic-next");
    let admitted = fresh_ann.track("media").expect("media").subscribe(None).await.expect("a new session admits");
    assert_eq!(world.book.begins(world.id_a), 1);
    assert_eq!(world.book.edges(world.id_a), vec![true]);
    drop(admitted);
    drop(fresh);
}
