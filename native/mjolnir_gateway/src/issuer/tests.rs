//! The scheduler and the two sections, on a clock the tests move. The loop,
//! the store and the locks are the real ones; the network is a script.

use std::cell::RefCell;
use std::os::unix::fs::PermissionsExt;
use std::rc::Rc;

use super::*;
use crate::acme::AccountFail;
use crate::cloudflare::ZoneId;
use crate::declare::{Base, Certificates, Yielded};
use crate::requests::Accepted;
use crate::schedule::PLACES;

const SEC: Duration = Duration::from_secs(1);
const MIN: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(3600);

// ── What the issuer did, and when ────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum What {
    /// A choice, with its round. `None` ends the pass.
    Chose(u64, Option<String>),
    /// The turn of a choice began, in this round.
    Began(u64, String),
    /// The authority record was read in a turn.
    Looked(String),
    Attempt(String),
    Zone(String),
    Account,
    Order(String),
    /// The order's answer was in.
    Done(String),
    /// The token file was read, and what for: `turn`, `recheck`, `cleanup`.
    Token(&'static str),
    /// The authority record was read for the report, outside every turn.
    Listed(String),
}

/// How long the disk takes at a step of a start section, the first times.
type Slow = Vec<(&'static str, Duration)>;

#[derive(Clone, Default)]
pub(super) struct Trace(Arc<Mutex<Vec<(At, What)>>>, Arc<Mutex<Slow>>);

impl Trace {
    fn push(&self, at: At, what: What) {
        self.0.lock().unwrap().push((at, what));
    }
    pub(super) fn chose(&self, at: At, round: u64, candidate: Option<&Candidate>) {
        self.push(at, What::Chose(round, candidate.map(|c| c.name.clone())));
    }
    pub(super) fn looked(&self, at: At, name: &str) {
        self.push(at, What::Looked(name.to_owned()));
    }
    pub(super) fn token(&self, at: At, why: &'static str) {
        self.push(at, What::Token(why));
    }
    pub(super) fn listed(&self, at: At, name: &str) {
        self.push(at, What::Listed(name.to_owned()));
    }
    /// The next time a section comes to `step` the disk needs this long. The
    /// section holds the configuration meanwhile, so no event may reload.
    fn slow(&self, step: &'static str, takes: Duration) {
        self.1.lock().unwrap().push((step, takes));
    }
    pub(super) async fn disk(&self, step: &str) {
        let takes = {
            let mut slow = self.1.lock().unwrap();
            let at = slow.iter().position(|(at, _)| *at == step);
            at.map(|at| slow.remove(at).1)
        };
        if let Some(takes) = takes {
            tokio::time::sleep(takes).await;
        }
    }
    pub(super) fn attempted(&self, at: At, name: &str) {
        self.push(at, What::Attempt(name.to_owned()));
    }
    fn all(&self) -> Vec<(At, What)> {
        self.0.lock().unwrap().clone()
    }
    fn times(&self, pick: impl Fn(&What) -> bool) -> Vec<At> {
        self.all()
            .into_iter()
            .filter(|(_, what)| pick(what))
            .map(|(at, _)| at)
            .collect()
    }
    /// Every turn: when, in which round, whose.
    fn turns(&self) -> Vec<(At, u64, String)> {
        self.all()
            .into_iter()
            .filter_map(|(at, what)| match what {
                What::Chose(round, Some(name)) => Some((at, round, name)),
                _ => None,
            })
            .collect()
    }
    fn turns_of(&self, name: &str) -> Vec<(At, u64)> {
        self.turns()
            .into_iter()
            .filter(|(_, _, who)| who == name)
            .map(|(at, round, _)| (at, round))
            .collect()
    }
    fn began_of(&self, name: &str) -> Vec<At> {
        self.times(|what| matches!(what, What::Began(_, who) if who == name))
    }
    fn attempts(&self) -> Vec<(At, String)> {
        self.all()
            .into_iter()
            .filter_map(|(at, what)| match what {
                What::Attempt(name) => Some((at, name)),
                _ => None,
            })
            .collect()
    }
    fn attempts_of(&self, name: &str) -> Vec<At> {
        self.times(|what| *what == What::Attempt(name.to_owned()))
    }
    fn choices(&self) -> Vec<At> {
        self.times(|what| matches!(what, What::Chose(..)))
    }
    /// The rule every run keeps: no name has two turns in one round.
    fn one_turn_per_round(&self) {
        let mut seen = std::collections::HashSet::new();
        for (at, what) in self.all() {
            let What::Began(round, name) = what else {
                continue;
            };
            assert!(
                seen.insert((round, name.clone())),
                "{name} had a second turn in round {round}, at {at:?}"
            );
        }
    }
}

/// Every state the issuer published, once a test asks for it, and where the
/// turns lie between them. An answer of the socket is made from one of these.
#[derive(Default)]
pub(super) struct History(Mutex<Option<Vec<Past>>>);

#[derive(Clone)]
enum Past {
    State(Arc<State>),
    /// The state before this one is the first of a turn of this name.
    Began(String),
    Ended,
}

impl History {
    fn push(&self, past: Past) {
        if let Some(all) = self.0.lock().unwrap().as_mut() {
            all.push(past);
        }
    }
    pub(super) fn published(&self, state: &Arc<State>) {
        self.push(Past::State(Arc::clone(state)));
    }
    pub(super) fn ended(&self) {
        self.push(Past::Ended);
    }
}

impl<N: Network> Worker<'_, N> {
    pub(super) fn began(&self, name: &str) {
        let (at, round) = (self.memory.clock.at(), self.memory.sched.round());
        let what = What::Began(round, name.to_owned());
        self.memory.trace.push(at, what);
        self.shared.history.push(Past::Began(name.to_owned()));
    }
}

// ── The scripted network ─────────────────────────────────────────────────────

#[derive(Clone, Copy)]
enum Out {
    /// Ninety days.
    Good,
    /// Dates relative to the moment of issue.
    Life(Duration, Duration),
    Fail(FailKind, Option<Duration>),
    /// Whatever this makes for the name.
    Made(fn(&str, SystemTime) -> Vec<u8>),
    Panic,
}

/// How long it takes and what comes of it.
type Step = (Duration, Out);

#[derive(Clone, Copy)]
enum Look {
    Seen,
    NotVisible,
    Error,
    Panic,
}

/// `None` opens the account.
type Opening = (Duration, Option<(FailKind, bool, Option<Duration>)>);

type Script<T> = RefCell<Box<dyn Fn(&str, usize) -> T>>;

struct Net {
    trace: Trace,
    clock: Clock,
    counts: RefCell<HashMap<(u8, String), usize>>,
    order: Script<Step>,
    zone: Script<(Duration, Look)>,
    account: Script<Opening>,
    /// The `Retry-After` of the first answers to an order of a name, or to
    /// the registration (""). They arrive before anything takes time.
    hints: Script<Vec<Duration>>,
    /// So long into an order its headers arrive, with the hints.
    headers_after: std::cell::Cell<Duration>,
}

impl Net {
    /// How often this was asked before, and one more.
    fn nth(&self, what: u8, name: &str) -> usize {
        let mut counts = self.counts.borrow_mut();
        let count = counts.entry((what, name.to_owned())).or_default();
        *count += 1;
        *count - 1
    }
}

fn made(name: &str, not_before: SystemTime, not_after: SystemTime) -> Vec<u8> {
    let mut params = rcgen::CertificateParams::new(vec![name.to_owned()]).unwrap();
    params.not_before = not_before.into();
    params.not_after = not_after.into();
    // One key for all: making thousands is most of a run's time.
    static KEY: std::sync::OnceLock<rcgen::KeyPair> = std::sync::OnceLock::new();
    let key = KEY.get_or_init(|| rcgen::KeyPair::generate().unwrap());
    let cert = params.self_signed(key).unwrap();
    format!("{}{}", key.serialize_pem(), cert.pem()).into_bytes()
}

impl Network for Net {
    type Session = Heard;

    async fn find_zone(
        &self,
        _: &Snapshot,
        _: &str,
        name: &str,
    ) -> Result<ZoneId, CloudflareError> {
        self.trace
            .push(self.clock.at(), What::Zone(name.to_owned()));
        let nth = self.nth(0, name);
        let (takes, look) = (self.zone.borrow())(name, nth);
        tokio::time::sleep(takes).await;
        match look {
            Look::Seen => Ok(ZoneId("z".into())),
            Look::NotVisible => Err(CloudflareError::NoMatchingZone(name.into())),
            Look::Error => Err(CloudflareError::Api {
                status: 500,
                errors: vec!["script".into()],
            }),
            Look::Panic => panic!("the zone lookup"),
        }
    }

    async fn open_account(&self, _: &Snapshot, heard: &Heard) -> Result<Heard, AccountFail> {
        self.trace.push(self.clock.at(), What::Account);
        let nth = self.nth(1, "");
        let (takes, fail) = (self.account.borrow())("", nth);
        (self.hints.borrow())("", nth)
            .into_iter()
            .for_each(|hint| heard.note(hint));
        tokio::time::sleep(takes).await;
        match fail {
            None => Ok(heard.clone()),
            Some((kind, reached_ca, retry_after)) => Err(AccountFail {
                message: "script".into(),
                kind,
                retry_after,
                reached_ca,
            }),
        }
    }

    fn flush(&self, _: &mut Heard) {}

    async fn obtain(
        &self,
        _: &Snapshot,
        heard: &Heard,
        name: &str,
        _: Option<&Dns>,
        deadline: Instant,
        _: &mut Option<TxtId>,
    ) -> Result<Vec<u8>, OrderFail> {
        self.trace
            .push(self.clock.at(), What::Order(name.to_owned()));
        let nth = self.nth(2, name);
        let (takes, out) = (self.order.borrow())(name, nth);
        let headers = self.headers_after.get();
        tokio::time::sleep(headers).await;
        let takes = takes.saturating_sub(headers);
        (self.hints.borrow())(name, nth)
            .into_iter()
            .for_each(|hint| heard.note(hint));
        let fail = |kind, retry_after| {
            Err(OrderFail {
                message: "script".into(),
                kind,
                retry_after,
            })
        };
        let late = tokio::time::timeout_at(deadline, tokio::time::sleep(takes))
            .await
            .is_err();
        self.trace
            .push(self.clock.at(), What::Done(name.to_owned()));
        if late {
            return fail(FailKind::Timeout, None);
        }
        let now = self.clock.wall();
        match out {
            Out::Good => Ok(made(name, now - HOUR, now + 90 * 24 * HOUR)),
            Out::Life(before, after) => Ok(made(name, now - before, now + after)),
            Out::Fail(kind, retry_after) => fail(kind, retry_after),
            Out::Made(make) => Ok(make(name, now)),
            Out::Panic => panic!("the order"),
        }
    }

    async fn delete_txt(&self, _: &Snapshot, _: &str, _: &str, _: &TxtId, _: Instant) {}
}

// ── One issuer in a temporary store ──────────────────────────────────────────

/// What the configuration says. Every `base` name is HTTP-01 under one apex,
/// every `dns` name is pinned.
#[derive(Clone, Default)]
struct Cfg {
    dns: Vec<String>,
    base: Vec<String>,
    requests: Vec<String>,
    /// Which write of the requests file it is. The digest names it.
    write: u64,
    /// The apex says `dns-01` in place of `http-01`.
    dns_apex: bool,
    /// There is no pin, so what the apex says about DNS-01 counts.
    no_pin: bool,
    email: String,
    directory_url: String,
    off: bool,
}

fn names(of: &[&str]) -> Vec<String> {
    of.iter().map(|name| (*name).to_owned()).collect()
}

/// `prefix1.shop.example` and on.
fn many(prefix: &str, count: usize) -> Vec<String> {
    (1..=count)
        .map(|i| format!("{prefix}{i}.shop.example"))
        .collect()
}

struct Rig {
    dir: tempfile::TempDir,
    cfg: RefCell<Cfg>,
    handle: Handle,
    shared: Arc<Shared>,
    net: Net,
    trace: Trace,
    wall: SystemTime,
    clock: Clock,
    budget: Duration,
    /// Kept from run to run: a process that goes on.
    memory: RefCell<Option<Memory<Heard>>>,
}

type Event = (Duration, Box<dyn FnOnce(&Rig)>);

fn event(at: Duration, act: impl FnOnce(&Rig) + 'static) -> Event {
    (at, Box::new(act))
}

fn snapshot_of(root: &Path, cfg: &Cfg, budget: Duration) -> Snapshot {
    let yielded: Vec<Yielded> = cfg
        .base
        .iter()
        .map(|name| Yielded {
            name: name.clone(),
            apex: "op.example".into(),
        })
        .collect();
    let base = Base::new(
        (!cfg.no_pin).then_some(cfg.dns.as_slice()),
        &[],
        &yielded,
        &[(
            "op.example".into(),
            if cfg.dns_apex {
                Certificates::Dns01
            } else {
                Certificates::Http01
            },
        )],
    );
    Snapshot {
        enabled: !cfg.off,
        directory: root.join("acme"),
        email: format!("a{}@example.com", cfg.email),
        directory_url: format!("http://ca/{}", cfg.directory_url),
        token_file: Some(root.join("token")),
        declared: Declared::shared(&base, &cfg.requests),
        requests: Arc::new(InForce::File(Accepted {
            sha256: digest_of(cfg.write),
            names: cfg.requests.clone(),
            skipped: 0,
            over_limit: 0,
        })),
        renew_before: 30 * 24 * HOUR,
        cloudflare_base: "http://cf".into(),
        attempt_budget: budget,
        propagation: Duration::ZERO,
        http_timeout: 30 * SEC,
        poll_every: SEC,
        pass_interval: TICK,
        account_retry: ACCOUNT_RETRY,
        local_retry: LOCAL_RETRY,
    }
}

fn digest_of(write: u64) -> String {
    format!("{write:064x}")
}

/// A turn that uses up its five minutes. The last ten seconds of a budget are
/// kept for the TXT record, so the scripted budget has them on top.
const FULL: Duration = MIN.saturating_mul(5);

impl Rig {
    fn new(cfg: Cfg) -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("acme/names")).unwrap();
        std::fs::write(dir.path().join("token"), "tok").unwrap();
        // A whole second, so that Unix seconds are exact.
        let wall = store::from_unix(store::unix_secs(SystemTime::now())).unwrap();
        Self::over(dir, cfg, wall)
    }

    fn over(dir: tempfile::TempDir, cfg: Cfg, wall: SystemTime) -> Self {
        let trace = Trace::default();
        let budget = FULL + 10 * SEC;
        let (handle, parked) = prepare(
            snapshot_of(dir.path(), &cfg, budget),
            LastRead::Accepted,
            Default::default(),
        );
        let clock = Clock {
            origin: Instant::now(),
            wall: Some(wall),
        };
        Self {
            dir,
            cfg: RefCell::new(cfg),
            shared: parked.shared,
            handle,
            net: Net {
                trace: trace.clone(),
                clock: clock.clone(),
                counts: Default::default(),
                order: RefCell::new(Box::new(|_, _| (Duration::ZERO, Out::Good))),
                zone: RefCell::new(Box::new(|_, _| (Duration::ZERO, Look::Seen))),
                account: RefCell::new(Box::new(|_, _| (Duration::ZERO, None))),
                hints: RefCell::new(Box::new(|_, _| Vec::new())),
                headers_after: Default::default(),
            },
            trace,
            wall,
            clock,
            budget,
            memory: RefCell::new(Some(Memory::new(Some(wall)))),
        }
    }

    /// A new process on the same store.
    fn restarted(self) -> Self {
        let now = self.clock.wall();
        let cfg = self.cfg.borrow().clone();
        let budget = self.budget;
        let mut next = Self::over(self.dir, cfg, now);
        next.budget = budget;
        next
    }

    fn acme(&self) -> PathBuf {
        self.dir.path().join("acme")
    }

    fn orders(self, script: impl Fn(&str, usize) -> Step + 'static) -> Self {
        *self.net.order.borrow_mut() = Box::new(script);
        self
    }
    fn zones(self, script: impl Fn(&str, usize) -> (Duration, Look) + 'static) -> Self {
        *self.net.zone.borrow_mut() = Box::new(script);
        self
    }
    fn accounts(self, script: impl Fn(usize) -> Opening + 'static) -> Self {
        *self.net.account.borrow_mut() = Box::new(move |_, nth| script(nth));
        self
    }

    fn hints(self, script: impl Fn(&str, usize) -> Vec<Duration> + 'static) -> Self {
        *self.net.hints.borrow_mut() = Box::new(script);
        self
    }

    /// The budget the daemon has, with the ten seconds inside it.
    fn with_the_daemons_budget(mut self) -> Self {
        self.budget = ATTEMPT_BUDGET;
        self.reload(|_| {});
        self
    }

    /// Put a certificate in the live catalog, as a load of its file did.
    fn serve(&self, name: &str, pem: &[u8]) {
        let mut catalog = Catalog::clone(&self.shared.served.load());
        let material = catalog::material_from_pem(pem, None).unwrap();
        catalog.stored.insert(name.to_owned(), material);
        self.shared.served.store(Arc::new(catalog));
    }

    /// Hand over a changed configuration, as the last step of a reload.
    fn reload(&self, change: impl FnOnce(&mut Cfg)) {
        change(&mut self.cfg.borrow_mut());
        self.handle.publish(snapshot_of(
            self.dir.path(),
            &self.cfg.borrow(),
            self.budget,
        ));
    }

    /// Put a certificate in the store. It enters its renewal lead `due` after
    /// the start: at 30 days before its end.
    fn seed(&self, name: &str, due: Duration) {
        self.seed_dates(name, 60 * 24 * HOUR, due + 30 * 24 * HOUR);
    }

    fn seed_dates(&self, name: &str, before: Duration, after: Duration) {
        let path = store::bundle_path(&self.acme(), name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, made(name, self.wall - before, self.wall + after)).unwrap();
    }

    fn own(&self, name: &str, word: &str) {
        let path = store::authority_path(&self.acme(), name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, format!("{word}\n")).unwrap();
    }

    fn own_all(&self, names: &[String], word: &str) {
        for name in names {
            self.own(name, word);
        }
    }

    fn wait_of(&self, name: &str) -> Option<Duration> {
        match store::read_attempt(&self.acme(), name) {
            AttemptRead::Present(record) => Some(
                store::from_unix(record.next_permitted_unix)
                    .unwrap()
                    .duration_since(self.wall)
                    .unwrap_or_default(),
            ),
            _ => None,
        }
    }

    fn state(&self) -> Arc<State> {
        self.shared.state.load_full()
    }

    fn name_state(&self, name: &str) -> NameState {
        self.state().names[name].clone()
    }

    /// Keep every state from here on.
    fn watched(self) -> Self {
        let first = Past::State(self.state());
        *self.shared.history.0.lock().unwrap() = Some(vec![first]);
        self
    }

    /// The whole answer of the socket for this state.
    fn answer(&self, state: Arc<State>) -> serde_json::Value {
        let view = crate::certificates::View {
            catalog: Arc::clone(&self.shared.served),
            issuer: Arc::new(ArcSwap::new(state)),
            tls: true,
            quic: false,
            store: self.acme(),
        };
        let line =
            crate::certificates::answer(&view, "i", None, self.clock.wall(), 1 << 20).unwrap();
        serde_json::from_slice(&line).unwrap()
    }

    /// The name's entry in an answer, in words: who declares it, the method
    /// and the state. `-` when it has none.
    fn entry_in(&self, state: Arc<State>, name: &str) -> String {
        let answer = self.answer(state);
        let rows = answer["wanted"].as_array().unwrap();
        let mut rows = rows.iter().filter(|row| row["name"] == name);
        let Some(row) = rows.next() else {
            return "-".into();
        };
        assert!(rows.next().is_none(), "{name} has two entries");
        ["declared_by", "issuer", "state"]
            .map(|key| row[key].as_str().unwrap_or("null"))
            .join(" ")
    }

    fn entry(&self, name: &str) -> String {
        self.entry_in(self.state(), name)
    }

    /// What the answers said of the name over the whole run, each once in a
    /// row. On the way every state is held against the two properties that
    /// `base_held` rests on (D4, task G14): a turn begins only where the
    /// answer before it declared the name with an issuer, and from its begin
    /// to its end no answer is without it, or gives it another origin.
    fn story(&self, name: &str) -> Vec<String> {
        let history = self.shared.history.0.lock().unwrap().clone();
        let mut entries: Vec<String> = Vec::new();
        let mut turn: Option<bool> = None;
        let by_request = |entry: &str| entry.starts_with("request ");
        for past in history.expect("this rig is watched") {
            match past {
                Past::State(state) => {
                    let entry = self.entry_in(state, name);
                    if let Some(origin) = turn {
                        assert!(entry.ends_with(" running"), "in a turn: {entry}");
                        assert_eq!(by_request(&entry), origin, "in a turn: {entry}");
                    }
                    entries.push(entry);
                }
                Past::Began(who) => {
                    assert_eq!(who, name);
                    let [.., before, first] = entries.as_slice() else {
                        panic!("a turn before any answer")
                    };
                    assert!(first.ends_with(" running"), "a turn began: {first}");
                    assert!(
                        before.contains(" http-01 ") || before.contains(" dns-01 "),
                        "a turn began after an answer that said: {before}"
                    );
                    turn = Some(by_request(first));
                }
                Past::Ended => turn = None,
            }
        }
        entries.dedup();
        entries
    }

    /// The name was not ordered and nothing says that it was.
    fn untouched(&self, name: &str) {
        assert!(self.trace.began_of(name).is_empty());
        assert!(self.trace.attempts_of(name).is_empty());
        let network = |what: &What| matches!(what, What::Account | What::Zone(_) | What::Order(_));
        assert!(self.trace.times(network).is_empty());
        assert_eq!(self.state().attempt_seq, 0);
        let record = store::read_attempt(&self.acme(), name);
        assert!(matches!(record, AttemptRead::Absent), "{record:?}");
    }

    fn unix(&self, at: Duration) -> u64 {
        store::unix_secs(self.wall + at)
    }

    /// Run the issuer until `end`, with these events on the way.
    async fn run(&self, end: Duration, events: Vec<Event>) {
        let mut memory = self.memory.take().expect("one run at a time");
        self.run_with(&mut memory, end, events).await;
        self.memory.replace(Some(memory));
    }

    async fn run_with(&self, memory: &mut Memory<Heard>, end: Duration, events: Vec<Event>) {
        memory.clock = self.clock.clone();
        memory.trace = self.trace.clone();
        let (stored, _keep) = mpsc::unbounded_channel();
        let mut wake = self.handle.wake.subscribe();
        let script = async {
            for (at, act) in events {
                tokio::time::sleep_until(self.clock.origin + at).await;
                act(self);
            }
            tokio::time::sleep_until(self.clock.origin + end).await;
        };
        tokio::select! {
            biased;
            _ = script => {}
            _ = run(&self.shared, &mut wake, &stored, &self.net, memory) => {}
        }
        self.trace.one_turn_per_round();
    }
}

fn whose(turns: &[(At, String)]) -> Vec<&str> {
    turns.iter().map(|(_, name)| name.as_str()).collect()
}

/// `at` is in the minute that begins with `from`.
fn within_a_minute(at: At, from: Duration) {
    assert!(at >= from && at <= from + MIN, "{at:?}, wanted {from:?}");
}

fn rig_is_root() -> bool {
    // SAFETY: no arguments, no failure.
    unsafe { libc::geteuid() == 0 }
}

/// Holds the store lock from another open file, as another process would.
fn lock_until(rig: &Rig, held: &Rc<RefCell<Option<StoreLock>>>) {
    *held.borrow_mut() = Some(StoreLock::try_take(&rig.acme()).unwrap().unwrap());
}

// ── The arithmetic of waits ──────────────────────────────────────────────────

const DAY: Duration = Duration::from_secs(24 * 3600);

#[test]
fn defaults_match_the_design() {
    assert_eq!(ATTEMPT_BUDGET, Duration::from_secs(300));
    assert_eq!(PROPAGATION, Duration::from_secs(60));
    assert_eq!(BACKOFF_MIN, Duration::from_secs(3600));
    assert_eq!(BACKOFF_MAX, Duration::from_secs(86400));
}

#[test]
fn a_short_lifetime_caps_the_renewal_lead() {
    let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    let end = start + 15 * DAY;
    assert_eq!(capped_lead(start, end, 30 * DAY), 5 * DAY);
    assert!(!is_due(Some((start, end)), 30 * DAY, start));
    assert!(is_due(Some((start, end)), 30 * DAY, start + 10 * DAY));
    assert!(is_due(Some((start, end)), 30 * DAY, end + DAY));
    assert!(is_due(None, 30 * DAY, start));
}

#[test]
fn backoff_doubles_to_a_day_and_a_longer_retry_after_wins() {
    let record = |backoff_secs| AttemptRecord {
        next_permitted_unix: 0,
        backoff_secs,
    };
    assert_eq!(next_backoff(None, None), BACKOFF_MIN);
    assert_eq!(next_backoff(Some(&record(3600)), None), 2 * BACKOFF_MIN);
    assert_eq!(next_backoff(Some(&record(80_000)), None), BACKOFF_MAX);
    assert_eq!(next_backoff(Some(&record(u64::MAX)), None), BACKOFF_MAX);
    assert_eq!(next_backoff(Some(&record(0)), None), BACKOFF_MIN);
    assert_eq!(
        next_backoff(None, Some(Duration::from_secs(5))),
        BACKOFF_MIN
    );
    assert_eq!(next_backoff(Some(&record(3600)), Some(2 * DAY)), 2 * DAY);
}

#[test]
fn a_wait_too_long_for_the_clock_becomes_a_day() {
    let forever = Duration::from_secs(u64::MAX);
    let now = Instant::now();
    assert_eq!(wait_end(now, forever), now + BACKOFF_MAX);
    assert_eq!(wait_end(now, 2 * DAY), now + 2 * DAY);
    let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    let record = attempt_record(start, forever);
    assert_eq!(record.backoff_secs, BACKOFF_MAX.as_secs());
    assert_eq!(record.next_permitted_unix, 1_000_000 + 86_400);
    let record = attempt_record(start, 2 * DAY);
    assert_eq!(record.backoff_secs, 2 * 86_400);
    assert_eq!(record.next_permitted_unix, 1_000_000 + 2 * 86_400);
}

#[test]
fn account_hold_is_an_hour_once_the_ca_may_have_been_asked() {
    let before_ca = Duration::from_secs(300);
    assert_eq!(account_hold(true, None, before_ca), BACKOFF_MIN);
    assert_eq!(
        account_hold(true, Some(Duration::from_secs(60)), before_ca),
        BACKOFF_MIN
    );
    assert_eq!(account_hold(true, Some(2 * DAY), before_ca), 2 * DAY);
    // The CA never saw a registration: the short wait, or what it asked for.
    assert_eq!(account_hold(false, None, before_ca), before_ca);
    assert_eq!(account_hold(false, Some(DAY), before_ca), DAY);
}

// ── The order of work ────────────────────────────────────────────────────────

/// Unbounded in what a run may take; the certificates are made with real keys.
macro_rules! clock_test {
    ($(#[$doc:meta])* $name:ident, $body:block) => {
        $(#[$doc])*
        #[tokio::test(start_paused = true)]
        async fn $name() $body
    };
}

fn cfg(base: &[String], requests: &[String]) -> Cfg {
    Cfg {
        base: base.to_vec(),
        requests: requests.to_vec(),
        ..Cfg::default()
    }
}

clock_test!(tg20_base_names_then_renewals_then_ten_first_certificates, {
    let firsts = many("n", 12);
    let mut requests = firsts.clone();
    requests.extend(names(&["r1.shop.example", "r2.shop.example"]));
    let rig = Rig::new(cfg(&names(&["b1.op.example", "b2.op.example"]), &requests));
    // The one that expires first is second in the list.
    let day = 24 * HOUR;
    for (name, left) in [
        ("b1.op.example", 9 * day),
        ("b2.op.example", 3 * day),
        ("r1.shop.example", 8 * day),
        ("r2.shop.example", day),
    ] {
        rig.seed_dates(name, 80 * day, left);
    }
    rig.own("b1.op.example", "http-01");
    rig.own("b2.op.example", "http-01");
    rig.own_all(&requests[12..], "request");
    rig.run(MIN, vec![]).await;
    let attempts = rig.trace.attempts();
    let mut want = vec![
        "b2.op.example",
        "b1.op.example",
        "r2.shop.example",
        "r1.shop.example",
    ];
    want.extend(firsts[..10].iter().map(String::as_str));
    assert_eq!(whose(&attempts), want);
    for (at, name) in &firsts
        .iter()
        .map(|n| rig.name_state(n).state)
        .enumerate()
        .collect::<Vec<_>>()
    {
        assert_eq!(
            *name,
            if *at < 10 { "ok" } else { "deferred" },
            "n{}",
            at + 1
        );
    }
    assert_eq!(rig.state().places.len(), 10);
});

clock_test!(
    tg21_the_cursor_goes_round_the_file_and_a_refused_name_comes_round_again,
    {
        let all = many("n", 25);
        let rig = Rig::new(cfg(&[], &all)).orders(|name, nth| {
            let refused = name.starts_with("n2.") && nth == 0;
            let out = if refused {
                Out::Fail(FailKind::Validation, None)
            } else {
                Out::Good
            };
            (Duration::ZERO, out)
        });
        rig.run(3 * HOUR, vec![]).await;
        let attempts = rig.trace.attempts();
        let mut want: Vec<&str> = all.iter().map(String::as_str).collect();
        want.push("n2.shop.example");
        assert_eq!(whose(&attempts), want);
        for (index, (at, name)) in attempts.iter().enumerate() {
            let from = match index {
                0..=9 => Duration::ZERO,
                10..=19 => HOUR,
                _ => 2 * HOUR,
            };
            assert!(*at >= from && *at <= from + MIN, "{name} at {at:?}");
        }
    }
);

clock_test!(tg22_a_restart_frees_the_places_and_keeps_the_waits, {
    let all = many("n", 15);
    let refuse = |_: &str, _| (Duration::ZERO, Out::Fail(FailKind::Validation, None));
    let rig = Rig::new(cfg(&[], &all)).orders(refuse);
    rig.run(10 * MIN, vec![]).await;
    assert_eq!(
        whose(&rig.trace.attempts()),
        all[..10].iter().collect::<Vec<_>>()
    );
    let rig = rig.restarted().orders(refuse);
    // The waits run from minute zero, ten minutes before this start.
    rig.run(49 * MIN, vec![]).await;
    assert_eq!(
        whose(&rig.trace.attempts()),
        all[10..].iter().collect::<Vec<_>>()
    );
    assert!(rig.trace.attempts().iter().all(|(at, _)| *at < MIN));
    rig.run(52 * MIN, vec![]).await;
    assert!(rig
        .trace
        .attempts_of(&all[0])
        .iter()
        .all(|at| *at >= 50 * MIN));
});

clock_test!(
    tg23_an_attempt_that_never_ends_is_cut_at_five_minutes_and_used_one_place,
    {
        let all = many("n", 11);
        let rig = Rig::new(cfg(&[], &all)).orders(|name, _| {
            let takes = if name.starts_with("n1.") {
                100 * HOUR
            } else {
                SEC
            };
            (takes, Out::Good)
        });
        rig.run(30 * MIN, vec![]).await;
        let attempts = rig.trace.attempts();
        assert_eq!(attempts.len(), 10);
        assert_eq!(attempts[0].0, Duration::ZERO);
        assert_eq!(
            attempts[1].0, FULL,
            "the next attempt starts as the first ends"
        );
        assert_eq!(attempts[2].0, FULL + SEC, "and so on, with nothing between");
        let state = rig.state();
        assert_eq!(
            state.places.len(),
            10,
            "the one that never ended has a place"
        );
        let last = rig.name_state(&all[0]).last_attempt.unwrap();
        assert_eq!((last.state, last.kind), ("failed", Some(FailKind::Timeout)));
        assert_eq!(rig.name_state(&all[10]).state, "deferred");
        rig.run(HOUR + MIN, vec![]).await;
        within_a_minute(rig.trace.attempts_of(&all[10])[0], HOUR);
    }
);

clock_test!(tg24_a_deferred_name_starts_when_its_place_is_free, {
    let all = many("n", 12);
    let rig = Rig::new(cfg(&[], &all)).orders(|_, _| (3 * MIN, Out::Good));
    rig.run(70 * MIN, vec![]).await;
    within_a_minute(rig.trace.attempts_of(&all[10])[0], HOUR);
    within_a_minute(rig.trace.attempts_of(&all[11])[0], HOUR + 3 * MIN);
});

clock_test!(
    tg25_a_renewal_that_becomes_due_is_next_and_wakes_an_idle_issuer,
    {
        let mut requests = many("n", 3);
        requests.extend(names(&["r1.shop.example", "r2.shop.example"]));
        let rig = Rig::new(cfg(&[], &requests)).orders(|name, nth| match name {
            "r2.shop.example" if nth == 0 => (Duration::ZERO, Out::Fail(FailKind::CaError, None)),
            _ => (4 * MIN, Out::Good),
        });
        rig.own_all(&requests[3..], "request");
        rig.seed("r1.shop.example", 2 * MIN);
        rig.seed("r2.shop.example", 5 * HOUR);
        rig.run(8 * HOUR, vec![]).await;
        let attempts = rig.trace.attempts();
        assert_eq!(
            whose(&attempts),
            [
                "n1.shop.example",
                "r1.shop.example",
                "n2.shop.example",
                "n3.shop.example",
                "r2.shop.example",
                "r2.shop.example",
            ]
        );
        within_a_minute(attempts[4].0, 5 * HOUR);
        within_a_minute(attempts[5].0, 6 * HOUR);
    }
);

clock_test!(tg26_an_account_failure_is_no_names_failure, {
    let all = many("n", 3);
    let rig = Rig::new(cfg(&[], &all)).accounts(|nth| {
        let fail = (nth == 0).then_some((FailKind::RateLimited, true, None));
        (Duration::ZERO, fail)
    });
    rig.run(30 * MIN, vec![]).await;
    assert_eq!(rig.trace.attempts(), []);
    let state = rig.state();
    assert_eq!(state.account, Some((rig.unix(HOUR), FailKind::RateLimited)));
    assert_eq!(state.places.len(), 0);
    for name in &all {
        assert_eq!(rig.wait_of(name), None, "no attempt record");
        assert!(!store::name_dir(&rig.acme(), name).exists());
        assert_eq!(rig.name_state(name).last_attempt, None);
    }
});

clock_test!(
    tg26_names_are_tried_when_the_account_wait_ends_and_one_refused_order_is_its_own,
    {
        let all = many("n", 3);
        let rig = Rig::new(cfg(&[], &all))
            .accounts(|nth| {
                let fail = (nth == 0).then_some((FailKind::RateLimited, true, None));
                (Duration::ZERO, fail)
            })
            .orders(|name, _| {
                let out = if name.starts_with("n2.") {
                    Out::Fail(FailKind::RejectedName, None)
                } else {
                    Out::Good
                };
                (Duration::ZERO, out)
            });
        rig.run(HOUR + 2 * MIN, vec![]).await;
        let attempts = rig.trace.attempts();
        assert_eq!(whose(&attempts), all.iter().collect::<Vec<_>>());
        for (at, _) in &attempts {
            within_a_minute(*at, HOUR);
        }
        assert_eq!(rig.state().account, None);
        assert_eq!(rig.name_state(&all[1]).state, "waiting");
        let last = rig.name_state(&all[1]).last_attempt.unwrap();
        assert_eq!(
            (last.seq, last.kind),
            (Some(2), Some(FailKind::RejectedName))
        );
        assert_eq!(rig.name_state(&all[0]).state, "ok");
        assert_eq!(rig.name_state(&all[2]).state, "ok");
    }
);

clock_test!(
    tg51_a_wait_that_ends_during_a_pass_does_not_jump_the_queue,
    {
        let all = many("r", 16);
        let rig = Rig::new(cfg(&[], &all)).orders(|name, nth| {
            let refused = name.starts_with("r1.") && nth == 0;
            let out = if refused {
                Out::Fail(FailKind::Validation, None)
            } else {
                Out::Good
            };
            (5 * MIN, out)
        });
        rig.own_all(&all, "request");
        for (at, name) in all.iter().enumerate() {
            // r1 expires first, and so on.
            rig.seed_dates(name, 80 * 24 * HOUR, HOUR * (100 + at as u32));
        }
        rig.run(3 * HOUR, vec![]).await;
        let turns = rig.trace.turns();
        let mut want: Vec<(At, u64, String)> = all
            .iter()
            .enumerate()
            .map(|(at, name)| (FULL * at as u32, 1, name.clone()))
            .collect();
        want.push((FULL * 16, 2, all[0].clone()));
        assert_eq!(turns, want, "one after another, with no sleep between");
    }
);

clock_test!(tg52_an_account_wait_does_not_spin, {
    let all = many("r", 3);
    let rig = Rig::new(cfg(&[], &all))
        .accounts(|nth| {
            let fail = (nth == 0).then_some((FailKind::CaError, true, None));
            (Duration::ZERO, fail)
        })
        .orders(|_, _| (5 * MIN, Out::Good));
    rig.own_all(&all, "request");
    for (at, name) in all.iter().enumerate() {
        rig.seed_dates(name, 80 * 24 * HOUR, HOUR * (100 + at as u32));
        // A wait of its own that is over.
        store::write_attempt(
            &rig.acme(),
            name,
            &attempt_record(rig.wall - 3 * HOUR, HOUR),
        )
        .unwrap();
    }
    rig.run(2 * HOUR, vec![]).await;
    let early: Vec<At> = rig
        .trace
        .choices()
        .into_iter()
        .filter(|at| *at > Duration::ZERO && *at < HOUR)
        .collect();
    assert!(early.len() <= 1, "choices during the wait: {early:?}");
    let attempts = rig.trace.attempts();
    assert_eq!(whose(&attempts), all.iter().collect::<Vec<_>>());
    within_a_minute(attempts[0].0, HOUR);
    assert_eq!(attempts[1].0, attempts[0].0 + FULL);
    assert_eq!(attempts[2].0, attempts[0].0 + 2 * FULL);
});

clock_test!(tg53_a_name_alone_has_its_turn_when_its_wait_ends, {
    let rig = Rig::new(cfg(&names(&["a.op.example"]), &[])).orders(|_, nth| {
        let out = if nth == 0 {
            Out::Fail(FailKind::CaError, None)
        } else {
            Out::Good
        };
        (MIN, out)
    });
    rig.run(3 * HOUR, vec![]).await;
    let attempts = rig.trace.attempts();
    assert_eq!(attempts.len(), 2);
    within_a_minute(attempts[1].0, HOUR);
});

clock_test!(tg53_a_name_waits_for_those_that_had_no_turn_in_the_round, {
    // F fails at minute zero. At minute 58 the first of six others becomes
    // due and starts a round; its wait ends while that one is worked on.
    let f = "f.op.example";
    let others = many("r", 6);
    let rig = Rig::new(cfg(&names(&[f]), &others)).orders(|name, nth| {
        let out = if name.starts_with("f.") && nth == 0 {
            Out::Fail(FailKind::CaError, None)
        } else {
            Out::Good
        };
        (5 * MIN, out)
    });
    rig.own_all(&others, "request");
    for name in &others {
        rig.seed(name, 58 * MIN);
    }
    rig.run(3 * HOUR, vec![]).await;
    let turns = rig.trace.turns();
    let round = turns[1].1;
    let first = turns[1].0;
    within_a_minute(first, 58 * MIN);
    // F is a base name, so it is the next choice once it is runnable: it had
    // no turn in this round.
    assert_eq!(rig.trace.turns_of(f)[1], (first + FULL, round));
    assert_eq!(turns.len(), 8);

    // Four names that expire sooner become due at minute 58. q5 is runnable
    // from minute 60 and has its turn behind them, in the same round.
    let all = many("q", 5);
    let rig = Rig::new(cfg(&[], &all)).orders(|name, nth| {
        let out = if name.starts_with("q5.") && nth == 0 {
            Out::Fail(FailKind::CaError, None)
        } else {
            Out::Good
        };
        (5 * MIN, out)
    });
    rig.own_all(&all, "request");
    let day = 24 * HOUR;
    for name in &all[..4] {
        // Sixty days, so the lead is twenty.
        rig.seed_dates(name, 40 * day - 58 * MIN, 20 * day + 58 * MIN);
    }
    rig.seed_dates(&all[4], 61 * day, 29 * day);
    rig.run(3 * HOUR, vec![]).await;
    let turns = rig.trace.turns();
    let order: Vec<&str> = turns.iter().map(|(_, _, name)| name.as_str()).collect();
    assert_eq!(order[0], all[4]);
    assert_eq!(
        order[1..],
        all.iter().map(String::as_str).collect::<Vec<_>>()
    );
    let (at, round, _) = turns[5];
    assert_eq!(at, turns[1].0 + 4 * FULL);
    assert_eq!(round, turns[1].1);
    assert!(at >= HOUR && at <= HOUR + MIN + 5 * FULL, "{at:?}");
});

clock_test!(tg54_places_come_free_one_by_one, {
    let firsts = many("n", 10);
    let more = many("m", 4);
    let rig = Rig::new(Cfg::default());
    let mut events = Vec::new();
    for at in 0..10 {
        let list = firsts[..=at].to_vec();
        events.push(event(6 * MIN * at as u32, move |rig: &Rig| {
            rig.reload(|cfg| cfg.requests = list)
        }));
    }
    let list: Vec<String> = firsts.iter().chain(&more).cloned().collect();
    events.push(event(55 * MIN, move |rig: &Rig| {
        rig.reload(|cfg| cfg.requests = list)
    }));
    rig.run(3 * HOUR, events).await;
    let attempts = rig.trace.attempts();
    assert_eq!(attempts.len(), 14);
    for (at, name) in more.iter().enumerate() {
        assert_eq!(attempts[10 + at].1, *name);
        within_a_minute(attempts[10 + at].0, (60 + 6 * at as u32) * MIN);
    }
});

clock_test!(
    tg55_a_dns_name_comes_round_during_seventy_minutes_of_http01_turns,
    {
        let d = "d.op.example";
        let others = many("r", 14);
        let rig = Rig::new(Cfg {
            dns: names(&[d]),
            requests: others.clone(),
            ..Cfg::default()
        })
        .orders(|name, nth| match name {
            "d.op.example" if nth == 0 => (Duration::ZERO, Out::Fail(FailKind::Dns, None)),
            _ => (5 * MIN, Out::Good),
        });
        rig.own_all(&others, "request");
        for name in &others {
            rig.seed(name, Duration::ZERO);
        }
        rig.run(3 * HOUR, vec![]).await;
        let turns = rig.trace.turns_of(d);
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0], (Duration::ZERO, 1));
        // All fourteen had one, and nothing was slept away.
        assert_eq!(turns[1], (70 * MIN, 2));
    }
);

clock_test!(
    tg56_a_zone_that_is_not_visible_is_looked_up_by_a_reload_and_after_twelve_hours,
    {
        let d = "d.op.example";
        let rig = Rig::new(Cfg {
            dns: names(&[d]),
            ..Cfg::default()
        })
        .zones(|_, _| (Duration::ZERO, Look::NotVisible));
        rig.run(
            20 * HOUR,
            vec![event(HOUR, |rig| {
                assert_eq!(rig.name_state(d).state, "zone_not_visible");
                rig.reload(|_| {});
            })],
        )
        .await;
        let looks = rig.trace.times(|what| matches!(what, What::Zone(_)));
        assert_eq!(looks.len(), 3, "{looks:?}");
        assert_eq!(looks[0], Duration::ZERO);
        within_a_minute(looks[1], HOUR);
        within_a_minute(looks[2], 13 * HOUR);
        assert_eq!(rig.trace.choices().len(), 6, "one turn and one sleep each");
        assert_eq!(rig.wait_of(d), None);
    }
);

/// A name that fails before its attempt is tried again ten minutes after its
/// turn began, and is asleep between.
async fn ten_minutes_after(rig: Rig, name: &str, kind: FailKind, heal: Event, took: Duration) {
    ten_minutes_after_with(rig, name, kind, heal, took, |_| {}).await;
}

async fn ten_minutes_after_with(
    rig: Rig,
    name: &str,
    kind: FailKind,
    heal: Event,
    took: Duration,
    then: impl FnOnce(&Rig),
) {
    rig.run(
        25 * MIN,
        vec![
            event(9 * MIN, {
                let name = name.to_owned();
                move |rig: &Rig| {
                    let state = rig.name_state(&name);
                    assert_eq!(state.state, "local_retry");
                    assert_eq!(state.next_permitted_unix, Some(rig.unix(10 * MIN)));
                    let last = state.last_attempt.unwrap();
                    assert_eq!((last.seq, last.kind), (None, Some(kind)));
                    assert_eq!(rig.state().attempt_seq, 0);
                }
            }),
            heal,
        ],
    )
    .await;
    let turns = rig.trace.turns_of(name);
    assert_eq!(turns[0].0, Duration::ZERO);
    within_a_minute(turns[1].0, 10 * MIN);
    assert_eq!(turns.len(), 2, "{turns:?}");
    // Two turns, and the look that ends each pass.
    assert_eq!(rig.trace.choices().len(), 4, "{:?}", rig.trace.choices());
    assert_eq!(rig.trace.choices()[1], took);
    assert_eq!(rig.trace.attempts_of(name).len(), 1);
    assert_eq!(rig.name_state(name).state, "ok");
    then(&rig);
}

clock_test!(
    tg56_a_record_that_cannot_be_read_is_tried_again_after_ten_minutes,
    {
        let name = "n1.shop.example";
        let rig = Rig::new(cfg(&[], &many("n", 1)));
        rig.own(name, "request");
        let path = store::name_dir(&rig.acme(), name).join("attempt.json");
        std::fs::write(&path, "{").unwrap();
        let heal = event(9 * MIN + SEC, move |_| std::fs::remove_file(&path).unwrap());
        ten_minutes_after(rig, name, FailKind::Store, heal, Duration::ZERO).await;
    }
);

clock_test!(
    tg56_a_record_that_cannot_be_written_is_tried_again_after_ten_minutes,
    {
        if rig_is_root() {
            eprintln!("SKIPPED as root, a directory mode denies nothing: tg56; run as a user");
            return;
        }
        let name = "n1.shop.example";
        let rig = Rig::new(cfg(&[], &many("n", 1)));
        rig.own(name, "request");
        let dir = store::name_dir(&rig.acme(), name);
        let mode = |bits| std::fs::Permissions::from_mode(bits);
        std::fs::set_permissions(&dir, mode(0o500)).unwrap();
        let heal = event(9 * MIN + SEC, move |_| {
            std::fs::set_permissions(&dir, mode(0o700)).unwrap();
        });
        ten_minutes_after(rig, name, FailKind::Store, heal, Duration::ZERO).await;
    }
);

clock_test!(
    tg56_a_certificate_that_cannot_be_read_defers_its_replacement,
    {
        // A link to itself can be opened by no user, root included.
        let name = "b.op.example";
        let rig = Rig::new(cfg(&names(&[name]), &[]));
        rig.own(name, "http-01");
        let path = store::bundle_path(&rig.acme(), name);
        std::os::unix::fs::symlink(&path, &path).unwrap();
        let heal = event(9 * MIN + SEC, move |rig: &Rig| {
            assert!(rig.trace.times(|w| matches!(w, What::Order(_))).is_empty());
            std::fs::remove_file(&path).unwrap();
        });
        ten_minutes_after(rig, name, FailKind::Store, heal, Duration::ZERO).await;
    }
);

clock_test!(
    tg56_a_record_in_place_that_was_not_synced_keeps_its_own_wait,
    {
        if rig_is_root() {
            eprintln!("SKIPPED as root, a directory mode denies nothing: tg56; run as a user");
            return;
        }
        let name = "n1.shop.example";
        let rig = Rig::new(cfg(&[], &many("n", 1)));
        rig.own(name, "request");
        // Files can be made in the directory. It cannot be opened for a sync.
        let dir = store::name_dir(&rig.acme(), name);
        let mode = |bits| std::fs::Permissions::from_mode(bits);
        std::fs::set_permissions(&dir, mode(0o300)).unwrap();
        rig.run(30 * MIN, vec![]).await;
        std::fs::set_permissions(&dir, mode(0o700)).unwrap();
        let state = rig.name_state(name);
        assert_eq!(state.state, "waiting");
        assert_eq!(state.next_permitted_unix, Some(rig.unix(HOUR)));
        assert_eq!(state.last_attempt.unwrap().kind, Some(FailKind::Store));
        assert_eq!(rig.trace.turns_of(name), [(Duration::ZERO, 1)]);
        assert!(rig.trace.times(|w| matches!(w, What::Order(_))).is_empty());
    }
);

clock_test!(tg56_a_lock_that_is_held_is_tried_again_after_ten_minutes, {
    let name = "n1.shop.example";
    let rig = Rig::new(cfg(&[], &many("n", 1)));
    let held = Rc::new(RefCell::new(None));
    lock_until(&rig, &held);
    let heal = event(9 * MIN + SEC, move |_| drop(held.take()));
    ten_minutes_after(rig, name, FailKind::Store, heal, LOCK_PATIENCE).await;
});

clock_test!(tg56_a_preparation_of_five_minutes_is_a_local_retry, {
    let d = "d.op.example";
    let rig = Rig::new(Cfg {
        dns: names(&[d]),
        ..Cfg::default()
    })
    .zones(|_, nth| {
        let takes = if nth == 0 { 6 * MIN } else { Duration::ZERO };
        (takes, Look::Seen)
    });
    let heal = event(9 * MIN + SEC, |_| {});
    ten_minutes_after(rig, d, FailKind::Timeout, heal, FULL).await;
});

clock_test!(
    tg56_a_held_name_and_a_blocked_one_wait_for_a_reload_or_twelve_hours,
    {
        let all = many("n", 2);
        let rig = Rig::new(cfg(&[], &all));
        rig.own(&all[0], "http-01");
        rig.own(&all[1], "nonsense");
        rig.run(20 * HOUR, vec![event(HOUR, |rig| rig.reload(|_| {}))])
            .await;
        for (name, state) in all.iter().zip(["held", "blocked"]) {
            let turns: Vec<At> = rig.trace.turns_of(name).iter().map(|t| t.0).collect();
            assert_eq!(turns.len(), 3, "{turns:?}");
            within_a_minute(turns[1], HOUR);
            within_a_minute(turns[2], 13 * HOUR);
            assert_eq!(rig.name_state(name).state, state);
        }
        assert_eq!(rig.trace.attempts(), []);
        assert_eq!(rig.trace.choices().len(), 9, "two turns and one sleep each");
    }
);

clock_test!(
    tg18_a_transfer_that_cannot_be_recorded_is_tried_again_after_ten_minutes,
    {
        if rig_is_root() {
            eprintln!("SKIPPED as root, a directory mode denies nothing: tg18; run as a user");
            return;
        }
        let name = "b.op.example";
        let rig = Rig::new(cfg(&names(&[name]), &[]));
        rig.seed(name, Duration::ZERO);
        rig.own(name, "dns-01");
        let bundle = store::bundle_path(&rig.acme(), name);
        let bytes = std::fs::read(&bundle).unwrap();
        let dir = store::name_dir(&rig.acme(), name);
        let mode = |bits| std::fs::Permissions::from_mode(bits);
        std::fs::set_permissions(&dir, mode(0o500)).unwrap();
        let heal = event(9 * MIN + SEC, move |rig: &Rig| {
            // Nothing happened to what is served, and nothing was ordered.
            assert_eq!(std::fs::read(&bundle).unwrap(), bytes);
            let read = store::read_authority(&rig.acme(), "b.op.example");
            assert_eq!(read, AuthorityRead::Word(Authority::Dns01));
            assert!(rig
                .trace
                .times(|what| matches!(what, What::Order(_)))
                .is_empty());
            std::fs::set_permissions(&dir, mode(0o700)).unwrap();
        });
        ten_minutes_after_with(rig, name, FailKind::Store, heal, Duration::ZERO, |rig| {
            let read = store::read_authority(&rig.acme(), "b.op.example");
            assert_eq!(read, AuthorityRead::Word(Authority::Http01));
        })
        .await;
    }
);

clock_test!(tg56_a_preparation_that_panics_is_a_local_retry, {
    let d = "d.op.example";
    let rig = Rig::new(Cfg {
        dns: names(&[d]),
        ..Cfg::default()
    })
    .zones(|_, nth| {
        let look = if nth == 0 { Look::Panic } else { Look::Seen };
        (Duration::ZERO, look)
    });
    let heal = event(9 * MIN + SEC, |_| {});
    ten_minutes_after(rig, d, FailKind::Internal, heal, Duration::ZERO).await;
});

clock_test!(tg56_an_order_that_panics_keeps_its_wait_and_stops_nobody, {
    let all = many("n", 2);
    let rig = Rig::new(cfg(&[], &all)).orders(|name, _| {
        let out = if name.starts_with("n1") {
            Out::Panic
        } else {
            Out::Good
        };
        (Duration::ZERO, out)
    });
    rig.run(MIN, vec![]).await;
    let last = rig.name_state(&all[0]).last_attempt.unwrap();
    assert_eq!(
        (last.state, last.kind),
        ("failed", Some(FailKind::Internal))
    );
    assert_eq!(rig.wait_of(&all[0]), Some(HOUR));
    assert_eq!(rig.name_state(&all[1]).state, "ok");
});

clock_test!(
    tg56_a_registration_that_hangs_is_one_registration_for_six_names,
    {
        let all = many("n", 6);
        let rig = Rig::new(cfg(&[], &all)).accounts(|_| (6 * MIN, None));
        rig.run(HOUR, vec![]).await;
        let opened = rig.trace.times(|what| *what == What::Account);
        assert_eq!(opened, [Duration::ZERO], "one registration in the hour");
        let (until, kind) = rig.state().account.unwrap();
        assert_eq!((until, kind), (rig.unix(HOUR + FULL), FailKind::Timeout));
        assert_eq!(rig.trace.attempts(), []);
        for name in &all {
            assert_eq!(rig.name_state(name).last_attempt, None, "{name}");
        }
    }
);

clock_test!(
    tg22_the_allowance_outlives_a_restart_of_the_runtime_in_one_process,
    {
        let rig = Rig::new(cfg(&[], &many("n", 12)));
        rig.run(MIN, vec![]).await;
        assert_eq!(rig.trace.attempts().len(), 10);
        // The same memory under a new run of the loop.
        rig.run(30 * MIN, vec![]).await;
        assert_eq!(rig.trace.attempts().len(), 10);
        rig.run(62 * MIN, vec![]).await;
        assert_eq!(rig.trace.attempts().len(), 12);
    }
);

clock_test!(
    tg68_a_fresh_certificate_that_enters_its_lead_in_the_round_waits_for_the_next,
    {
        let base = names(&["a.op.example", "b.op.example", "c.op.example"]);
        // `a` is due again three minutes after it is stored.
        let rig = Rig::new(cfg(&base, &[])).orders(|name, nth| match (name, nth) {
            ("a.op.example", 0) => (
                Duration::ZERO,
                Out::Life(60 * 24 * HOUR, 30 * 24 * HOUR + 3 * MIN),
            ),
            ("a.op.example", _) => (Duration::ZERO, Out::Good),
            _ => (5 * MIN, Out::Good),
        });
        rig.own_all(&base, "http-01");
        rig.seed_dates("a.op.example", 60 * 24 * HOUR, 24 * HOUR);
        rig.seed_dates("b.op.example", 60 * 24 * HOUR, 2 * 24 * HOUR);
        rig.seed_dates("c.op.example", 60 * 24 * HOUR, 3 * 24 * HOUR);
        rig.run(20 * MIN, vec![]).await;
        assert_eq!(
            rig.trace.turns_of("a.op.example"),
            [(Duration::ZERO, 1), (10 * MIN, 2)]
        );
        assert_eq!(rig.trace.turns_of("c.op.example"), [(5 * MIN, 1)]);
    }
);

clock_test!(
    tg57_the_cursor_follows_a_withdrawal_and_starts_at_the_top_after_a_restart,
    {
        let mut all = many("n", 5);
        let refuse = |_: &str, _| (5 * MIN, Out::Fail(FailKind::CaError, None));
        let rig = Rig::new(cfg(&[], &all)).orders(refuse);
        // n2 is withdrawn while its order is open: n3 took its position.
        all.remove(1);
        let list = all.clone();
        rig.run(
            18 * MIN,
            vec![event(7 * MIN, move |rig| {
                rig.reload(|cfg| cfg.requests = list)
            })],
        )
        .await;
        assert_eq!(
            whose(&rig.trace.attempts()),
            [
                "n1.shop.example",
                "n2.shop.example",
                "n3.shop.example",
                "n4.shop.example"
            ]
        );
        // After a restart the top of the file is first again among the names
        // whose waits are over.
        let rig = rig.restarted().orders(refuse);
        for name in &all {
            let _ = std::fs::remove_file(store::name_dir(&rig.acme(), name).join("attempt.json"));
        }
        rig.run(4 * MIN, vec![]).await;
        assert_eq!(whose(&rig.trace.attempts()), ["n1.shop.example"]);
    }
);

clock_test!(tg57_an_expired_certificate_of_the_name_is_a_renewal, {
    let mut all = many("n", 11);
    all.push("old.shop.example".into());
    let rig = Rig::new(cfg(&[], &all));
    rig.own("old.shop.example", "request");
    let path = store::bundle_path(&rig.acme(), "old.shop.example");
    let dead = made(
        "old.shop.example",
        rig.wall - 90 * 24 * HOUR,
        rig.wall - 24 * HOUR,
    );
    std::fs::write(path, dead).unwrap();
    rig.run(MIN, vec![]).await;
    let attempts = rig.trace.attempts();
    assert_eq!(attempts[0].1, "old.shop.example");
    assert_eq!(attempts.len(), 11, "and ten first certificates beside it");
    assert_eq!(rig.state().places.len(), 10);
});

clock_test!(tg59_a_longer_retry_after_is_kept, {
    let all = many("n", 1);
    let rig = Rig::new(cfg(&[], &all)).orders(|_, nth| {
        let out = if nth == 0 {
            Out::Fail(FailKind::RateLimited, Some(3 * HOUR))
        } else {
            Out::Good
        };
        (Duration::ZERO, out)
    });
    rig.run(2 * HOUR, vec![]).await;
    assert_eq!(rig.wait_of(&all[0]), Some(3 * HOUR));
    let state = rig.name_state(&all[0]);
    assert_eq!(state.state, "waiting");
    assert_eq!(state.next_permitted_unix, Some(rig.unix(3 * HOUR)));
    rig.run(4 * HOUR, vec![]).await;
    within_a_minute(rig.trace.attempts_of(&all[0])[1], 3 * HOUR);

    let rig = Rig::new(cfg(&[], &all)).accounts(|nth| {
        let fail = (nth == 0).then_some((FailKind::RateLimited, true, Some(3 * HOUR)));
        (Duration::ZERO, fail)
    });
    rig.run(2 * HOUR, vec![]).await;
    assert_eq!(
        rig.state().account,
        Some((rig.unix(3 * HOUR), FailKind::RateLimited))
    );
    rig.run(4 * HOUR, vec![]).await;
    within_a_minute(rig.trace.attempts_of(&all[0])[0], 3 * HOUR);
});

clock_test!(
    tg59_a_retry_after_outlives_the_request_that_was_cut_off_and_a_shorter_one,
    {
        let all = many("n", 1);
        let name = all[0].as_str();
        // The headers came, and the rest of the answer never did. What was
        // asked for counts from the headers.
        let rig = Rig::new(cfg(&[], &all))
            .orders(|_, nth| (if nth == 0 { HOUR } else { Duration::ZERO }, Out::Good))
            .hints(|name, nth| match (name, nth) {
                ("", _) => vec![],
                (_, 0) => vec![3 * HOUR, 5 * SEC],
                _ => vec![],
            });
        rig.run(2 * HOUR, vec![]).await;
        let last = rig.name_state(name).last_attempt.unwrap();
        assert_eq!((last.state, last.kind), ("failed", Some(FailKind::Timeout)));
        assert_eq!(rig.wait_of(name), Some(3 * HOUR));
        rig.run(4 * HOUR, vec![]).await;
        within_a_minute(rig.trace.attempts_of(name)[1], 3 * HOUR);
        assert_eq!(rig.wait_of(name), None, "stored, and nothing is left of it");

        for out in [Out::Panic, Out::Made(|_, _| b"junk".to_vec())] {
            let rig = Rig::new(cfg(&[], &all))
                .orders(move |_, _| (Duration::ZERO, out))
                .hints(|name, _| vec![3 * HOUR; usize::from(!name.is_empty())]);
            rig.run(MIN, vec![]).await;
            assert_eq!(rig.wait_of(name), Some(3 * HOUR));
        }

        let rig = Rig::new(cfg(&[], &all))
            .accounts(|nth| (if nth == 0 { HOUR } else { Duration::ZERO }, None))
            .hints(|name, nth| match (name, nth) {
                ("", 0) => vec![3 * HOUR, 5 * SEC],
                _ => vec![],
            });
        rig.run(2 * HOUR, vec![]).await;
        let held = Some((rig.unix(3 * HOUR), FailKind::Timeout));
        assert_eq!(rig.state().account, held);
        rig.run(4 * HOUR, vec![]).await;
        assert_eq!(rig.trace.times(|w| *w == What::Account).len(), 2);
        within_a_minute(rig.trace.attempts_of(name)[0], 3 * HOUR);

        // What was asked for during one order is not said of the next name.
        let all = many("n", 2);
        let rig = Rig::new(cfg(&[], &all))
            .orders(|_, _| (SEC, Out::Fail(FailKind::Validation, None)))
            .hints(|name, _| vec![3 * HOUR; usize::from(name.starts_with("n1."))]);
        rig.run(MIN, vec![]).await;
        assert_eq!(rig.wait_of(&all[0]), Some(3 * HOUR));
        assert_eq!(rig.wait_of(&all[1]), Some(HOUR + SEC));
    }
);

clock_test!(
    tg59_a_retry_after_that_cannot_be_written_holds_and_is_written_later,
    {
        let all = many("n", 1);
        let name = all[0].as_str();
        let rig = Rig::new(cfg(&[], &all)).orders(|_, nth| {
            // The attempt record is there. From here on the disk takes no more.
            store::fault::plant("rename", "attempt.json");
            let out = if nth == 0 {
                Out::Fail(FailKind::RateLimited, Some(3 * HOUR))
            } else {
                Out::Good
            };
            (Duration::ZERO, out)
        });
        rig.run(
            2 * HOUR,
            vec![
                event(80 * MIN, |rig| {
                    let name = "n1.shop.example";
                    assert_eq!(rig.wait_of(name), Some(HOUR), "what the disk has");
                    let state = rig.name_state(name);
                    assert_eq!(state.state, "waiting");
                    assert_eq!(state.next_permitted_unix, Some(rig.unix(3 * HOUR)));
                    store::fault::clear();
                }),
                // No reload and no other name wakes the issuer.
                event(91 * MIN, |rig| {
                    assert_eq!(rig.wait_of("n1.shop.example"), Some(3 * HOUR));
                }),
            ],
        )
        .await;
        store::fault::clear();
        assert_eq!(rig.trace.attempts_of(name).len(), 1);
        rig.run(4 * HOUR, vec![]).await;
        store::fault::clear();
        within_a_minute(rig.trace.attempts_of(name)[1], 3 * HOUR);
    }
);

clock_test!(
    tg59_a_wait_that_was_not_written_stops_a_turn_that_began_before_it,
    {
        // The start section reads the record itself. It has to see the longer
        // wait too, not what the disk has.
        let name = "n1.shop.example";
        let rig = Rig::new(cfg(&[], &many("n", 1)));
        let longer = AttemptRecord {
            next_permitted_unix: rig.unix(3 * HOUR),
            backoff_secs: 3 * 3600,
        };
        let mut memory = rig.memory.take().unwrap();
        memory.clock = rig.clock.clone();
        memory.floors.insert(name.into(), longer);
        let (stored, _keep) = mpsc::unbounded_channel();
        let mut worker = Worker {
            shared: &rig.shared,
            stored: &stored,
            net: &rig.net,
            memory: &mut memory,
        };
        let view = rig.shared.view();
        let far = Instant::now() + FULL;
        let prepared = worker.prepare(&view, name, Duration::ZERO, far).await;
        let Ok(prepared) = prepared else {
            panic!("not prepared")
        };
        let start = worker.start_section(&prepared, name, true, Duration::ZERO, far);
        assert!(matches!(start.await, Start::Ended(ended) if ended.state == "waiting"));
        assert_eq!(rig.wait_of(name), None);
    }
);

// ── Preparation, the token, and long passes ──────────────────────────────────

/// A DNS-01 name whose lookup never succeeds, one whose zone is visible, and a
/// requested name, by soonest expiry.
fn three_due(look: (Duration, Look)) -> Rig {
    let all = names(&["d1.op.example", "d2.op.example", "r.shop.example"]);
    let rig = Rig::new(Cfg {
        dns: all[..2].to_vec(),
        requests: all[2..].to_vec(),
        ..Cfg::default()
    })
    .zones(move |name, _| {
        if name.starts_with("d1.") {
            look
        } else {
            (Duration::ZERO, Look::Seen)
        }
    });
    rig.own("d1.op.example", "dns-01");
    rig.own("d2.op.example", "dns-01");
    rig.own("r.shop.example", "request");
    for (at, name) in all.iter().enumerate() {
        rig.seed_dates(name, 80 * 24 * HOUR, HOUR * (100 + at as u32));
    }
    rig
}

clock_test!(tg63_a_lookup_that_keeps_failing_strands_nobody, {
    for (look, kind) in [
        ((Duration::ZERO, Look::Error), FailKind::Dns),
        ((100 * HOUR, Look::Seen), FailKind::Timeout),
    ] {
        let rig = three_due(look);
        let took = if kind == FailKind::Dns {
            Duration::ZERO
        } else {
            FULL
        };
        let mut events = vec![event(6 * MIN, move |rig: &Rig| {
            for name in ["d2.op.example", "r.shop.example"] {
                assert_eq!(rig.trace.attempts_of(name), [took], "{name}");
                assert_eq!(rig.name_state(name).state, "ok");
            }
            let state = rig.name_state("d1.op.example");
            assert_eq!(state.state, "local_retry");
            assert_eq!(state.last_attempt.unwrap().kind, Some(kind));
            assert_eq!(rig.wait_of("d1.op.example"), None);
            assert!(rig.state().places.is_empty());
        })];
        for at in 1..=4 {
            events.push(event(6 * MIN + 45 * SEC * at, |rig: &Rig| {
                rig.reload(|_| {})
            }));
        }
        rig.run(70 * MIN, events).await;
        let looks = rig
            .trace
            .times(|what| *what == What::Zone("d1.op.example".into()));
        assert_eq!(looks[0], Duration::ZERO);
        within_a_minute(looks[1], 10 * MIN);
        for pair in looks.windows(2) {
            assert!(pair[1] - pair[0] >= 10 * MIN, "{looks:?}");
        }
        assert!(looks.len() <= 7, "{looks:?}");
        assert_eq!(rig.trace.attempts().len(), 2);
    }
});

clock_test!(tg64_one_failing_name_of_six_does_not_stop_the_other_five, {
    let six: Vec<String> = (1..=6).map(|i| format!("p{i}.op.example")).collect();
    for fails in ["lookup", "order", "store"] {
        let rig = Rig::new(Cfg {
            dns: six.clone(),
            ..Cfg::default()
        })
        .zones(move |name, _| {
            let look = if fails == "lookup" && name.starts_with("p1.") {
                Look::Error
            } else {
                Look::Seen
            };
            (Duration::ZERO, look)
        })
        .orders(move |name, _| match (fails, name.starts_with("p1.")) {
            ("order", true) => (Duration::ZERO, Out::Fail(FailKind::Validation, None)),
            // Not yet valid, so the store refuses it.
            ("store", true) => (Duration::ZERO, Out::Life(Duration::ZERO, Duration::ZERO)),
            _ => (Duration::ZERO, Out::Good),
        });
        for (at, name) in six.iter().enumerate() {
            rig.own(name, "dns-01");
            rig.seed_dates(name, 80 * 24 * HOUR, HOUR * (100 + at as u32));
        }
        rig.run(MIN, vec![]).await;
        let turns = rig.trace.turns();
        let order: Vec<&str> = turns.iter().map(|(_, _, name)| name.as_str()).collect();
        assert_eq!(order, six, "{fails}: one turn each, the failing one first");
        assert!(turns.iter().all(|(_, round, _)| *round == 1));
        for name in &six[1..] {
            assert_eq!(rig.name_state(name).state, "ok", "{fails}: {name}");
        }
        assert_ne!(rig.name_state(&six[0]).state, "ok", "{fails}");
    }
});

clock_test!(tg65_preparation_is_part_of_the_five_minutes, {
    let two = names(&["d1.op.example", "d2.op.example"]);
    let build = |held: Duration| {
        let rig = Rig::new(Cfg {
            dns: two.clone(),
            ..Cfg::default()
        })
        .zones(move |name, _| {
            let takes = if name.starts_with("d1.") {
                held
            } else {
                Duration::ZERO
            };
            (takes, Look::Seen)
        })
        .orders(|name, _| {
            let takes = if name.starts_with("d1.") {
                100 * HOUR
            } else {
                Duration::ZERO
            };
            (takes, Out::Good)
        });
        for (at, name) in two.iter().enumerate() {
            rig.own(name, "dns-01");
            rig.seed_dates(name, 80 * 24 * HOUR, HOUR * (100 + at as u32));
        }
        rig
    };
    let rig = build(4 * MIN);
    rig.run(9 * MIN, vec![]).await;
    assert_eq!(rig.trace.attempts_of(&two[0]), [4 * MIN]);
    let done = rig.trace.times(|what| *what == What::Done(two[0].clone()));
    assert_eq!(done, [FULL], "the order had one minute");
    assert_eq!(rig.trace.turns_of(&two[1])[0].0, FULL);

    let rig = build(6 * MIN);
    rig.run(9 * MIN, vec![]).await;
    assert_eq!(rig.trace.attempts_of(&two[0]), Vec::<At>::new());
    let state = rig.name_state(&two[0]);
    assert_eq!(state.state, "local_retry");
    assert_eq!(state.last_attempt.unwrap().kind, Some(FailKind::Timeout));
    assert_eq!(rig.trace.turns_of(&two[1])[0].0, FULL);
});

clock_test!(tg65_the_daemons_own_budget_ends_a_turn_at_five_minutes, {
    // Of the minute that is left, the last ten seconds are for the record of
    // the proof, as they are after a lookup that takes no time.
    let all = names(&["d1.op.example", "d2.op.example"]);
    let rig = Rig::new(Cfg {
        dns: all.clone(),
        ..Cfg::default()
    })
    .with_the_daemons_budget()
    .zones(|name, _| {
        let first = name.starts_with("d1.");
        (if first { 4 * MIN } else { Duration::ZERO }, Look::Seen)
    })
    .orders(|name, nth| {
        let first = name.starts_with("d1.") && nth == 0;
        (if first { 100 * HOUR } else { Duration::ZERO }, Out::Good)
    });
    for (at, name) in all.iter().enumerate() {
        rig.own(name, "dns-01");
        rig.seed_dates(name, 80 * 24 * HOUR, HOUR * (100 + at as u32));
    }
    rig.run(9 * MIN, vec![]).await;
    assert_eq!(rig.trace.attempts_of(&all[0]), [4 * MIN]);
    let done = rig.trace.times(|what| *what == What::Done(all[0].clone()));
    assert_eq!(done, [5 * MIN - 10 * SEC]);
    let next = rig.trace.turns_of(&all[1])[0].0;
    assert!(next <= 5 * MIN, "{next:?}");
});

clock_test!(tg66_what_ends_an_account_wait, {
    let all = many("r", 1);
    let refused = |_| (Duration::ZERO, Some((FailKind::CaError, true, None)));
    let rig = Rig::new(cfg(&[], &all)).accounts(refused);
    rig.run(
        50 * MIN,
        vec![
            event(10 * MIN, |rig| {
                std::fs::write(rig.dir.path().join("token"), "another").unwrap();
                rig.reload(|_| {});
            }),
            event(20 * MIN, |rig| rig.reload(|cfg| cfg.email = "b".into())),
            event(30 * MIN, |rig| {
                rig.reload(|cfg| cfg.directory_url = "b".into())
            }),
        ],
    )
    .await;
    let asked = |rig: &Rig| rig.trace.times(|what| *what == What::Account);
    assert_eq!(asked(&rig), [Duration::ZERO, 20 * MIN, 30 * MIN]);
    let rig = rig.restarted().accounts(refused);
    rig.run(MIN, vec![]).await;
    assert_eq!(asked(&rig), [Duration::ZERO], "a new process asks again");
});

clock_test!(tg66_nothing_is_ordered_while_the_store_cannot_be_listed, {
    let all = many("n", 2);
    let rig = Rig::new(cfg(&[], &all));
    let path = rig.acme().join("names");
    std::fs::remove_dir_all(&path).unwrap();
    std::fs::write(&path, "not a directory").unwrap();
    rig.run(
        15 * MIN,
        vec![event(9 * MIN, move |rig| {
            assert_eq!(rig.trace.all(), []);
            std::fs::remove_file(&path).unwrap();
            std::fs::create_dir(&path).unwrap();
        })],
    )
    .await;
    let attempts = rig.trace.attempts();
    assert_eq!(whose(&attempts), all.iter().collect::<Vec<_>>());
    within_a_minute(attempts[0].0, 10 * MIN);
});

clock_test!(
    tg67_the_eleventh_instant_first_certificate_waits_for_a_place,
    {
        let all = many("n", 11);
        let rig = Rig::new(cfg(&[], &all));
        rig.run(
            2 * HOUR,
            vec![event(59 * MIN, |rig| {
                assert_eq!(rig.name_state("n11.shop.example").state, "deferred");
                assert_eq!(rig.trace.turns().len(), 10, "no turn without a place");
            })],
        )
        .await;
        let attempts = rig.trace.attempts();
        assert!(attempts[..10].iter().all(|(at, _)| at.is_zero()));
        assert_eq!(attempts.len(), 11);
        within_a_minute(attempts[10].0, HOUR);
    }
);

clock_test!(
    tg67_a_turn_that_finds_the_lock_held_uses_no_place_and_moves_no_cursor,
    {
        let all = many("n", 3);
        let rig = Rig::new(cfg(&[], &all)).orders(|_, _| (MIN, Out::Good));
        let held = Rc::new(RefCell::new(None));
        lock_until(&rig, &held);
        rig.run(
            20 * MIN,
            vec![event(
                LOCK_PATIENCE + Duration::from_millis(1),
                move |rig| {
                    // The first turn is over and the second waits for the lock.
                    assert_eq!(rig.trace.turns().len(), 2);
                    assert_eq!(rig.shared.lock().cursor, None);
                    assert!(rig.state().places.is_empty());
                    assert_eq!(rig.name_state("n1.shop.example").state, "local_retry");
                    drop(held.take());
                },
            )],
        )
        .await;
        let turns = rig.trace.turns();
        let order: Vec<(u64, &str)> = turns.iter().map(|(_, r, n)| (*r, n.as_str())).collect();
        let round = turns[3].1;
        assert_eq!(
            order,
            [
                (1, "n1.shop.example"),
                (1, "n2.shop.example"),
                (1, "n3.shop.example"),
                (round, "n1.shop.example"),
            ]
        );
        assert!(round > 1);
        within_a_minute(turns[3].0, 10 * MIN);
        assert_eq!(rig.state().places.len(), 3);
    }
);

clock_test!(
    tg68_a_certificate_that_is_due_when_it_arrives_is_ordered_once,
    {
        let base = "b.op.example";
        let requests = many("r", 2);
        let day = 24 * HOUR;
        let rig = Rig::new(cfg(&names(&[base]), &requests)).orders(move |name, _| {
            let out = if name.starts_with("b.") {
                // Less than a third of its life is left.
                Out::Life(70 * day, 20 * day)
            } else {
                Out::Good
            };
            (MIN, out)
        });
        rig.own_all(&requests, "request");
        for name in &requests {
            rig.seed(name, Duration::ZERO);
        }
        rig.run(
            90 * MIN,
            vec![event(50 * MIN, |rig| {
                assert_eq!(rig.wait_of("b.op.example"), Some(HOUR));
                assert_eq!(rig.name_state("b.op.example").state, "waiting");
                let last = rig.name_state("b.op.example").last_attempt.unwrap();
                assert_eq!(last.state, "stored");
                assert_eq!(rig.trace.choices().len(), 4);
            })],
        )
        .await;
        let turns = rig.trace.turns();
        let order: Vec<&str> = turns.iter().map(|(_, _, name)| name.as_str()).collect();
        assert_eq!(order, [base, &requests[0], &requests[1], base]);
        within_a_minute(turns[3].0, HOUR);
    }
);

clock_test!(
    tg69_the_twelve_hour_rechecks_come_during_work_that_never_stops,
    {
        // Five names of five minutes, with certificates that are due again after
        // twenty minutes: rounds of 25 minutes without an end.
        let day = 24 * HOUR;
        let work = many("w", 5);
        for blocked in ["zone", "held", "token"] {
            let x = "x.op.example";
            let mut config = Cfg::default();
            config.base = work.iter().map(|n| n.replace(".shop.", ".op.")).collect();
            match blocked {
                "held" => config.requests = vec![x.replace(".op.", ".shop.")],
                _ => config.dns = names(&[x]),
            }
            let x = if blocked == "held" {
                "x.shop.example"
            } else {
                x
            };
            let base = config.base.clone();
            let rig = Rig::new(config)
                .orders(move |_, _| (5 * MIN, Out::Life(61 * day, 30 * day + 20 * MIN)))
                .zones(|_, _| (Duration::ZERO, Look::NotVisible));
            for name in &base {
                rig.own(name, "http-01");
                rig.seed(name, Duration::ZERO);
            }
            rig.own(
                x,
                if blocked == "held" {
                    "http-01"
                } else {
                    "dns-01"
                },
            );
            if blocked == "token" {
                std::fs::remove_file(rig.dir.path().join("token")).unwrap();
            }
            let left = TxtId {
                zone: "z".into(),
                id: "rec1".into(),
            };
            store::write_txt_ids(&rig.acme(), x, &[left]).unwrap();
            rig.run(15 * HOUR, vec![]).await;
            let looks = match blocked {
                "zone" => rig.trace.times(|what| matches!(what, What::Zone(_))),
                _ => rig.trace.times(|what| *what == What::Looked(x.into())),
            };
            assert_eq!(looks.len(), 2, "{blocked}: {looks:?}");
            assert!(
                looks[1] >= 12 * HOUR && looks[1] <= looks[0] + 12 * HOUR + 5 * FULL,
                "{blocked}: {looks:?}"
            );
            // Every look was in a turn of the name.
            let turns: Vec<At> = rig.trace.turns_of(x).iter().map(|t| t.0).collect();
            assert_eq!(turns, looks, "{blocked}");
            // The token is read in those turns and nowhere else, although
            // `x` has a TXT record left that every pass would like to delete.
            let reads = |why| rig.trace.times(|what| *what == What::Token(why));
            assert!(reads("recheck").is_empty(), "{blocked}");
            assert_eq!(
                reads("turn"),
                if blocked == "held" { vec![] } else { looks },
                "{blocked}"
            );
            assert_eq!(reads("cleanup"), [Duration::ZERO], "{blocked}");
            // For the report, each record was read once, before any turn.
            let listed = rig.trace.times(|what| matches!(what, What::Listed(_)));
            assert_eq!(listed, [Duration::ZERO; 6], "{blocked}");
            let longest = rig
                .trace
                .choices()
                .windows(2)
                .map(|pair| pair[1] - pair[0])
                .max()
                .unwrap();
            assert!(longest <= FULL, "{blocked}: slept for {longest:?}");
        }
    }
);

clock_test!(tg70_what_a_reload_ends_and_what_it_does_not, {
    // A zone that is not visible, a held name, a ten-minute retry, a wait.
    let rig = Rig::new(Cfg {
        dns: names(&["error.op.example", "zone.op.example"]),
        requests: names(&["held.shop.example", "waits.shop.example"]),
        ..Cfg::default()
    })
    .zones(|name, _| {
        let look = if name.starts_with("zone") {
            Look::NotVisible
        } else {
            Look::Error
        };
        (Duration::ZERO, look)
    })
    .orders(|_, _| (Duration::ZERO, Out::Fail(FailKind::CaError, None)));
    rig.own("held.shop.example", "http-01");
    rig.run(
        9 * MIN,
        vec![
            event(2 * MIN, |rig| rig.reload(|_| {})),
            event(4 * MIN, |rig| rig.reload(|_| {})),
        ],
    )
    .await;
    let count = |name: &str| rig.trace.turns_of(name).len();
    assert_eq!(
        count("zone.op.example"),
        3,
        "once at the start and per reload"
    );
    assert_eq!(count("held.shop.example"), 3);
    assert_eq!(count("error.op.example"), 1);
    assert_eq!(count("waits.shop.example"), 1);

    let rig = Rig::new(Cfg {
        dns: names(&["d.op.example"]),
        ..Cfg::default()
    });
    std::fs::remove_file(rig.dir.path().join("token")).unwrap();
    rig.run(
        9 * MIN,
        vec![
            event(MIN, |rig| {
                assert_eq!(rig.name_state("d.op.example").state, "no_token")
            }),
            event(2 * MIN, |rig| rig.reload(|_| {})),
            event(4 * MIN, |rig| rig.reload(|_| {})),
        ],
    )
    .await;
    assert_eq!(rig.trace.turns_of("d.op.example").len(), 3);
    let looks = rig.trace.times(|what| matches!(what, What::Zone(_)));
    assert!(looks.is_empty(), "no token, no call");
});

clock_test!(tg70_a_reload_does_not_forget_who_had_a_turn, {
    // The held name would be runnable again after the reload, first in order.
    let mut requests = names(&["held.shop.example"]);
    requests.extend(many("r", 3));
    let rig = Rig::new(cfg(&[], &requests)).orders(|_, _| (5 * MIN, Out::Good));
    rig.own_all(&requests, "request");
    rig.own("held.shop.example", "http-01");
    for (at, name) in requests.iter().enumerate() {
        rig.seed_dates(name, 80 * 24 * HOUR, HOUR * (100 + at as u32));
    }
    rig.run(30 * MIN, vec![event(2 * MIN, |rig| rig.reload(|_| {}))])
        .await;
    let turns = rig.trace.turns();
    let order: Vec<(u64, &str)> = turns.iter().map(|(_, r, n)| (*r, n.as_str())).collect();
    assert_eq!(
        order,
        [
            (1, "held.shop.example"),
            (1, "r1.shop.example"),
            (1, "r2.shop.example"),
            (1, "r3.shop.example"),
            (2, "held.shop.example"),
        ]
    );
});

// ── Rounds: the traces of the contract's reviews ─────────────────────────────

clock_test!(
    tg74_a_name_whose_wait_ended_is_not_passed_over_across_the_wrap,
    {
        // N is first in the file. Ten names behind it take every place at minute
        // zero. Five more are appended before minute sixty.
        let n = "a.shop.example";
        let mut list = names(&[n]);
        list.extend(many("t", 10));
        let rig = Rig::new(cfg(&[], &list));
        rig.own(n, "request");
        store::write_attempt(&rig.acme(), n, &attempt_record(rig.wall - 59 * MIN, HOUR)).unwrap();
        let mut longer = list.clone();
        longer.extend(many("u", 5));
        rig.run(
            2 * HOUR,
            vec![event(30 * MIN, move |rig| {
                assert_eq!(rig.state().places.len(), 10);
                assert_eq!(rig.name_state("a.shop.example").state, "deferred");
                rig.reload(|cfg| cfg.requests = longer);
            })],
        )
        .await;
        let turns = rig.trace.turns();
        let late: Vec<&(At, u64, String)> = turns.iter().filter(|(at, ..)| *at > MIN).collect();
        assert_eq!(turns.len(), 16);
        assert_eq!(late.len(), 6);
        assert!(late
            .iter()
            .all(|(at, round, _)| *round == late[0].1 && *at <= HOUR + MIN));
        assert!(late.iter().any(|(_, _, name)| name == n));
        assert_eq!(rig.trace.attempts_of(n).len(), 1);
    }
);

/// Put this many starts into the allowance, as attempts just before the run.
fn take_places(rig: &Rig, count: usize) {
    let mut memory = rig.memory.borrow_mut();
    for _ in 0..count {
        memory.as_mut().unwrap().sched.take_place(Duration::ZERO);
    }
}

/// N waits in a round that a base renewal began, and a file that adds a name
/// behind the cursor and before N arrives. `free` places are left.
async fn a_name_added_during_a_round(free: usize) -> (Rig, Vec<(u64, String)>) {
    // c is attempted first, so the cursor stands on it. "new" goes in after
    // it, and N comes after "new" in the file.
    let rig = Rig::new(cfg(
        &names(&["b1.op.example", "b2.op.example"]),
        &names(&["c.shop.example", "n.shop.example"]),
    ))
    .orders(|name, _| {
        let out = if name.starts_with("c.") {
            Out::Fail(FailKind::CaError, None)
        } else {
            Out::Good
        };
        (5 * MIN, out)
    });
    for (name, due) in [("b1.op.example", MIN), ("b2.op.example", 6 * MIN)] {
        rig.own(name, "http-01");
        rig.seed(name, due);
    }
    take_places(&rig, PLACES_TEST - 1 - free);
    // Minute 0 to 5: c. To 10: b1. To 15: b2, due since minute 6. The file
    // arrives at minute 7, with N and b2 waiting.
    rig.run(
        55 * MIN,
        vec![event(7 * MIN, |rig| {
            rig.reload(|cfg| {
                cfg.requests = names(&["c.shop.example", "new.shop.example", "n.shop.example"])
            })
        })],
    )
    .await;
    let turns = rig.trace.turns();
    let order = turns.iter().map(|(_, r, n)| (*r, n.clone())).collect();
    (rig, order)
}

const PLACES_TEST: usize = 10;

clock_test!(
    tg74_a_name_added_during_a_round_goes_behind_those_that_waited,
    {
        let (_, order) = a_name_added_during_a_round(2).await;
        let want = [
            "c.shop.example",
            "b1.op.example",
            "b2.op.example",
            "n.shop.example",
            "new.shop.example",
        ];
        assert_eq!(
            order.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>(),
            want
        );
        assert!(order.iter().all(|(round, _)| *round == 1), "{order:?}");

        // One place: N has it, and the round still ends. The added name waits.
        let (rig, order) = a_name_added_during_a_round(1).await;
        assert_eq!(
            order.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>(),
            want[..4]
        );
        assert_eq!(rig.name_state("new.shop.example").state, "deferred");
        let memory = rig.memory.borrow();
        assert!(!memory.as_ref().unwrap().sched.in_a_round());
    }
);

clock_test!(
    tg74_in_the_next_round_an_added_name_has_its_place_in_the_file,
    {
        // Every order fails, so every name is back after its wait of an hour.
        let rig = Rig::new(cfg(&[], &names(&["c.shop.example", "n.shop.example"])))
            .orders(|_, _| (5 * MIN, Out::Fail(FailKind::CaError, None)));
        let day = 24 * HOUR;
        rig.run(
            2 * HOUR,
            vec![
                event(MIN, |rig| {
                    rig.reload(|cfg| {
                        cfg.requests =
                            names(&["c.shop.example", "new.shop.example", "n.shop.example"])
                    })
                }),
                // Something long keeps the issuer busy until all three waits end.
                event(16 * MIN, move |rig| {
                    rig.reload(|cfg| {
                        cfg.base = (1..=13).map(|i| format!("w{i}.op.example")).collect()
                    });
                    for i in 1..=13 {
                        let name = format!("w{i}.op.example");
                        rig.own(&name, "http-01");
                        rig.seed_dates(&name, 80 * day, 5 * day);
                    }
                }),
            ],
        )
        .await;
        let order: Vec<(u64, String)> = rig
            .trace
            .turns()
            .into_iter()
            .filter(|(_, _, name)| name.ends_with(".shop.example"))
            .map(|(_, round, name)| (round, name))
            .collect();
        let first: Vec<&str> = order[..3].iter().map(|(_, n)| n.as_str()).collect();
        assert_eq!(
            first,
            ["c.shop.example", "n.shop.example", "new.shop.example"]
        );
        // The cursor stands on "new" now, so "n" is next and the file goes round.
        let next: Vec<&str> = order[3..6].iter().map(|(_, n)| n.as_str()).collect();
        assert_eq!(
            next,
            ["n.shop.example", "c.shop.example", "new.shop.example"]
        );
        assert!(order[3..6].iter().all(|(round, _)| *round == order[3].0));
        assert!(order[3].0 > order[2].0);
    }
);

clock_test!(
    tg74_two_arrivals_in_one_long_turn_have_their_turns_in_that_order,
    {
        let rig = Rig::new(cfg(&[], &names(&["m.shop.example", "z.shop.example"])))
            .orders(|_, _| (5 * MIN, Out::Good));
        // The second to arrive is before the first in the file, and both are
        // before z, which was there.
        rig.run(
            HOUR,
            vec![
                event(MIN, |rig| {
                    rig.reload(|cfg| {
                        cfg.requests =
                            names(&["m.shop.example", "one.shop.example", "z.shop.example"])
                    })
                }),
                event(2 * MIN, |rig| {
                    rig.reload(|cfg| {
                        cfg.requests = names(&[
                            "m.shop.example",
                            "two.shop.example",
                            "one.shop.example",
                            "z.shop.example",
                        ])
                    })
                }),
            ],
        )
        .await;
        let turns = rig.trace.turns();
        let order: Vec<(u64, &str)> = turns.iter().map(|(_, r, n)| (*r, n.as_str())).collect();
        assert_eq!(
            order,
            [
                (1, "m.shop.example"),
                (1, "z.shop.example"),
                (1, "one.shop.example"),
                (1, "two.shop.example"),
            ]
        );
        assert!(!rig.memory.borrow().as_ref().unwrap().sched.in_a_round());
    }
);

clock_test!(
    tg75_a_round_longer_than_twelve_hours_gives_no_second_look,
    {
        let zone = "zone.op.example";
        let work: Vec<String> = (1..=156).map(|i| format!("w{i}.op.example")).collect();
        let rig = Rig::new(Cfg {
            dns: names(&[zone]),
            base: work.clone(),
            ..Cfg::default()
        })
        .zones(|_, _| (Duration::ZERO, Look::NotVisible))
        .orders(|_, _| (5 * MIN, Out::Good));
        rig.own(zone, "dns-01");
        rig.seed_dates(zone, 80 * 24 * HOUR, HOUR);
        for name in &work {
            rig.own(name, "http-01");
            rig.seed(name, Duration::ZERO);
        }
        rig.run(14 * HOUR, vec![]).await;
        let turns = rig.trace.turns();
        assert_eq!(turns.len(), 158);
        for (at, (when, round, _)) in turns[1..157].iter().enumerate() {
            assert_eq!((*when, *round), (FULL * at as u32, 1), "turn {at}");
        }
        assert_eq!(
            rig.trace.turns_of(zone),
            [(Duration::ZERO, 1), (13 * HOUR, 2)]
        );
        let looks = rig.trace.times(|what| matches!(what, What::Zone(_)));
        assert_eq!(looks, [Duration::ZERO, 13 * HOUR]);
    }
);

clock_test!(
    tg75_a_ten_minute_retry_that_ends_in_its_round_waits_for_the_next,
    {
        let d = "d.op.example";
        let work: Vec<String> = (1..=6).map(|i| format!("w{i}.op.example")).collect();
        let rig = Rig::new(Cfg {
            dns: names(&[d]),
            base: work.clone(),
            ..Cfg::default()
        })
        .zones(|_, _| (Duration::ZERO, Look::Error))
        .orders(|_, _| (5 * MIN, Out::Good));
        rig.own(d, "dns-01");
        rig.seed_dates(d, 80 * 24 * HOUR, HOUR);
        for name in &work {
            rig.own(name, "http-01");
            rig.seed(name, Duration::ZERO);
        }
        rig.run(35 * MIN, vec![]).await;
        assert_eq!(rig.trace.turns_of(d), [(Duration::ZERO, 1), (6 * FULL, 2)]);
    }
);

/// What ends the first turn of N: the lock is held for its five seconds.
fn held_at_first(rig: &Rig) -> Event {
    let held = Rc::new(RefCell::new(None));
    lock_until(rig, &held);
    event(LOCK_PATIENCE + Duration::from_millis(1), move |_| {
        drop(held.take())
    })
}

clock_test!(
    tg76_every_round_ends_in_its_bound_and_n_is_in_the_second_after_its_retry,
    {
        let n = "n.shop.example";
        let day = 24 * HOUR;
        let base: Vec<String> = (1..=6).map(|i| format!("b{i}.op.example")).collect();
        let mut requests = many("r", 15);
        requests.insert(0, n.into());
        let rig = Rig::new(cfg(&base, &requests)).orders(|name, _| {
            if name.starts_with("n.") {
                (5 * MIN, Out::Good)
            } else {
                (5 * MIN, Out::Fail(FailKind::CaError, None))
            }
        });
        let others: Vec<String> = base.iter().chain(&requests[1..]).cloned().collect();
        rig.own_all(&base, "http-01");
        rig.own_all(&requests[1..], "request");
        for name in &others {
            // Due from the first second after N's turn began.
            rig.seed_dates(name, 60 * day, 30 * day + SEC);
        }
        let unlock = held_at_first(&rig);
        rig.run(6 * HOUR, vec![unlock]).await;

        let turns = rig.trace.turns();
        assert_eq!((turns[0].0, turns[0].2.as_str()), (Duration::ZERO, n));
        // When each round began, from the choices.
        let mut rounds: Vec<(u64, At)> = Vec::new();
        for (at, round, _) in &turns {
            if rounds.last().is_none_or(|(last, _)| last != round) {
                rounds.push((*round, *at));
            }
        }
        for pair in rounds.windows(2) {
            let ((_, from), (_, to)) = (pair[0], pair[1]);
            assert!(to - from <= 132 * MIN, "a round from {from:?} to {to:?}");
        }
        let of_n = rig.trace.turns_of(n);
        assert_eq!(of_n[0], (Duration::ZERO, 1));
        let (again, round) = of_n[1];
        assert_eq!(round, 2, "one turn per round, and the next in the second");
        assert!(again <= 10 * MIN + 264 * MIN, "{again:?}");
        // Both sets of the 21 went before that choice.
        for round in [1, 2] {
            let ran: std::collections::HashSet<&String> = turns
                .iter()
                .filter(|(at, r, name)| *r == round && name != n && *at < again)
                .map(|(_, _, name)| name)
                .collect();
            assert_eq!(ran.len(), others.len(), "round {round}");
        }
        assert_eq!(rig.trace.attempts_of(n), [again]);
    }
);

clock_test!(
    tg77_the_name_after_n_has_its_turn_in_the_round_and_n_not_a_second,
    {
        let (n, x) = ("n.shop.example", "x.shop.example");
        let base = names(&["b1.op.example", "b2.op.example"]);
        let rig = Rig::new(cfg(&base, &names(&[n, x]))).orders(|_, _| (5 * MIN, Out::Good));
        rig.own_all(&base, "http-01");
        for name in &base {
            rig.seed(name, SEC);
        }
        let unlock = held_at_first(&rig);
        rig.run(3 * HOUR, vec![unlock]).await;
        let of_n = rig.trace.turns_of(n);
        let of_x = rig.trace.turns_of(x);
        assert_eq!(of_n[0], (Duration::ZERO, 1));
        assert_eq!(of_x[0].1, 1, "x has its turn in the first round");
        assert!(of_x[0].0 > 10 * MIN, "N's retry had ended by then");
        assert_eq!(of_n.iter().filter(|(_, round)| *round == 1).count(), 1);
        assert_eq!(of_n[1].1, 2, "and N its next one in the second");
        // Four names, so a round is at most four turns.
        assert!(of_n[1].0 <= 10 * MIN + 2 * 4 * FULL, "{of_n:?}");
        assert_eq!(rig.trace.attempts_of(n).len(), 1);
    }
);

// ── The findings of the first code review ────────────────────────────────────

clock_test!(
    tg54_a_place_and_a_wait_count_from_the_start_and_not_from_the_decision,
    {
        for step in ["claim", "attempt"] {
            let all = many("n", 12);
            let rig = Rig::new(cfg(&[], &all));
            // The first section takes twenty seconds at the disk.
            rig.trace.slow(step, 20 * SEC);
            rig.run(90 * MIN, vec![]).await;
            let orders = rig.trace.times(|what| matches!(what, What::Order(_)));
            assert_eq!(orders.len(), 12, "{step}");
            assert_eq!(orders[0], 20 * SEC, "{step}");
            for eleven in orders.windows(11) {
                let took = eleven[10] - eleven[0];
                assert!(took >= HOUR, "{step}: eleven orders in {took:?}");
            }
            within_a_minute(orders[10], HOUR + 20 * SEC);
            assert_eq!(
                rig.trace.attempts().iter().map(|a| a.0).collect::<Vec<_>>(),
                orders
            );
        }
    }
);

clock_test!(
    tg54_a_slow_start_leaves_the_whole_wait_on_disk_and_in_the_report,
    {
        // The same for a name of the base configuration.
        for (requested, name) in [(true, "n1.shop.example"), (false, "b.op.example")] {
            for step in ["claim", "attempt"] {
                let one = names(&[name]);
                let config = if requested {
                    cfg(&[], &one)
                } else {
                    cfg(&one, &[])
                };
                let rig =
                    Rig::new(config).orders(|_, _| (SEC, Out::Fail(FailKind::Validation, None)));
                rig.trace.slow(step, 20 * SEC);
                rig.run(30 * MIN, vec![]).await;
                let what = format!("{name}, {step}");
                let wait = rig.wait_of(name).unwrap();
                assert!(wait >= HOUR + 20 * SEC, "{what}: {wait:?}");
                assert!(wait <= HOUR + 40 * SEC, "{what}: {wait:?}");
                let until = rig.name_state(name).next_permitted_unix;
                assert_eq!(until, Some(rig.unix(wait)), "{what}");
                rig.run(90 * MIN, vec![]).await;
                assert_eq!(rig.trace.attempts_of(name)[1], wait, "{what}");
            }
        }
    }
);

// The CA is asked at a fraction of a second, and the disk crosses a second or
// takes long. Whatever it does, the record a restart finds when the order is
// sent lasts for the whole hour from there.
clock_test!(
    tg54_the_wait_on_disk_covers_an_hour_from_the_order_itself,
    {
        let ms = Duration::from_millis;
        for (requested, name) in [(true, "n1.shop.example"), (false, "d.op.example")] {
            for (first, disk) in [
                (0, vec![]),
                (0, vec![20 * SEC]),
                (900, vec![ms(200)]),
                (900, vec![ms(99)]),
                (950, vec![ms(100), ms(100)]),
                (300, vec![3 * SEC, 2 * SEC]),
            ] {
                let what = format!("{name}, {first} ms, {disk:?}");
                let one = names(&[name]);
                let config = Cfg {
                    dns: if requested { vec![] } else { one.clone() },
                    requests: if requested { one } else { vec![] },
                    ..Cfg::default()
                };
                let dir = tempfile::tempdir().unwrap();
                std::fs::create_dir_all(dir.path().join("acme/names")).unwrap();
                std::fs::write(dir.path().join("token"), "tok").unwrap();
                let whole = store::from_unix(store::unix_secs(SystemTime::now())).unwrap();
                let path = dir.path().join("acme");
                let found: Rc<RefCell<Option<AttemptRead>>> = Default::default();
                let seen = Rc::clone(&found);
                let rig = Rig::over(dir, config, whole + ms(first)).orders(move |name, _| {
                    *seen.borrow_mut() = Some(store::read_attempt(&path, name));
                    (HOUR, Out::Good)
                });
                for takes in &disk {
                    rig.trace.slow("attempt", *takes);
                }
                // The process ends with the order open.
                let took: Duration = disk.iter().sum();
                rig.run(took + SEC, vec![]).await;
                let sent = rig.trace.times(|w| matches!(w, What::Order(_)));
                assert_eq!(sent, [took], "{what}");
                let Some(AttemptRead::Present(record)) = found.take() else {
                    panic!("{what}: no record")
                };
                let until = store::from_unix(record.next_permitted_unix).unwrap();
                let sent = rig.wall + sent[0];
                let left = until.duration_since(sent).unwrap();
                assert!(left >= HOUR, "{what}: {left:?}");
                let most = HOUR + SEC + disk.first().copied().unwrap_or_default();
                assert!(left < most, "{what}: {left:?}");
                assert_eq!(record.backoff_secs, 3600, "{what}");

                let next = rig.restarted();
                next.run(2 * HOUR, vec![]).await;
                let again = next.wall + next.trace.attempts_of(name)[0];
                let gap = again.duration_since(sent).unwrap();
                assert!(gap >= HOUR, "{what}: the next one after {gap:?}");
                within_a_minute(gap, HOUR);
            }
        }
    }
);

// The record is on the disk and lasts long enough. Then the gateway is held up
// into the next second before the order goes out. The start is the instant the
// record is held against, so a restart waits a whole hour from the order.
clock_test!(
    tg54_a_pause_between_the_record_and_the_start_is_not_taken_from_the_hour,
    {
        let ms = Duration::from_millis;
        let name = "d.op.example";
        for pauses in [vec![ms(21)], vec![ms(21), ms(1500)]] {
            let dir = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(dir.path().join("acme/names")).unwrap();
            std::fs::write(dir.path().join("token"), "tok").unwrap();
            let whole = store::from_unix(store::unix_secs(SystemTime::now())).unwrap();
            let config = Cfg {
                dns: names(&[name]),
                ..Cfg::default()
            };
            let path = dir.path().join("acme");
            let found: Rc<RefCell<Option<AttemptRead>>> = Default::default();
            let seen = Rc::clone(&found);
            let rig = Rig::over(dir, config, whole + ms(999)).orders(move |name, _| {
                *seen.borrow_mut() = Some(store::read_attempt(&path, name));
                (HOUR, Out::Good)
            });
            for pause in &pauses {
                rig.trace.slow("written", *pause);
            }
            rig.run(4 * SEC, vec![]).await;
            let total: Duration = pauses.iter().sum();
            let sent = rig.trace.times(|w| matches!(w, What::Order(_)));
            assert_eq!(sent, [total], "{pauses:?}");
            assert_eq!(rig.trace.attempts_of(name), [total], "{pauses:?}");
            let Some(AttemptRead::Present(record)) = found.take() else {
                panic!("no record")
            };
            let start = rig.wall + total;
            let until = store::from_unix(record.next_permitted_unix).unwrap();
            assert!(until >= start + HOUR, "{pauses:?}");
            assert_eq!(record.backoff_secs, 3600);
            // The process ends with the order open.
            let next = rig.restarted();
            next.run(2 * HOUR, vec![]).await;
            let again = next.wall + next.trace.attempts_of(name)[0];
            assert!(again >= start + HOUR, "{pauses:?}");
            within_a_minute(again.duration_since(start).unwrap(), HOUR);
        }
        // Three pauses that grow end the turn, and it takes no place.
        let all = many("n", 1);
        let rig = Rig::new(cfg(&[], &all));
        for pause in [2 * SEC, 5 * SEC, 9 * SEC] {
            rig.trace.slow("written", pause);
        }
        rig.run(MIN, vec![]).await;
        assert!(rig.trace.attempts().is_empty());
        assert!(rig.trace.times(|w| matches!(w, What::Order(_))).is_empty());
        assert!(rig.state().places.is_empty());
        assert_eq!(rig.state().attempt_seq, 0);
        assert_eq!(rig.name_state(&all[0]).last_attempt.unwrap().seq, None);
    }
);

// No CA has failed when no order was sent. A pinned name whose record the disk
// is too slow for has its next turn after the wait it had before, at least an
// hour, however often that happens, and the names after it have theirs.
clock_test!(tg54_a_turn_that_sent_nothing_does_not_double_the_wait, {
    let [slow, well] = ["a.op.example", "b.op.example"];
    let disk = [2 * SEC, 5 * SEC, 9 * SEC];
    // What the name had before: nothing, or four hours after three failures.
    // Then what it waits after a turn without an order, and after a failure.
    for (before, waits, failed) in [(0, HOUR, HOUR), (4, 4 * HOUR, 8 * HOUR)] {
        let rig = Rig::new(Cfg {
            dns: names(&[slow, well]),
            ..Cfg::default()
        })
        .orders(|name, _| match name {
            "a.op.example" => (Duration::ZERO, Out::Fail(FailKind::Validation, None)),
            _ => (Duration::ZERO, Out::Good),
        });
        if before > 0 {
            let record = AttemptRecord {
                next_permitted_unix: rig.unix(Duration::ZERO) - 60,
                backoff_secs: before * 3600,
            };
            std::fs::create_dir_all(rig.acme().join("names").join(slow)).unwrap();
            store::write_attempt(&rig.acme(), slow, &record).unwrap();
        }
        let plant = move |rig: &Rig| disk.map(|takes| rig.trace.slow("attempt", takes));
        plant(&rig);
        let kept = move |rig: &Rig| match store::read_attempt(&rig.acme(), slow) {
            AttemptRead::Present(record) => record.backoff_secs,
            other => panic!("{other:?}"),
        };
        rig.run(
            waits + MIN,
            vec![event(MIN, move |rig| {
                // The other name was ordered in the same round.
                assert_eq!(rig.trace.attempts_of(well), [16 * SEC]);
                assert!(rig.trace.attempts_of(slow).is_empty());
                within_a_minute(rig.wait_of(slow).unwrap(), waits);
                assert_eq!(kept(rig), before * 3600);
                plant(rig);
            })],
        )
        .await;
        // The second one in a row.
        assert_eq!(rig.trace.turns_of(slow).len(), 2);
        assert!(rig.trace.attempts_of(slow).is_empty());
        let second = rig.trace.turns_of(slow)[1].0;
        within_a_minute(second, waits);
        let wait = rig.wait_of(slow).unwrap();
        within_a_minute(wait - second, waits);
        assert_eq!(kept(&rig), before * 3600);
        // The third is sent and fails, and that one counts.
        rig.run(wait + MIN, vec![]).await;
        assert_eq!(rig.trace.attempts_of(slow), [wait]);
        within_a_minute(rig.wait_of(slow).unwrap() - wait, failed);
        assert_eq!(kept(&rig), failed.as_secs());
    }
});

clock_test!(tg54_no_order_is_sent_that_the_disk_cannot_keep_up_with, {
    let all = many("n", 1);
    let rig = Rig::new(cfg(&[], &all));
    // Each write takes longer than the one before showed.
    for takes in [2 * SEC, 5 * SEC, 9 * SEC] {
        rig.trace.slow("attempt", takes);
    }
    rig.run(30 * MIN, vec![]).await;
    assert!(rig.trace.attempts().is_empty());
    assert!(rig.trace.times(|w| matches!(w, What::Order(_))).is_empty());
    let last = rig.name_state(&all[0]).last_attempt.unwrap();
    assert_eq!((last.state, last.kind), ("failed", Some(FailKind::Store)));
    assert_eq!(last.seq, None);
    assert!(rig.state().places.is_empty());
    // One that is slow all the time is allowed for after the first write.
    let steady = Rig::new(cfg(&[], &all));
    for _ in 0..3 {
        steady.trace.slow("attempt", 3 * SEC);
    }
    steady.run(MIN, vec![]).await;
    assert_eq!(steady.trace.attempts_of(&all[0]), [6 * SEC]);
    // What the disk has counts, and then the name has its turn.
    let wait = rig.wait_of(&all[0]).unwrap();
    assert!(wait >= HOUR);
    rig.run(3 * HOUR, vec![]).await;
    assert_eq!(rig.trace.attempts_of(&all[0]), [wait]);
});

clock_test!(
    tg59_a_wait_that_was_not_written_lasts_to_its_last_fraction_of_a_second,
    {
        let name = "n1.shop.example";
        let ms = Duration::from_millis;
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("acme/names")).unwrap();
        let whole = store::from_unix(store::unix_secs(SystemTime::now())).unwrap();
        // The hint comes at second 0.9 and ends at 10800.9. The record says
        // 10801, and the disk does not take it.
        let rig = Rig::over(dir, cfg(&[], &many("n", 1)), whole + ms(900)).orders(|_, nth| {
            if nth > 0 {
                return (Duration::ZERO, Out::Good);
            }
            store::fault::plant("rename", "attempt.json");
            let out = Out::Fail(FailKind::RateLimited, Some(3 * HOUR));
            (Duration::ZERO, out)
        });
        // Second 10800.1 is this long after the start.
        let late = 3 * HOUR - ms(800);
        rig.run(
            4 * HOUR,
            vec![
                event(late - ms(10), |rig| {
                    assert_eq!(rig.trace.attempts_of(name).len(), 1);
                    store::fault::clear();
                }),
                event(late, |rig| rig.reload(|_| {})),
            ],
        )
        .await;
        store::fault::clear();
        let second = rig.trace.attempts_of(name)[1];
        assert!(second >= 3 * HOUR, "{second:?}");
        within_a_minute(second, 3 * HOUR);
    }
);

clock_test!(tg59_a_retry_after_counts_from_when_its_header_came, {
    let name = "n1.shop.example";
    // The headers take three minutes. The rest never comes, or comes at once.
    for out in [Out::Good, Out::Fail(FailKind::RateLimited, Some(3 * HOUR))] {
        let stalled = matches!(out, Out::Good);
        let rig = Rig::new(cfg(&[], &many("n", 1)))
            .orders(move |_, nth| match nth {
                0 if stalled => (HOUR, out),
                0 => (3 * MIN, out),
                _ => (3 * MIN, Out::Good),
            })
            .hints(|name, nth| vec![3 * HOUR; usize::from(!name.is_empty() && nth == 0)]);
        rig.net.headers_after.set(3 * MIN);
        rig.run(2 * HOUR, vec![]).await;
        assert_eq!(rig.wait_of(name), Some(3 * HOUR + 3 * MIN), "{stalled}");
        rig.run(4 * HOUR, vec![]).await;
        let second = rig.trace.attempts_of(name)[1];
        assert_eq!(second, 3 * HOUR + 3 * MIN, "{stalled}");
    }
});

clock_test!(
    tg72_a_turn_for_a_request_never_becomes_an_order_of_the_base_configuration,
    {
        let name = "p.op.example";
        let one = names(&[name]);
        let rig = Rig::new(cfg(&[], &one))
            .accounts(|_| (MIN, None))
            .orders(|_, _| (2 * MIN, Out::Good));
        rig.own(name, "request");
        rig.seed(name, Duration::ZERO);
        let by = |rig: &Rig| {
            let state = rig.state();
            let turn = state.running.as_ref()?;
            Some(serde_json::to_value(turn.declaration.declared_by).unwrap())
        };
        let word = |rig: &Rig| store::read_authority(&rig.acme(), name);
        rig.run(
            10 * MIN,
            vec![
                event(30 * SEC, move |rig| {
                    assert_eq!(by(rig).unwrap(), "request");
                    rig.reload(|cfg| cfg.base = cfg.requests.clone());
                }),
                event(50 * SEC, move |rig| {
                    // The base configuration has the name, and the turn is
                    // still the request's.
                    assert_eq!(by(rig).unwrap(), "request");
                    assert_eq!(word(rig), AuthorityRead::Word(Authority::Request));
                }),
                event(90 * SEC, move |rig| {
                    // That turn ended without an order. This is another one.
                    assert_eq!(rig.trace.turns_of(name).len(), 2);
                    assert_eq!(rig.trace.attempts_of(name), [MIN]);
                    assert_eq!(by(rig).unwrap(), "domain");
                    assert_eq!(word(rig), AuthorityRead::Word(Authority::Http01));
                    rig.reload(|cfg| {
                        cfg.base.clear();
                        cfg.requests.clear();
                    });
                }),
                event(2 * MIN, move |rig| {
                    // Nothing declares the name, and its order still shows.
                    assert!(rig.state().requests.names().is_empty());
                    assert!(rig.state().declared.get(name).is_none());
                    assert_eq!(by(rig).unwrap(), "domain");
                }),
                event(4 * MIN, move |rig| {
                    assert_eq!(by(rig), None);
                    assert!(!rig.state().names.contains_key(name));
                }),
            ],
        )
        .await;
        let last = rig.trace.attempts_of(name);
        assert_eq!(last.len(), 1, "nothing was ordered after the withdrawal");
    }
);

clock_test!(
    tg72_a_turn_goes_on_when_the_base_configuration_changes_the_method,
    {
        let name = "p.op.example";
        let one = names(&[name]);
        let rig = Rig::new(cfg(&one, &[]))
            .accounts(|_| (MIN, None))
            .orders(|_, _| (2 * MIN, Out::Good));
        rig.run(
            90 * SEC,
            vec![event(30 * SEC, |rig| {
                rig.reload(|cfg| cfg.dns = std::mem::take(&mut cfg.base))
            })],
        )
        .await;
        assert_eq!(rig.trace.turns_of(name).len(), 1);
        assert_eq!(rig.trace.attempts_of(name), [MIN]);
        let state = rig.state();
        let turn = state.running.as_ref().unwrap();
        assert_eq!(turn.declaration.issuer, Some(Issuer::Dns01));
    }
);

clock_test!(
    tg72_an_order_is_reported_under_the_declaration_it_was_started_for,
    {
        let name = "p.op.example";
        let one = names(&[name]);
        // Declared by the base configuration and requested: the base wins.
        let rig = Rig::new(Cfg {
            base: one.clone(),
            requests: one.clone(),
            ..Cfg::default()
        })
        .accounts(|_| (MIN, None))
        .orders(|_, _| (2 * MIN, Out::Good));
        rig.own(name, "request");
        let by = |rig: &Rig| {
            let state = rig.state();
            let turn = state.running.as_ref().expect("a turn is going on");
            assert_eq!(turn.name, "p.op.example");
            serde_json::to_value(turn.declaration.declared_by).unwrap()
        };
        let orders = |rig: &Rig| rig.trace.times(|w| matches!(w, What::Order(_))).len();
        rig.run(
            10 * MIN,
            vec![
                event(30 * SEC, move |rig| {
                    assert_eq!(by(rig), "domain");
                    rig.reload(|cfg| cfg.base.clear());
                }),
                event(50 * SEC, move |rig| {
                    // The turn is still the base configuration's.
                    assert_eq!(by(rig), "domain");
                    assert_eq!(rig.trace.turns_of(name).len(), 1);
                }),
                event(90 * SEC, move |rig| {
                    // That turn ended without an order. This is another one,
                    // and its order is open, for the request.
                    assert_eq!(rig.trace.turns_of(name).len(), 2);
                    assert_eq!(rig.trace.attempts_of(name), [MIN]);
                    assert_eq!(orders(rig), 1);
                    assert_eq!(by(rig), "request");
                    rig.reload(|cfg| cfg.requests.clear());
                }),
                event(2 * MIN, move |rig| {
                    // Withdrawn, and the order still shows until it ends.
                    assert!(rig.state().requests.names().is_empty());
                    assert_eq!(by(rig), "request");
                    let last = rig.state().names[name].last_attempt.unwrap();
                    assert_eq!(last.state, "running");
                }),
                event(4 * MIN, move |rig| {
                    assert_eq!(rig.state().running, None);
                    assert!(!rig.state().names.contains_key(name));
                }),
            ],
        )
        .await;
        assert_eq!(orders(&rig), 1);
        assert!(
            !store::bundle_path(&rig.acme(), name).exists(),
            "superseded"
        );
    }
);

clock_test!(
    tg46_an_order_is_superseded_when_acme_goes_off_and_the_name_goes_too,
    {
        let name = "b.op.example";
        for removed in [false, true] {
            let rig = Rig::new(cfg(&names(&[name]), &[])).orders(|_, _| (2 * MIN, Out::Good));
            rig.own(name, "http-01");
            rig.seed(name, Duration::ZERO);
            let path = store::bundle_path(&rig.acme(), name);
            let before = std::fs::read(&path).unwrap();
            rig.run(
                5 * MIN,
                vec![event(MIN, move |rig| {
                    rig.reload(|cfg| {
                        cfg.off = true;
                        if removed {
                            cfg.base.clear();
                        }
                    })
                })],
            )
            .await;
            assert_eq!(rig.trace.attempts_of(name).len(), 1);
            let kept = std::fs::read(&path).unwrap() == before;
            assert_eq!(kept, removed, "removed: {removed}");
        }
    }
);

clock_test!(tg47_a_lock_that_comes_free_too_late_is_not_taken, {
    let dir = tempfile::tempdir().unwrap();
    // Free, and there is no time left.
    assert!(store_lock(dir.path(), Instant::now()).await.is_err());
    // It comes free while the waiter is asleep, and the waiter wakes after the
    // end of its time.
    let held = StoreLock::try_take(dir.path()).unwrap().unwrap();
    let until = Instant::now() + 5 * SEC;
    let (taken, ()) = tokio::join!(store_lock(dir.path(), until), async {
        tokio::task::yield_now().await;
        drop(held);
        tokio::time::advance(6 * SEC).await;
    });
    assert!(taken.is_err());
    // Nobody holds it now, and in time it is taken.
    let until = Instant::now() + 5 * SEC;
    assert!(store_lock(dir.path(), until).await.is_ok());
});

clock_test!(tg17_a_link_to_a_word_blocks_every_issuer, {
    let name = "x.op.example";
    for (requested, word) in [(true, "request"), (false, "http-01")] {
        for dangling in [false, true] {
            let one = names(&[name]);
            let rig = Rig::new(if requested {
                cfg(&[], &one)
            } else {
                cfg(&one, &[])
            });
            let outside = rig.dir.path().join("word");
            if !dangling {
                std::fs::write(&outside, format!("{word}\n")).unwrap();
            }
            let path = store::authority_path(&rig.acme(), name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(&outside, &path).unwrap();
            rig.run(HOUR, vec![]).await;
            assert_eq!(rig.name_state(name).state, "blocked", "{word} {dangling}");
            assert!(rig.trace.attempts().is_empty());
            assert!(path.is_symlink(), "and it is left as it was");
        }
    }
});

clock_test!(
    tg69_the_clean_up_looks_for_a_missing_token_as_seldom_as_a_turn,
    {
        // A name that fails and comes back gives many passes, and each one
        // finds the record that was left behind.
        let all = many("n", 1);
        let rig =
            Rig::new(cfg(&[], &all)).orders(|_, _| (SEC, Out::Fail(FailKind::Validation, None)));
        std::fs::remove_file(rig.dir.path().join("token")).unwrap();
        rig.own("n1.shop.example", "request");
        let left = TxtId {
            zone: "z".into(),
            id: "rec1".into(),
        };
        store::write_txt_ids(&rig.acme(), "n1.shop.example", &[left]).unwrap();
        rig.run(30 * HOUR, vec![event(5 * HOUR, |rig| rig.reload(|_| {}))])
            .await;
        assert!(rig.trace.attempts().len() > 3);
        let reads = rig.trace.times(|what| *what == What::Token("cleanup"));
        assert_eq!(reads.len(), 3, "{reads:?}");
        assert_eq!(reads[0], Duration::ZERO);
        within_a_minute(reads[1], 5 * HOUR);
        assert!(reads[2] >= 17 * HOUR, "{reads:?}");
    }
);

clock_test!(tg69_the_issuer_reads_nothing_while_acme_is_off, {
    let base = names(&["b.op.example"]);
    let requests = many("n", 2);
    let rig = Rig::new(Cfg {
        off: true,
        ..cfg(&base, &requests)
    });
    rig.seed("b.op.example", Duration::ZERO);
    let looks = store::fault::looks();
    rig.run(
        30 * HOUR,
        vec![event(HOUR, |rig| {
            rig.reload(|cfg| cfg.requests.truncate(1));
        })],
    )
    .await;
    assert_eq!(store::fault::looks(), looks, "the store was looked at");
    assert_eq!(rig.state().names.len(), 2);
    assert_eq!(rig.state().running, None);
    // Turned on, it works again.
    rig.run(
        31 * HOUR,
        vec![event(30 * HOUR + SEC, |rig| {
            rig.reload(|cfg| cfg.off = false);
        })],
    )
    .await;
    assert!(store::fault::looks() > looks);
    assert_eq!(rig.trace.attempts().len(), 2);
});

clock_test!(tg37_an_attempt_ends_in_the_second_it_ended, {
    let all = many("n", 3);
    let rig = Rig::new(cfg(&[], &all)).orders(|name, _| {
        let takes = if name.starts_with("n1.") {
            90 * SEC
        } else {
            Duration::ZERO
        };
        (takes, Out::Fail(FailKind::Validation, None))
    });
    rig.run(5 * MIN, vec![]).await;
    for (name, seq) in all.iter().zip(1..) {
        let last = rig.name_state(name).last_attempt.unwrap();
        // The second and the third were refused in one second.
        assert_eq!(last.ended_unix, Some(rig.unix(90 * SEC)), "{name}");
        assert_eq!(last.seq, Some(seq));
    }
});

fn made_for(names: &[&str], from: SystemTime, to: SystemTime, key: &rcgen::KeyPair) -> String {
    let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
    let mut params = rcgen::CertificateParams::new(names).unwrap();
    params.not_before = from.into();
    params.not_after = to.into();
    params.self_signed(key).unwrap().pem()
}

/// The same faulty answers for the two kinds of an HTTP-01 name. The word for
/// what produced the certificate stays with it too.
type Answer = (&'static str, fn(&str, SystemTime) -> Vec<u8>);
const BAD_ANSWERS: [Answer; 11] = [
    // The one in place has ten days left.
    ("the same end", |name, now| {
        made(name, now - HOUR, now + 10 * DAY)
    }),
    ("a key and no certificate", |_, _| {
        let key = rcgen::KeyPair::generate().unwrap();
        key.serialize_pem().into_bytes()
    }),
    ("another key", |name, now| {
        let (one, two) = (rcgen::KeyPair::generate(), rcgen::KeyPair::generate());
        let cert = made_for(&[name], now - HOUR, now + 90 * DAY, &one.unwrap());
        format!("{}{cert}", two.unwrap().serialize_pem()).into_bytes()
    }),
    ("another name", |_, now| {
        made("other.example", now - HOUR, now + 90 * DAY)
    }),
    ("one name more", |name, now| {
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = made_for(&[name, "other.example"], now - HOUR, now + 90 * DAY, &key);
        format!("{}{cert}", key.serialize_pem()).into_bytes()
    }),
    ("no name", |_, now| {
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = made_for(&[], now - HOUR, now + 90 * DAY, &key);
        format!("{}{cert}", key.serialize_pem()).into_bytes()
    }),
    ("a start in the future", |name, now| {
        made(name, now + HOUR, now + 90 * DAY)
    }),
    ("an earlier end", |name, now| {
        made(name, now - HOUR, now + DAY)
    }),
    ("an end in the past", |name, now| {
        made(name, now - 2 * HOUR, now - HOUR)
    }),
    ("cut off", |name, now| {
        let whole = made(name, now - HOUR, now + 90 * DAY);
        whole[..whole.len() - 200].to_vec()
    }),
    ("more than is read back", |name, now| {
        let mut whole = made(name, now - HOUR, now + 90 * DAY);
        whole.resize(crate::files::MAX_PEM as usize + 1, b'\n');
        whole
    }),
];

clock_test!(tg03_no_faulty_answer_replaces_an_http01_certificate, {
    for (what, answer) in BAD_ANSWERS {
        let all = names(&["b.op.example", "r.shop.example"]);
        let rig = Rig::new(cfg(&all[..1], &all[1..]))
            .orders(move |_, _| (Duration::ZERO, Out::Made(answer)));
        rig.own(&all[0], "http-01");
        rig.own(&all[1], "request");
        let mut before = Vec::new();
        for name in &all {
            rig.seed_dates(name, 80 * DAY, 10 * DAY);
            before.push(std::fs::read(store::bundle_path(&rig.acme(), name)).unwrap());
        }
        rig.run(MIN, vec![]).await;
        for (name, before) in all.iter().zip(before) {
            let last = rig.name_state(name).last_attempt.unwrap();
            assert_eq!((last.state, last.kind), ("failed", Some(FailKind::Store)));
            let now = std::fs::read(store::bundle_path(&rig.acme(), name)).unwrap();
            assert!(now == before, "{what}: {name} was replaced");
            assert!(rig.wait_of(name) >= Some(HOUR), "{what}: {name}");
        }
    }
});

clock_test!(
    tg03_the_certificate_that_is_served_counts_when_its_file_is_unusable,
    {
        let name = "b.op.example";
        let build = |left: Duration, answer: fn(&str, SystemTime) -> Vec<u8>| {
            let rig =
                Rig::new(cfg(&names(&[name]), &[])).orders(move |_, _| (SEC, Out::Made(answer)));
            rig.own(name, "http-01");
            rig.serve(name, &made(name, rig.wall - 60 * DAY, rig.wall + left));
            let path = store::bundle_path(&rig.acme(), name);
            std::fs::write(path, vec![b'x'; crate::files::MAX_PEM as usize + 1]).unwrap();
            rig
        };
        let size = |rig: &Rig| std::fs::metadata(store::bundle_path(&rig.acme(), name)).unwrap();
        // It is good for another sixty days: nothing is due.
        let rig = build(60 * DAY, |name, now| made(name, now - HOUR, now + 90 * DAY));
        rig.run(DAY, vec![]).await;
        assert_eq!(rig.name_state(name).state, "ok");
        assert!(rig.trace.attempts().is_empty());
        // It is due, and what the CA sends ends earlier.
        let rig = build(20 * DAY, |name, now| made(name, now - HOUR, now + 10 * DAY));
        rig.run(MIN, vec![]).await;
        assert_eq!(rig.trace.attempts().len(), 1);
        let last = rig.name_state(name).last_attempt.unwrap();
        assert_eq!((last.state, last.kind), ("failed", Some(FailKind::Store)));
        assert_eq!(size(&rig).len(), crate::files::MAX_PEM + 1);
        // One that ends later takes its place.
        let rig = build(20 * DAY, |name, now| made(name, now - HOUR, now + 90 * DAY));
        rig.run(MIN, vec![]).await;
        assert_eq!(rig.name_state(name).last_attempt.unwrap().state, "stored");
        assert!(size(&rig).len() < 10_000);
        // Without one that is served, such a file is no certificate at all.
        let rig = build(60 * DAY, |name, now| made(name, now - HOUR, now + 90 * DAY));
        rig.shared.served.store(Default::default());
        rig.run(MIN, vec![]).await;
        assert_eq!(rig.name_state(name).last_attempt.unwrap().state, "stored");
    }
);

// ── What the end of a claim rests on (D4, tasks G14 and TG78) ────────────────

const N: &str = "n.op.example";

/// N is due, requested, and declared by the apex.
fn owned_twice() -> Cfg {
    cfg(&names(&[N]), &names(&[N]))
}

clock_test!(tg78_a_choice_under_a_kept_declaration_begins_and_shows, {
    let rig = Rig::new(owned_twice())
        .orders(|_, _| (2 * MIN, Out::Good))
        .watched();
    // The first choice is held over the hand-over, the second one after it.
    rig.trace.slow("chosen", MIN);
    rig.trace.slow("chosen", MIN);
    rig.run(
        10 * MIN,
        vec![
            event(30 * SEC, |rig| {
                rig.reload(|cfg| {
                    cfg.requests.clear();
                    cfg.write = 7;
                })
            }),
            event(90 * SEC, |rig| {
                // The answer that has to release nothing: the new bytes, and
                // an idle entry, while the choice is made already.
                assert_eq!(rig.trace.turns_of(N).len(), 2);
                let force = &rig.answer(rig.state())["requests"]["in_force"];
                assert_eq!(force["sha256"], digest_of(7));
                assert_eq!(rig.entry(N), "domain http-01 due");
                rig.untouched(N);
            }),
            event(3 * MIN, |rig| {
                assert_eq!(rig.trace.began_of(N), [2 * MIN]);
                assert_eq!(rig.trace.attempts_of(N), [2 * MIN]);
                assert_eq!(rig.entry(N), "domain http-01 running");
            }),
        ],
    )
    .await;
    let story = rig.story(N);
    let words = ["due", "running", "ok"].map(|state| format!("domain http-01 {state}"));
    assert_eq!(story, words);
});

clock_test!(tg78_a_choice_begins_nothing_once_the_declaration_is_gone, {
    let rig = Rig::new(owned_twice()).watched();
    rig.trace.slow("chosen", MIN);
    rig.run(
        3 * HOUR,
        vec![
            event(30 * SEC, |rig| {
                rig.reload(|cfg| {
                    cfg.base.clear();
                    cfg.requests.clear();
                    cfg.write = 7;
                })
            }),
            event(45 * SEC, |rig| assert_eq!(rig.entry(N), "-")),
        ],
    )
    .await;
    rig.untouched(N);
    assert_eq!(rig.story(N), ["domain http-01 due", "-"]);
});

clock_test!(tg78_a_turn_shows_until_it_ends_without_a_declaration, {
    let rig = Rig::new(cfg(&names(&[N]), &[]))
        .orders(|_, _| (2 * MIN, Out::Good))
        .watched();
    rig.run(
        10 * MIN,
        vec![
            event(MIN, |rig| rig.reload(|cfg| cfg.base.clear())),
            event(2 * MIN - SEC, |rig| {
                assert!(rig.state().declared.get(N).is_none());
                assert_eq!(rig.entry(N), "domain http-01 running");
            }),
            event(2 * MIN + SEC, |rig| assert_eq!(rig.entry(N), "-")),
        ],
    )
    .await;
    assert_eq!(
        rig.story(N),
        ["domain http-01 due", "domain http-01 running", "-"]
    );
    assert_eq!(rig.trace.began_of(N).len(), 1);
    assert!(!store::bundle_path(&rig.acme(), N).exists());
    let memory = rig.memory.borrow();
    assert_eq!(memory.as_ref().unwrap().states[N], "superseded");
});

clock_test!(
    tg78_a_stale_choice_begins_nothing_though_the_name_is_declared,
    {
        let rig = Rig::new(owned_twice())
            .orders(|_, _| (2 * MIN, Out::Good))
            .watched();
        rig.trace.slow("chosen", MIN);
        rig.trace.slow("chosen", MIN);
        rig.run(
            10 * MIN,
            vec![
                // The same names, in another write of the file.
                event(30 * SEC, |rig| rig.reload(|cfg| cfg.write = 7)),
                event(90 * SEC, |rig| {
                    // The first choice went on at 60 seconds. This is the second.
                    assert_eq!(rig.trace.turns_of(N).len(), 2);
                    rig.untouched(N);
                    assert_eq!(rig.entry(N), "domain http-01 due");
                }),
            ],
        )
        .await;
        assert_eq!(rig.trace.began_of(N), [2 * MIN]);
        assert_eq!(rig.trace.attempts_of(N), [2 * MIN]);
        rig.story(N);
    }
);

clock_test!(tg78_a_turn_shows_through_a_change_of_its_method, {
    let rig = Rig::new(Cfg {
        base: names(&[N]),
        no_pin: true,
        ..Cfg::default()
    })
    .accounts(|_| (MIN, None))
    .zones(|_, _| (MIN, Look::Seen))
    .orders(|_, _| (2 * MIN, Out::Good))
    .watched();
    rig.run(
        10 * MIN,
        vec![
            event(30 * SEC, |rig| rig.reload(|cfg| cfg.dns_apex = true)),
            event(90 * SEC, |rig| {
                // The same turn, and it is in its preparation for DNS-01.
                assert_eq!(rig.trace.began_of(N), [Duration::ZERO]);
                let zones = rig.trace.times(|what| matches!(what, What::Zone(_)));
                assert_eq!(zones, [MIN]);
                assert!(rig.trace.attempts().is_empty());
                assert!(rig.entry(N).ends_with(" running"));
            }),
            event(3 * MIN, |rig| {
                assert_eq!(rig.trace.attempts_of(N), [2 * MIN]);
                assert_eq!(rig.entry(N), "domain dns-01 running");
                rig.reload(|cfg| cfg.base.clear());
            }),
            event(4 * MIN - SEC, |rig| {
                assert_eq!(rig.entry(N), "domain dns-01 running")
            }),
        ],
    )
    .await;
    assert_eq!(
        rig.story(N),
        [
            "domain http-01 due",
            "domain http-01 running",
            "domain dns-01 running",
            "-"
        ]
    );
    assert_eq!(rig.trace.began_of(N).len(), 1);
    assert!(!store::bundle_path(&rig.acme(), N).exists());
});

clock_test!(tg78_a_record_on_disk_is_no_reason_for_a_turn, {
    // The process ends with the order open, and the next one starts on the
    // files of the withdrawal.
    let rig = Rig::new(owned_twice()).orders(|_, _| (HOUR, Out::Good));
    rig.run(MIN, vec![]).await;
    assert_eq!(rig.trace.attempts_of(N).len(), 1);
    *rig.cfg.borrow_mut() = Cfg {
        write: 7,
        ..Cfg::default()
    };
    let next = rig.restarted().watched();
    let wait = next.wait_of(N).unwrap();
    assert!(wait > 50 * MIN);
    next.run(wait + 13 * HOUR, vec![]).await;
    assert!(next.trace.choices().len() > 1, "a pass after the wait");
    assert!(next.trace.turns_of(N).is_empty());
    assert!(next.trace.began_of(N).is_empty());
    let network = |what: &What| matches!(what, What::Account | What::Zone(_) | What::Order(_));
    assert!(next.trace.times(network).is_empty());
    assert_eq!(next.story(N), ["-"]);
});

// The other ways a turn can come late: the account waits, the allowance is
// used up, the issuer itself was started again. None of them keeps a name that
// nothing declares any more.
clock_test!(tg78_nothing_that_waited_starts_for_a_name_that_is_gone, {
    let hour = |_| (Duration::ZERO, Some((FailKind::RateLimited, true, None)));
    let rig = Rig::new(cfg(&names(&[N]), &[])).accounts(hour).watched();
    rig.run(
        6 * HOUR,
        vec![event(30 * MIN, |rig| {
            assert!(rig.state().account.is_some());
            rig.reload(|cfg| cfg.base.clear());
        })],
    )
    .await;
    assert_eq!(rig.trace.began_of(N).len(), 1);
    assert_eq!(rig.story(N).last().unwrap(), "-");

    let mut requests = many("n", PLACES);
    requests.push(N.into());
    let rig = Rig::new(cfg(&[], &requests));
    rig.run(
        3 * HOUR,
        vec![event(30 * MIN, |rig| {
            assert_eq!(rig.name_state(N).state, "deferred");
            rig.reload(|cfg| drop(cfg.requests.pop()));
        })],
    )
    .await;
    assert_eq!(rig.trace.attempts().len(), PLACES);
    assert!(rig.trace.turns_of(N).is_empty());

    // The loop is dropped in the middle of an order, as after a panic, and
    // the declaration goes away before it is up again.
    let rig = Rig::new(cfg(&names(&[N]), &[]))
        .orders(|_, _| (2 * MIN, Out::Good))
        .watched();
    rig.run(MIN, vec![]).await;
    rig.reload(|cfg| cfg.base.clear());
    assert_eq!(rig.entry(N), "domain http-01 running");
    rig.run(5 * HOUR, vec![]).await;
    assert_eq!(rig.trace.began_of(N).len(), 1);
    assert_eq!(rig.entry(N), "-");
});

// Three writes were too slow, and before the record is put right the process
// ends, or the disk refuses it. The record that stays is a failed attempt's:
// the wait is the one it says, and the attempt after it backs off once more.
clock_test!(tg54_a_wait_that_was_not_put_right_counts_as_one_failure, {
    let name = "a.op.example";
    for killed in [true, false] {
        let rig = Rig::new(Cfg {
            dns: names(&[name]),
            ..Cfg::default()
        });
        for takes in [2 * SEC, 5 * SEC, 9 * SEC] {
            rig.trace.slow("written", takes);
        }
        let rig = if killed {
            rig.run(15 * SEC, vec![]).await;
            rig.restarted()
        } else {
            let refuse = |_: &Rig| store::fault::plant_once("rename", "attempt.json");
            rig.run(MIN, vec![event(15 * SEC, refuse)]).await;
            assert_eq!(store::fault::left(), 0);
            rig
        };
        assert!(rig.trace.attempts().is_empty());
        let AttemptRead::Present(record) = store::read_attempt(&rig.acme(), name) else {
            panic!("no record")
        };
        assert_eq!(record.backoff_secs, 3600, "killed: {killed}");
        let wait = rig.wait_of(name).unwrap();
        within_a_minute(wait + if killed { 15 * SEC } else { Duration::ZERO }, HOUR);
        let rig = rig.orders(|_, _| (Duration::ZERO, Out::Fail(FailKind::Validation, None)));
        rig.run(wait + MIN, vec![]).await;
        assert_eq!(rig.trace.attempts_of(name), [wait], "killed: {killed}");
        within_a_minute(rig.wait_of(name).unwrap() - wait, 2 * HOUR);
    }
});
