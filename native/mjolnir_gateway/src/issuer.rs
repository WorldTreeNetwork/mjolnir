//! Issuance runs on its own thread and its own Tokio runtime. It never writes
//! the serving catalog: it stores a certificate and hands the parsed material
//! to the publisher.
//!
//! A pass gives turns, one at a time, to the names [`crate::schedule`] picks,
//! and ends when no name is runnable. A turn prepares outside every lock (the
//! zone, the account), decides in its start section, orders on the network,
//! and stores in its commit section. Both sections hold the store lock and the
//! lock on the configuration in force, so a reload and a `cert authority set`
//! come before or after them. Neither waits for the network.

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use arc_swap::ArcSwap;
use futures_util::FutureExt;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use crate::acme::{FailKind, Heard, OrderFail};
use crate::catalog::{self, Catalog, Material};
use crate::cloudflare::CloudflareError;
use crate::declare::{Declaration, Declared, Issuer};
use crate::order::{Dns, Live, Network};
use crate::requests::{self, InForce, Refusal};
use crate::schedule::{At, Block, Candidate, Class, Cursor, Scheduler, WINDOW};
use crate::store::{
    self, AttemptRead, AttemptRecord, Authority, AuthorityRead, Incumbent, StoreLock, TxtId,
};

pub use crate::order::challenge_fqdn;

/// One turn, counted from its choice.
pub const ATTEMPT_BUDGET: Duration = Duration::from_secs(5 * 60);
pub const PROPAGATION: Duration = Duration::from_secs(60);
pub const BACKOFF_MIN: Duration = Duration::from_secs(60 * 60);
pub const BACKOFF_MAX: Duration = Duration::from_secs(24 * 60 * 60);
/// The longest sleep, and the time after which the token, a zone and a held
/// name are looked at again without a reload.
pub const TICK: Duration = Duration::from_secs(12 * 60 * 60);
/// Wait after an account failure that did not reach the CA's registration.
pub const ACCOUNT_RETRY: Duration = Duration::from_secs(5 * 60);
/// Wait of a name whose turn failed before an attempt existed.
pub const LOCAL_RETRY: Duration = Duration::from_secs(10 * 60);
/// How long a start section waits for the store lock.
pub const LOCK_PATIENCE: Duration = Duration::from_secs(5);
/// How often the wait of one attempt is written before the attempt is put off.
const WAIT_WRITES: usize = 3;
const LOCK_POLL: Duration = Duration::from_millis(50);
/// Time kept back from an attempt for deleting its TXT record, and the time
/// one pass may spend on records left by earlier attempts.
const CLEANUP_RESERVE: Duration = Duration::from_secs(10);
/// TXT records left by earlier attempts that one pass tries to delete.
const REPLAY_CAP: usize = 4;
const RESTART_DELAY: Duration = Duration::from_secs(2);

/// One hour, doubling to a day. A longer `Retry-After` wins.
pub fn next_backoff(previous: Option<&AttemptRecord>, retry_after: Option<Duration>) -> Duration {
    let doubled = match previous {
        None => BACKOFF_MIN,
        Some(prev) => prev
            .backoff_secs
            .checked_mul(2)
            .map(Duration::from_secs)
            .unwrap_or(BACKOFF_MAX),
    };
    let base = BACKOFF_MAX.min(doubled.max(BACKOFF_MIN));
    base.max(retry_after.unwrap_or_default())
}

/// How long every name waits after the account could not be opened. A request
/// that may have reached the CA's registration waits an hour, or `Retry-After`
/// if that is longer. Anything earlier, such as a CA that does not answer or
/// an account file that does not parse, waits `before_ca`.
pub fn account_hold(
    reached_ca: bool,
    retry_after: Option<Duration>,
    before_ca: Duration,
) -> Duration {
    let floor = if reached_ca { BACKOFF_MIN } else { before_ca };
    floor.max(retry_after.unwrap_or_default())
}

/// One configuration. A disabled snapshot orders nothing.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub enabled: bool,
    pub directory: PathBuf,
    pub email: String,
    pub directory_url: String,
    pub token_file: Option<PathBuf>,
    /// Every name with its issuer, from the base configuration and `requests`.
    pub declared: Arc<Declared>,
    pub requests: Arc<InForce>,
    pub renew_before: Duration,
    pub cloudflare_base: String,
    pub attempt_budget: Duration,
    pub propagation: Duration,
    pub http_timeout: Duration,
    pub poll_every: Duration,
    pub pass_interval: Duration,
    pub account_retry: Duration,
    pub local_retry: Duration,
}

/// A certificate that is on disk and ready to serve.
pub struct StoredCert {
    pub name: String,
    pub material: Material,
}

/// The outcome of the most recent read of the requests file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LastRead {
    Accepted,
    Missing,
    Refused {
        kind: Refusal,
        sha256: Option<String>,
    },
}

impl From<&requests::Read> for LastRead {
    fn from(read: &requests::Read) -> Self {
        match read {
            requests::Read::Missing => Self::Missing,
            requests::Read::Accepted(_) => Self::Accepted,
            requests::Read::Refused { kind, sha256 } => Self::Refused {
                kind: *kind,
                sha256: sha256.clone(),
            },
        }
    }
}

/// How a name's last attempt stands. Without a number it is a turn that ended
/// before an attempt existed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LastAttempt {
    pub seq: Option<u64>,
    /// `running`, `stored`, `failed` or `superseded`.
    pub state: &'static str,
    pub kind: Option<FailKind>,
    pub ended_unix: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameState {
    pub state: &'static str,
    pub next_permitted_unix: Option<u64>,
    pub last_attempt: Option<LastAttempt>,
}

/// The name whose turn it is, with the declaration the turn works under. Once
/// an attempt exists it is the one the order was started for, and it stays
/// until the turn ends, whatever is handed over meanwhile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Running {
    pub name: String,
    pub declaration: Declaration,
}

/// What the issuer says about itself. A reader takes one of these and has the
/// list in force, the declarations and the running turn of one instant.
#[derive(Clone, Debug)]
pub struct State {
    pub requests: Arc<InForce>,
    pub last_read: LastRead,
    pub declared: Arc<Declared>,
    pub attempt_seq: u64,
    /// The end of the account's wait, in Unix seconds, and why it waits.
    pub account: Option<(u64, FailKind)>,
    /// When each taken place of the allowance becomes free, in Unix seconds.
    pub places: Vec<u64>,
    pub names: HashMap<String, NameState>,
    pub running: Option<Running>,
    /// The authority records as they were last read.
    pub authorities: HashMap<String, Authority>,
}

/// The configuration in force. Whoever holds the lock on it is alone with it:
/// a hand-over, the start section and the commit section.
struct Current {
    snapshot: Arc<Snapshot>,
    /// Counts hand-overs, from 1.
    seq: u64,
    /// The hand-over that brought each requested name into the list.
    entered: Arc<HashMap<String, u64>>,
    cursor: Option<Cursor>,
}

struct Shared {
    current: Mutex<Current>,
    /// Held for one change of `state` and never while waiting for anything,
    /// so noting a read does not wait for a section. Taken after `current`.
    editing: Mutex<()>,
    /// Readers take no lock. All but `last_read` is written only by a holder
    /// of `current`.
    state: Arc<ArcSwap<State>>,
    /// What handshakes are answered from. The issuer only reads it.
    served: Arc<ArcSwap<Catalog>>,
    #[cfg(test)]
    history: tests::History,
}

/// What the issuer works from between two looks at `current`.
#[derive(Clone)]
struct View {
    snapshot: Arc<Snapshot>,
    seq: u64,
    entered: Arc<HashMap<String, u64>>,
    start: usize,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Current> {
        self.current.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn edit(&self, _held: &MutexGuard<'_, Current>, change: impl FnOnce(&mut State)) {
        self.change(change);
    }

    fn change(&self, change: impl FnOnce(&mut State)) {
        let _editing = self.editing.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = State::clone(&self.state.load());
        change(&mut next);
        let next = Arc::new(next);
        #[cfg(test)]
        self.history.published(&next);
        self.state.store(next);
    }

    fn view(&self) -> View {
        let current = self.lock();
        View::of(&current)
    }
}

impl View {
    fn of(current: &Current) -> Self {
        Self {
            snapshot: Arc::clone(&current.snapshot),
            seq: current.seq,
            entered: Arc::clone(&current.entered),
            start: current.cursor.as_ref().map_or(0, |cursor| {
                cursor.start(current.snapshot.requests.names().len())
            }),
        }
    }
}

pub struct Handle {
    shared: Arc<Shared>,
    wake: watch::Sender<()>,
}

impl Handle {
    /// Hand a configuration to the issuer. From here on it is in force for
    /// certificates. Waits for a section that is going on, so call it where a
    /// thread may block.
    pub fn publish(&self, snapshot: Snapshot) {
        let mut current = self.shared.lock();
        current.seq += 1;
        let seq = current.seq;
        let entered = snapshot
            .requests
            .names()
            .iter()
            .map(|name| {
                let at = current.entered.get(name).copied().unwrap_or(seq);
                (name.clone(), at)
            })
            .collect();
        current.entered = Arc::new(entered);
        if let Some(cursor) = &mut current.cursor {
            cursor.follow(|name| snapshot.declared.position(name));
        }
        log_in_force(&snapshot.requests);
        self.shared.edit(&current, |state| {
            state.requests = Arc::clone(&snapshot.requests);
            state.declared = Arc::clone(&snapshot.declared);
            let running = state.running.as_ref().map(|turn| turn.name.clone());
            let mut before = std::mem::take(&mut state.names);
            for row in snapshot.declared.rows() {
                let known = before.remove(&row.name);
                state
                    .names
                    .insert(row.name.clone(), first_state(&row.declaration, known));
            }
            // The entry of the turn that is going on stays until it ends.
            if let Some((name, known)) = running.and_then(|name| before.remove_entry(&name)) {
                state.names.insert(name, known);
            }
        });
        current.snapshot = Arc::new(snapshot);
        drop(current);
        let _ = self.wake.send(());
    }

    /// The requests file was read. The list in force does not change here.
    /// The routes of a reload go live after this, so it never waits for a
    /// section.
    pub fn note_read(&self, last_read: LastRead) {
        self.shared.change(|state| state.last_read = last_read);
    }

    pub fn state(&self) -> Arc<ArcSwap<State>> {
        Arc::clone(&self.shared.state)
    }
}

/// What is said about a name between the hand-over that brought it and the
/// issuer's next look at it.
fn first_state(declaration: &Declaration, known: Option<NameState>) -> NameState {
    let last_attempt = known.as_ref().and_then(|known| known.last_attempt);
    let fixed = match declaration.issuer {
        None => Some("reserved"),
        Some(Issuer::Manual) => Some("manual"),
        Some(_) => None,
    };
    match (fixed, known) {
        (None, Some(known)) if !matches!(known.state, "reserved" | "manual") => known,
        (fixed, _) => NameState {
            state: fixed.unwrap_or("due"),
            next_permitted_unix: None,
            last_attempt,
        },
    }
}

fn log_in_force(requests: &InForce) {
    tracing::info!(
        event = "requests.in_force",
        source = requests.source(),
        sha256 = requests.sha256().unwrap_or("-"),
        count = requests.names().len(),
        "certificate requests in force"
    );
}

/// An issuer that does not work yet.
pub struct Parked {
    shared: Arc<Shared>,
    wake: watch::Receiver<()>,
}

/// The issuer's state and handle for the configuration of the start. `served`
/// is the catalog of the listeners.
pub fn prepare(
    initial: Snapshot,
    last_read: LastRead,
    served: Arc<ArcSwap<Catalog>>,
) -> (Handle, Parked) {
    log_in_force(&initial.requests);
    let names = initial
        .declared
        .rows()
        .iter()
        .map(|row| (row.name.clone(), first_state(&row.declaration, None)))
        .collect();
    let state = State {
        requests: Arc::clone(&initial.requests),
        last_read,
        declared: Arc::clone(&initial.declared),
        attempt_seq: 0,
        account: None,
        places: Vec::new(),
        names,
        running: None,
        authorities: HashMap::new(),
    };
    let entered = initial
        .requests
        .names()
        .iter()
        .map(|name| (name.clone(), 1))
        .collect();
    let shared = Arc::new(Shared {
        current: Mutex::new(Current {
            snapshot: Arc::new(initial),
            seq: 1,
            entered: Arc::new(entered),
            cursor: None,
        }),
        editing: Mutex::new(()),
        state: Arc::new(ArcSwap::from_pointee(state)),
        served,
        #[cfg(test)]
        history: Default::default(),
    });
    let (wake, woken) = watch::channel(());
    (
        Handle {
            shared: Arc::clone(&shared),
            wake,
        },
        Parked {
            shared,
            wake: woken,
        },
    )
}

impl Parked {
    /// Start the issuer. The thread exists even when ACME is off, so a later
    /// snapshot can turn it on. A thread the OS refuses is retried from a
    /// task, so the caller goes on serving.
    pub fn start(self) -> mpsc::UnboundedReceiver<StoredCert> {
        let (stored_tx, stored_rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            loop {
                let shared = Arc::clone(&self.shared);
                let wake = self.wake.clone();
                let stored = stored_tx.clone();
                match std::thread::Builder::new()
                    .name("mjolnir-issuer".into())
                    .spawn(move || supervise(&shared, wake, &stored))
                {
                    Ok(_) => return,
                    Err(err) => {
                        tracing::error!(error = %err, "issuer thread did not start; retrying");
                        tokio::time::sleep(RESTART_DELAY).await;
                    }
                }
            }
        });
        stored_rx
    }
}

/// The account request a turn would make. A different one may be tried at
/// once; the same one waits out its hold.
#[derive(Clone, PartialEq, Eq)]
struct AccountKey {
    directory_url: String,
    email: String,
}

impl AccountKey {
    fn of(snapshot: &Snapshot) -> Self {
        Self {
            directory_url: snapshot.directory_url.clone(),
            email: snapshot.email.clone(),
        }
    }
}

struct Hold {
    key: AccountKey,
    until: At,
    kind: FailKind,
}

/// Time as the issuer sees it. Waits run on the monotonic part; dates of
/// certificates and of attempt records are compared with the wall clock.
#[derive(Clone)]
struct Clock {
    origin: Instant,
    /// The wall clock at `origin`, in a test that moves time itself.
    wall: Option<SystemTime>,
}

impl Clock {
    fn at(&self) -> At {
        Instant::now().duration_since(self.origin)
    }

    fn wall(&self) -> SystemTime {
        match self.wall {
            Some(origin) => origin + self.at(),
            None => SystemTime::now(),
        }
    }

    /// Unix seconds of an instant of the monotonic clock.
    fn unix(&self, at: At) -> u64 {
        let now = self.at();
        let wall = self.wall();
        let then = if at >= now {
            wall.checked_add(at - now)
        } else {
            wall.checked_sub(now - at)
        };
        then.map_or(i64::MAX as u64, store::unix_secs)
    }
}

/// The stored certificate of a name, as the scheduler needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stored {
    None,
    /// There is a file and it could not be read. Nothing is ordered against it.
    Unreadable,
    Cert {
        /// The certificate is for this name and no other.
        own: bool,
        not_before: SystemTime,
        not_after: SystemTime,
    },
}

impl Stored {
    fn of(material: &Material, name: &str) -> Self {
        Self::Cert {
            own: catalog::sole_san(material, name),
            not_before: material.not_before,
            not_after: material.not_after,
        }
    }

    /// `(not_before, not_after)` when this counts as the name's certificate.
    fn window(self, now: SystemTime) -> Option<(SystemTime, SystemTime)> {
        match self {
            Self::Cert {
                own: true,
                not_before,
                not_after,
            } if now >= not_before => Some((not_before, not_after)),
            _ => None,
        }
    }
}

/// Changes whenever the bundle file is replaced.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    inode: u64,
    size: u64,
    modified: (i64, i64),
}

/// What the issuer remembers between passes. It outlives a reload and a
/// restart of the issuer's runtime.
struct Memory<S> {
    clock: Clock,
    sched: Scheduler,
    attempt_seq: u64,
    last: HashMap<String, LastAttempt>,
    account: Option<(AccountKey, S)>,
    /// Why and until when the account waits. The scheduler holds the instant.
    hold: Option<Hold>,
    authorities: HashMap<String, AuthorityRead>,
    /// The hand-over after which every record was read.
    authorities_seen: u64,
    bundles: HashMap<String, (Stamp, Stored)>,
    /// What the CA asked for during the account request or the order that is
    /// going on, or was the last one.
    heard: Heard,
    /// Waits that are longer than the disk says, because the disk did not
    /// take them. They count like records and are written again.
    floors: HashMap<String, AttemptRecord>,
    /// The clean-up found no readable token: the hand-over it looked under,
    /// and when it looks again.
    cleanup_token: Option<(u64, At)>,
    /// The last name whose TXT journal a pass replayed. The next pass starts
    /// after it.
    replayed: Option<String>,
    states: HashMap<String, &'static str>,
    #[cfg(test)]
    trace: tests::Trace,
}

impl<S> Memory<S> {
    fn new(wall: Option<SystemTime>) -> Self {
        Self {
            clock: Clock {
                origin: Instant::now(),
                wall,
            },
            sched: Scheduler::default(),
            attempt_seq: 0,
            last: HashMap::new(),
            account: None,
            hold: None,
            authorities: HashMap::new(),
            authorities_seen: 0,
            bundles: HashMap::new(),
            heard: Heard::default(),
            floors: HashMap::new(),
            cleanup_token: None,
            replayed: None,
            states: HashMap::new(),
            #[cfg(test)]
            trace: Default::default(),
        }
    }

    /// Log a name's state when it changes, not on every pass.
    fn note(&mut self, name: &str, state: &'static str, detail: &str) {
        if self.states.insert(name.to_owned(), state) == Some(state) {
            return;
        }
        match state {
            "failed" | "unreadable" => tracing::error!(name, state, detail, "issuance"),
            "held" | "blocked" => tracing::warn!(name, state, detail, "issuance"),
            _ => tracing::info!(name, state, detail, "issuance"),
        }
    }

    /// The attempt record, or the longer wait that is still to be written.
    fn attempt_of(&self, directory: &Path, name: &str) -> AttemptRead {
        let read = store::read_attempt(directory, name);
        match (self.floors.get(name), read) {
            (None, read) | (_, read @ AttemptRead::Unreadable(_)) => read,
            (Some(floor), AttemptRead::Present(record))
                if record.next_permitted_unix >= floor.next_permitted_unix =>
            {
                AttemptRead::Present(record)
            }
            (Some(floor), _) => AttemptRead::Present(floor.clone()),
        }
    }

    /// Write down a wait that has to last longer than the record says.
    fn lengthen(&mut self, directory: &Path, name: &str, longer: AttemptRecord) {
        match store::write_attempt(directory, name, &longer) {
            Ok(()) => {
                self.floors.remove(name);
            }
            Err(err) => {
                tracing::error!(
                    name,
                    error = %err,
                    next_permitted_unix = longer.next_permitted_unix,
                    "retry time was not stored; it is kept in memory and written again"
                );
                self.floors.insert(name.to_owned(), longer);
            }
        }
    }

    /// Try again to write what the disk did not take. A name that is not
    /// declared any more is left alone: its directory may be gone for good.
    /// Returns whether something is left to write.
    fn write_floors(&mut self, snapshot: &Snapshot) -> bool {
        let now = self.clock.wall();
        self.floors.retain(|_, floor| !is_over(floor, now));
        let declared = |name: &str| {
            let row = snapshot.declared.get(name);
            row.is_some_and(|declaration| declaration.word().is_some())
        };
        self.floors.retain(|name, floor| {
            if !declared(name) {
                return true;
            }
            let written = store::write_attempt(&snapshot.directory, name, floor).is_ok();
            if written {
                tracing::info!(name, "retry time is stored now");
            }
            !written
        });
        self.floors.keys().any(|name| declared(name))
    }

    fn stored(&mut self, directory: &Path, name: &str, served: &Catalog) -> Stored {
        use std::os::unix::fs::MetadataExt;
        let meta = match std::fs::symlink_metadata(store::bundle_path(directory, name)) {
            Ok(meta) => meta,
            Err(err) => {
                self.bundles.remove(name);
                return if err.kind() == std::io::ErrorKind::NotFound {
                    Stored::None
                } else {
                    Stored::Unreadable
                };
            }
        };
        let stamp = Stamp {
            inode: meta.ino(),
            size: meta.size(),
            modified: (meta.mtime(), meta.mtime_nsec()),
        };
        if let Some((seen, stored)) = self.bundles.get(name) {
            if *seen == stamp {
                return *stored;
            }
        }
        let stored = match store::read_incumbent(directory, name) {
            // Not kept: the next look may be able to read it.
            Err(_) => {
                self.bundles.remove(name);
                return Stored::Unreadable;
            }
            // A reload keeps the certificate that was loaded before, so that
            // is the one to renew. Not kept either: it can change without
            // the file.
            Ok(Incumbent::NotABundle) => {
                self.bundles.remove(name);
                let live = served.stored.get(name);
                return live.map_or(Stored::None, |material| Stored::of(material, name));
            }
            Ok(Incumbent::None) => Stored::None,
            Ok(Incumbent::Pem(bytes)) => match catalog::material_from_pem(&bytes, None) {
                None => Stored::None,
                Some(material) => Stored::of(&material, name),
            },
        };
        self.bundles.insert(name.to_owned(), (stamp, stored));
        stored
    }
}

fn supervise(
    shared: &Shared,
    mut wake: watch::Receiver<()>,
    stored: &mpsc::UnboundedSender<StoredCert>,
) {
    let mut memory = Memory::new(None);
    loop {
        let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            runtime.block_on(run(shared, &mut wake, stored, &Live, &mut memory));
            Ok::<(), std::io::Error>(())
        }));
        match result {
            // The gateway dropped its handle: it is shutting down.
            Ok(Ok(())) => return,
            Ok(Err(err)) => tracing::error!(error = %err, "issuer runtime did not start; retrying"),
            Err(_) => tracing::error!("issuer stopped; restarting"),
        }
        std::thread::sleep(RESTART_DELAY);
    }
}

async fn run<N: Network>(
    shared: &Shared,
    wake: &mut watch::Receiver<()>,
    stored: &mpsc::UnboundedSender<StoredCert>,
    net: &N,
    memory: &mut Memory<N::Session>,
) {
    // An attempt the last run did not finish is over.
    let ended = memory.clock.unix(memory.clock.at());
    for last in memory.last.values_mut().filter(|l| l.state == "running") {
        last.state = "failed";
        last.kind = Some(FailKind::Internal);
        last.ended_unix = Some(ended);
    }
    let mut worker = Worker {
        shared,
        stored,
        net,
        memory,
    };
    loop {
        // A hand-over during the pass is seen by the pass itself. It wakes the
        // wait below once more, however many there were.
        wake.borrow_and_update();
        let sleep = worker.pass().await;
        tokio::select! {
            changed = wake.changed() => {
                if changed.is_err() {
                    return;
                }
            }
            _ = tokio::time::sleep(sleep) => {}
        }
    }
}

struct Worker<'a, N: Network> {
    shared: &'a Shared,
    stored: &'a mpsc::UnboundedSender<StoredCert>,
    net: &'a N,
    memory: &'a mut Memory<N::Session>,
}

/// How a turn ended, where the disk does not say it.
struct Ended {
    state: &'static str,
    /// The turn failed, and no attempt existed.
    kind: Option<FailKind>,
    detail: String,
}

impl Ended {
    fn quiet(state: &'static str) -> Self {
        Self {
            state,
            kind: None,
            detail: String::new(),
        }
    }
}

/// What the network said before the start section.
struct Prepared {
    account: AccountKey,
    dns: Option<Dns>,
    cloudflare_base: String,
    seq: u64,
}

enum Start {
    /// The attempt exists. The order starts.
    Order(Attempt),
    Ended(Ended),
    /// The configuration changed under the preparation.
    Stale(View),
}

struct Attempt {
    seq: u64,
    word: Authority,
    record: AttemptRecord,
    snapshot: Arc<Snapshot>,
}

impl<N: Network> Worker<'_, N> {
    /// Give turns until no name is runnable. Returns how long to sleep.
    async fn pass(&mut self) -> Duration {
        let view = self.shared.view();
        self.memory.sched.see_handover(view.seq);
        if view.snapshot.enabled {
            self.tidy(&view).await;
        }
        loop {
            let view = self.shared.view();
            let snapshot = Arc::clone(&view.snapshot);
            self.memory.sched.see_handover(view.seq);
            let key = AccountKey::of(&snapshot);
            if self
                .memory
                .hold
                .as_ref()
                .is_some_and(|hold| hold.key != key)
            {
                // A new directory or contact address is a new request.
                self.memory.hold = None;
                self.memory.sched.release_account();
            }
            // With ACME off the store is not looked at.
            if !snapshot.enabled {
                if !self.report_off(&view) {
                    continue;
                }
                self.memory
                    .note("-", "disabled", "ACME is off; not ordering");
                return snapshot.pass_interval;
            }
            let longest = if self.memory.write_floors(&snapshot) {
                snapshot.pass_interval.min(snapshot.local_retry)
            } else {
                snapshot.pass_interval
            };
            // A store that cannot be listed is not an empty store. Nothing is
            // ordered against it.
            let journals = match store::list_name_dirs(&snapshot.directory) {
                Ok(names) => names,
                Err(err) => {
                    self.memory
                        .note("-", "unreadable", &format!("certificate store: {err}"));
                    let current = self.shared.lock();
                    self.shared.edit(&current, |state| state.running = None);
                    return snapshot.pass_interval.min(snapshot.local_retry);
                }
            };
            self.read_authorities(&view, &journals);
            let candidates = self.survey(&view);
            if !self.report(&view, &candidates) {
                continue;
            }
            let now = self.memory.clock.at();
            let requested = snapshot.requests.names().len();
            let chosen = self
                .memory
                .sched
                .choose(now, &candidates, view.start, requested);
            #[cfg(test)]
            self.memory.trace.chose(
                now,
                self.memory.sched.round(),
                chosen.map(|i| &candidates[i]),
            );
            let Some(chosen) = chosen else {
                if candidates.iter().all(|c| c.due_at > now) {
                    self.memory.note("-", "idle", "no certificate is due");
                } else if self.memory.sched.account_held(now).is_some() {
                    self.memory
                        .note("-", "waiting", "every name waits for the account");
                } else {
                    self.memory.states.remove("-");
                }
                let wake = self.memory.sched.wake_at(now, &candidates);
                return wake
                    .map_or(longest, |at| at.saturating_sub(now))
                    .min(longest);
            };
            let name = candidates[chosen].name.clone();
            crate::hooks::issue_gate("turn:chosen");
            #[cfg(test)]
            self.memory.trace.disk("chosen").await;
            if !self.begin_turn(&view, &name) {
                continue;
            }
            self.memory.sched.take(&name);
            #[cfg(test)]
            self.began(&name);
            self.turn(view, &name).await;
            #[cfg(test)]
            self.shared.history.ended();
        }
    }

    /// Read every authority record once after a hand-over, for the report.
    /// Between hand-overs a record is read only in a turn of its name.
    fn read_authorities(&mut self, view: &View, directories: &[String]) {
        let directory = &view.snapshot.directory;
        if self.memory.authorities_seen != view.seq {
            self.memory.authorities.clear();
            self.memory.authorities_seen = view.seq;
        }
        for name in directories {
            if !self.memory.authorities.contains_key(name) {
                let read = store::read_authority(directory, name);
                #[cfg(test)]
                self.memory.trace.listed(self.memory.clock.at(), name);
                self.memory.authorities.insert(name.clone(), read);
            }
        }
    }

    /// Every name the issuer may act for, as the disk has it now.
    fn survey(&mut self, view: &View) -> Vec<Candidate> {
        let snapshot = &view.snapshot;
        let now = self.memory.clock.at();
        let wall = self.memory.clock.wall();
        let served = self.shared.served.load_full();
        let mut candidates = Vec::new();
        for row in snapshot.declared.rows() {
            if row.declaration.word().is_none() {
                continue;
            }
            let stored = self.memory.stored(&snapshot.directory, &row.name, &served);
            let window = stored.window(wall);
            let due_at = match window {
                Some((not_before, not_after)) if !is_due(window, snapshot.renew_before, wall) => {
                    let left = not_after.duration_since(wall).unwrap_or_default();
                    let lead = capped_lead(not_before, not_after, snapshot.renew_before);
                    now + left.saturating_sub(lead)
                }
                _ => At::ZERO,
            };
            // A record of a name that is not due is left alone: a certificate
            // that looks fresh now does not show that the last order ended
            // well. Only a stored certificate removes it.
            let mut permitted_unix = None;
            let wait_until = match self.memory.attempt_of(&snapshot.directory, &row.name) {
                AttemptRead::Present(record) if due_at.is_zero() => {
                    permitted_unix = Some(record.next_permitted_unix);
                    store::from_unix(record.next_permitted_unix)
                        .and_then(|permitted| permitted.duration_since(wall).ok())
                        .map_or(At::ZERO, |left| now.saturating_add(left))
                }
                // One that cannot be read is found by the name's turn.
                _ => At::ZERO,
            };
            let by_request = row.declaration.by_request();
            let class = match stored {
                _ if !by_request => Class::Base,
                Stored::Cert { own: true, .. } | Stored::Unreadable => Class::Renewal,
                _ => Class::First,
            };
            candidates.push(Candidate {
                name: row.name.clone(),
                class,
                dns: row.declaration.issuer == Some(Issuer::Dns01),
                expiry: match stored {
                    Stored::Cert { not_after, .. } if class == Class::Renewal => {
                        Some(store::unix_secs(not_after))
                    }
                    _ => window.map(|(_, not_after)| store::unix_secs(not_after)),
                },
                due_at,
                wait_until,
                permitted_unix,
                position: snapshot.declared.position(&row.name).unwrap_or_default(),
                entered: if by_request {
                    view.entered.get(&row.name).copied().unwrap_or(view.seq)
                } else {
                    0
                },
            });
        }
        candidates
    }

    /// Publish what is known now. `false` when another configuration was
    /// handed over since `view` was taken.
    fn report(&mut self, view: &View, candidates: &[Candidate]) -> bool {
        let now = self.memory.clock.at();
        let mut names: HashMap<String, NameState> = HashMap::new();
        for candidate in candidates {
            let (state, until) = self.describe(view, candidate, now);
            if state == "ok" {
                // The next state of this name is logged again, whatever the
                // last one was.
                self.memory.states.remove(&candidate.name);
            } else if matches!(state, "waiting" | "deferred" | "held" | "blocked") {
                self.memory.note(&candidate.name, state, "");
            }
            names.insert(
                candidate.name.clone(),
                NameState {
                    state,
                    next_permitted_unix: until,
                    last_attempt: self.memory.last.get(&candidate.name).copied(),
                },
            );
        }
        for row in view.snapshot.declared.rows() {
            if !names.contains_key(&row.name) {
                names.insert(row.name.clone(), first_state(&row.declaration, None));
            }
        }
        self.memory.last.retain(|name, _| names.contains_key(name));
        self.memory
            .bundles
            .retain(|name, _| names.contains_key(name));
        let account = self.known_hold(now);
        let places = self.known_places(now);
        let authorities = self.known_words();
        let current = self.shared.lock();
        if current.seq != view.seq {
            return false;
        }
        self.shared.edit(&current, |state| {
            state.attempt_seq = self.memory.attempt_seq;
            state.account = account;
            state.places = places;
            state.names = names;
            state.running = None;
            state.authorities = authorities;
        });
        true
    }

    /// The same while ACME is off. What is known of each name stays as it was
    /// last seen; no turn is going on.
    fn report_off(&self, view: &View) -> bool {
        let now = self.memory.clock.at();
        let current = self.shared.lock();
        if current.seq != view.seq {
            return false;
        }
        self.shared.edit(&current, |state| {
            state.attempt_seq = self.memory.attempt_seq;
            state.account = self.known_hold(now);
            state.places = self.known_places(now);
            state.running = None;
            let declared = Arc::clone(&state.declared);
            state.names.retain(|name, _| declared.get(name).is_some());
            for (name, known) in &mut state.names {
                known.last_attempt = self.memory.last.get(name).copied();
            }
        });
        true
    }

    fn known_hold(&self, now: At) -> Option<(u64, FailKind)> {
        self.memory.sched.account_held(now)?;
        let hold = self.memory.hold.as_ref()?;
        Some((self.memory.clock.unix(hold.until), hold.kind))
    }

    fn known_places(&self, now: At) -> Vec<u64> {
        let starts = self.memory.sched.places(now);
        starts
            .map(|started| self.memory.clock.unix(started + WINDOW))
            .collect()
    }

    fn known_words(&self) -> HashMap<String, Authority> {
        self.memory
            .authorities
            .iter()
            .filter_map(|(name, read)| match read {
                AuthorityRead::Word(word) => Some((name.clone(), *word)),
                _ => None,
            })
            .collect()
    }

    /// The word for a name, and when it may have another turn.
    fn describe(&self, view: &View, candidate: &Candidate, now: At) -> (&'static str, Option<u64>) {
        let name = &candidate.name;
        let sched = &self.memory.sched;
        let block = sched.blocked(now, name);
        match block {
            Some(Block::Held { .. }) => return ("held", None),
            Some(Block::Blocked { .. }) => return ("blocked", None),
            _ => {}
        }
        let record = self.memory.authorities.get(name);
        let declaration = view.snapshot.declared.get(name);
        match (record, declaration) {
            (Some(AuthorityRead::Blocked(_)), _) => return ("blocked", None),
            (Some(read), Some(declaration)) if is_held(declaration, read) => {
                return ("held", None);
            }
            _ => {}
        }
        if candidate.dns && sched.token_is_unreadable(now) {
            return ("no_token", None);
        }
        if candidate.due_at > now {
            let word = declaration.and_then(Declaration::word);
            return match record {
                Some(AuthorityRead::Word(read)) if Some(*read) != word => {
                    ("transfer_pending", None)
                }
                _ => ("ok", None),
            };
        }
        match block {
            Some(Block::Retry { until, .. }) => {
                let until = if candidate.wait_until > until {
                    candidate.permitted_unix
                } else {
                    Some(self.memory.clock.unix(until))
                };
                return ("local_retry", until);
            }
            Some(Block::Zone { .. }) => return ("zone_not_visible", None),
            _ => {}
        }
        // A first certificate that waits for both is said to wait for the
        // later of the two.
        let place = sched
            .next_place(now)
            .filter(|free| candidate.class == Class::First && *free > candidate.wait_until);
        if place.is_some() {
            return ("deferred", None);
        }
        if candidate.wait_until > now {
            return ("waiting", candidate.permitted_unix);
        }
        ("due", None)
    }

    /// Mark the turn, unless another configuration was handed over meanwhile.
    fn begin_turn(&mut self, view: &View, name: &str) -> bool {
        let current = self.shared.lock();
        if current.seq != view.seq {
            return false;
        }
        let Some(declaration) = view.snapshot.declared.get(name) else {
            return false;
        };
        self.shared.edit(&current, |state| {
            state.running = Some(Running {
                name: name.to_owned(),
                declaration: declaration.clone(),
            });
        });
        true
    }

    async fn turn(&mut self, mut view: View, name: &str) {
        let began = self.memory.clock.at();
        let budget = view.snapshot.attempt_budget;
        let deadline = Instant::now() + budget;
        let work_deadline = deadline - CLEANUP_RESERVE.min(budget / 5);
        let requested = by_request(&view.snapshot, name);
        crate::hooks::issue_gate("turn:began");
        let ended = loop {
            let prepared = AssertUnwindSafe(self.prepare(&view, name, began, work_deadline))
                .catch_unwind()
                .await;
            let prepared = match prepared {
                Ok(Ok(prepared)) => prepared,
                Ok(Err(ended)) => break ended,
                Err(_) => {
                    tracing::error!(name, "preparation of a turn panicked");
                    break self.retry(&view, name, began, FailKind::Internal, "panicked");
                }
            };
            let start = self.start_section(&prepared, name, requested, began, deadline);
            match start.await {
                Start::Order(attempt) => {
                    self.attempt(attempt, &prepared, name, work_deadline, deadline)
                        .await;
                    return;
                }
                Start::Ended(ended) => break ended,
                Start::Stale(newer) if Instant::now() < work_deadline => view = newer,
                Start::Stale(_) => {
                    break self.retry(
                        &view,
                        name,
                        began,
                        FailKind::Timeout,
                        "configuration changed",
                    )
                }
            }
        };
        if let Some(kind) = ended.kind {
            self.memory.last.insert(
                name.to_owned(),
                LastAttempt {
                    seq: None,
                    state: "failed",
                    kind: Some(kind),
                    ended_unix: Some(self.memory.clock.unix(self.memory.clock.at())),
                },
            );
        }
        self.memory.note(name, ended.state, &ended.detail);
    }

    /// The turn failed before an attempt existed: ten minutes from its start.
    fn retry(
        &mut self,
        view: &View,
        name: &str,
        began: At,
        kind: FailKind,
        detail: impl ToString,
    ) -> Ended {
        self.memory.sched.block(
            name,
            Block::Retry {
                kind,
                until: began + view.snapshot.local_retry,
            },
        );
        Ended {
            state: "failed",
            kind: Some(kind),
            detail: detail.to_string(),
        }
    }

    /// Look at the name's record of authority. A name that is held or blocked
    /// is left until a reload or the next recheck.
    fn authority(
        &mut self,
        view: &View,
        name: &str,
        declaration: &Declaration,
    ) -> Result<AuthorityRead, Ended> {
        let read = store::read_authority(&view.snapshot.directory, name);
        #[cfg(test)]
        self.memory.trace.looked(self.memory.clock.at(), name);
        self.memory
            .authorities
            .insert(name.to_owned(), read.clone());
        let until = self.memory.clock.at() + view.snapshot.pass_interval;
        let seen = view.seq;
        if let AuthorityRead::Blocked(err) = &read {
            self.memory
                .sched
                .block(name, Block::Blocked { seen, until });
            return Err(Ended {
                state: "blocked",
                kind: None,
                detail: format!("authority record: {err}"),
            });
        }
        if is_held(declaration, &read) {
            self.memory.sched.block(name, Block::Held { seen, until });
            return Err(Ended {
                state: "held",
                kind: None,
                detail: "the store records another issuer; see `cert authority`".into(),
            });
        }
        Ok(read)
    }

    /// The part of a turn that waits for the network before an attempt exists.
    async fn prepare(
        &mut self,
        view: &View,
        name: &str,
        began: At,
        deadline: Instant,
    ) -> Result<Prepared, Ended> {
        let snapshot = &view.snapshot;
        let Some(declaration) = snapshot.declared.get(name).filter(|d| d.word().is_some()) else {
            return Err(Ended::quiet("not declared"));
        };
        // What the disk already rules out costs no request.
        self.authority(view, name, declaration)?;
        if let AttemptRead::Unreadable(err) = self.memory.attempt_of(&snapshot.directory, name) {
            let detail = format!("attempt record is unreadable: {err}");
            return Err(self.retry(view, name, began, FailKind::Store, detail));
        }
        let served = self.shared.served.load_full();
        if self.memory.stored(&snapshot.directory, name, &served) == Stored::Unreadable {
            let detail = "the stored certificate cannot be read; its replacement is deferred";
            return Err(self.retry(view, name, began, FailKind::Store, detail));
        }

        let dns = if declaration.issuer == Some(Issuer::Dns01) {
            let token = match self.token(snapshot, "turn") {
                Ok(token) => token,
                Err(err) => {
                    let until = self.memory.clock.at() + snapshot.pass_interval;
                    self.memory.sched.token_unreadable(view.seq, until);
                    self.memory.note("-", "skipped", &err);
                    return Err(Ended {
                        state: "no token",
                        kind: Some(FailKind::Dns),
                        detail: err,
                    });
                }
            };
            // No order, and no account, for a zone the token cannot see.
            let looked = self.net.find_zone(snapshot, &token, name);
            let zone = match tokio::time::timeout_at(deadline, looked).await {
                Ok(Ok(zone)) => zone,
                Ok(Err(CloudflareError::NoMatchingZone(_))) => {
                    let until = self.memory.clock.at() + snapshot.pass_interval;
                    let seen = view.seq;
                    self.memory.sched.block(name, Block::Zone { seen, until });
                    return Err(Ended {
                        state: "zone not visible",
                        kind: Some(FailKind::Dns),
                        detail: String::new(),
                    });
                }
                Ok(Err(err)) => return Err(self.retry(view, name, began, FailKind::Dns, err)),
                Err(_) => {
                    let detail = "zone lookup exceeded the attempt budget";
                    return Err(self.retry(view, name, began, FailKind::Timeout, detail));
                }
            };
            Some(Dns { token, zone })
        } else {
            None
        };

        let key = AccountKey::of(snapshot);
        if !matches!(&self.memory.account, Some((opened, _)) if *opened == key) {
            self.memory.account = None;
            let heard = self.memory.heard.clone();
            heard.clear();
            let opening = self.net.open_account(snapshot, &heard);
            let opened = tokio::time::timeout_at(deadline, opening).await;
            let (message, kind, hold) = match opened {
                Ok(Ok(session)) => {
                    self.memory.account = Some((key.clone(), session));
                    (String::new(), FailKind::Internal, None)
                }
                Ok(Err(fail)) => (
                    fail.message,
                    fail.kind,
                    Some(account_hold(
                        fail.reached_ca,
                        fail.retry_after.max(heard.left()),
                        snapshot.account_retry,
                    )),
                ),
                // Cut off mid-request: the registration may have arrived, and
                // so may the first part of the answer.
                Err(_) => (
                    "account setup exceeded the attempt budget".to_owned(),
                    FailKind::Timeout,
                    Some(account_hold(true, heard.left(), snapshot.account_retry)),
                ),
            };
            if let Some(hold) = hold {
                let now = Instant::now();
                let until = wait_end(now, hold);
                tracing::error!(
                    error = %message,
                    hold_secs = until.duration_since(now).as_secs_f64().ceil() as u64,
                    "account setup failed; no name is ordered until the wait is over"
                );
                let until = until.duration_since(self.memory.clock.origin);
                self.memory.sched.hold_account(until);
                self.memory.hold = Some(Hold {
                    key,
                    until,
                    kind: account_kind(kind),
                });
                return Err(Ended::quiet("waiting for the account"));
            }
        }
        if let Some((_, session)) = self.memory.account.as_mut() {
            self.net.flush(session);
        }
        Ok(Prepared {
            account: key,
            dns,
            cloudflare_base: snapshot.cloudflare_base.clone(),
            seq: view.seq,
        })
    }

    /// Read the token, once. `why` tells the reads apart in a test.
    fn token(&self, snapshot: &Snapshot, why: &'static str) -> Result<String, String> {
        #[cfg(test)]
        self.memory.trace.token(self.memory.clock.at(), why);
        let _ = why;
        read_token(snapshot)
    }

    /// Whether the account and the zone that were prepared are still the ones
    /// the configuration asks for.
    fn still_fits(&self, prepared: &Prepared, view: &View, declaration: &Declaration) -> bool {
        if prepared.seq == view.seq {
            return true;
        }
        let snapshot = &view.snapshot;
        let dns_fits = match (&prepared.dns, declaration.issuer) {
            (Some(dns), Some(Issuer::Dns01)) => {
                prepared.cloudflare_base == snapshot.cloudflare_base
                    && self
                        .token(snapshot, "recheck")
                        .is_ok_and(|token| token == dns.token)
            }
            (None, Some(Issuer::Http01)) => true,
            _ => false,
        };
        dns_fits && prepared.account == AccountKey::of(snapshot)
    }

    /// Decide again with the newest configuration and the record, and write
    /// down that the attempt exists. It ends with the attempt on disk or with
    /// nothing done.
    // The section never yields while it holds the lock, but in a test: there
    // the disk can be slow, and time has to pass inside the section.
    #[allow(clippy::await_holding_lock)]
    async fn start_section(
        &mut self,
        prepared: &Prepared,
        name: &str,
        requested: bool,
        began: At,
        deadline: Instant,
    ) -> Start {
        let directory = self.shared.view().snapshot.directory.clone();
        let patience = deadline.min(Instant::now() + LOCK_PATIENCE);
        let lock = match store_lock(&directory, patience).await {
            Ok(lock) => lock,
            Err(err) => {
                let view = self.shared.view();
                return Start::Ended(self.retry(&view, name, began, FailKind::Store, err));
            }
        };
        let shared = self.shared;
        let mut current = shared.lock();
        let view = View::of(&current);
        let snapshot = Arc::clone(&view.snapshot);
        self.memory.sched.see_handover(view.seq);
        if !snapshot.enabled {
            return Start::Ended(Ended::quiet("disabled"));
        }
        let declared = snapshot.declared.get(name);
        let Some((declaration, word)) = declared.and_then(|d| Some((d, d.word()?))) else {
            return Start::Ended(Ended::quiet("not declared"));
        };
        // A turn belongs to the request or to the base configuration, from its
        // choice to its end. A withdrawal waits for the turn that was begun for
        // the request, so that one must not become an order of the other kind.
        // The name is chosen again, in a turn of its own.
        if declaration.by_request() != requested {
            return Start::Ended(Ended::quiet("declared anew"));
        }
        if !self.still_fits(prepared, &view, declaration) {
            return Start::Stale(view);
        }
        let read = match self.authority(&view, name, declaration) {
            Ok(read) => read,
            Err(ended) => return Start::Ended(ended),
        };
        let wall = self.memory.clock.wall();
        let served = shared.served.load_full();
        let stored = self.memory.stored(&directory, name, &served);
        if stored == Stored::Unreadable {
            let detail = "the stored certificate cannot be read";
            return Start::Ended(self.retry(&view, name, began, FailKind::Store, detail));
        }
        if !is_due(stored.window(wall), snapshot.renew_before, wall) {
            return Start::Ended(Ended::quiet("not due"));
        }
        let previous = match self.memory.attempt_of(&directory, name) {
            AttemptRead::Absent => None,
            AttemptRead::Unreadable(err) => {
                let detail = format!("attempt record is unreadable: {err}");
                return Start::Ended(self.retry(&view, name, began, FailKind::Store, detail));
            }
            AttemptRead::Present(record) if is_over(&record, wall) => Some(record),
            AttemptRead::Present(_) => return Start::Ended(Ended::quiet("waiting")),
        };
        let now = self.memory.clock.at();
        let first = declaration.by_request() && !matches!(stored, Stored::Cert { own: true, .. });
        if first && self.memory.sched.next_place(now).is_some() {
            return Start::Ended(Ended::quiet("deferred"));
        }
        crate::hooks::issue_gate("start:decided");
        #[cfg(test)]
        self.memory.trace.disk("claim").await;
        if read != AuthorityRead::Word(word) {
            if let Err(err) = store::write_authority(&lock, &directory, name, word) {
                let detail = format!("authority record was not written: {err}");
                return Start::Ended(self.retry(&view, name, began, FailKind::Store, detail));
            }
        }
        self.memory
            .authorities
            .insert(name.to_owned(), store::read_authority(&directory, name));
        let backoff = next_backoff(previous.as_ref(), None);
        let authorities = self.known_words();
        let mut slack = Duration::ZERO;
        for _ in 0..WAIT_WRITES {
            let writing = self.memory.clock.at();
            let record = attempt_record(self.memory.clock.wall() + slack, backoff);
            #[cfg(test)]
            self.memory.trace.disk("attempt").await;
            if let Err(err) = store::write_attempt(&directory, name, &record) {
                let detail = format!("attempt record was not written: {err}");
                return Start::Ended(self.not_sent(&view, name, began, previous.as_ref(), detail));
            }
            crate::hooks::issue_gate("start:written");
            #[cfg(test)]
            self.memory.trace.disk("written").await;
            // The attempt starts at the instant read in here, once nothing is
            // left that could wait, and it starts only if the record on disk
            // lasts for the whole of `backoff` from that same instant: a
            // restart reads nothing else.
            let mut started = false;
            shared.edit(&current, |state| {
                let now = self.memory.clock.at();
                if !covers(&record, self.memory.clock.wall()) {
                    return;
                }
                started = true;
                #[cfg(test)]
                self.memory.trace.attempted(now, name);
                if first {
                    self.memory.sched.take_place(now);
                }
                self.memory.attempt_seq += 1;
                let last = LastAttempt {
                    seq: Some(self.memory.attempt_seq),
                    state: "running",
                    kind: None,
                    ended_unix: None,
                };
                self.memory.last.insert(name.to_owned(), last);
                // The base configuration may have changed the method meanwhile.
                state.running = Some(Running {
                    name: name.to_owned(),
                    declaration: declaration.clone(),
                });
                state.attempt_seq = self.memory.attempt_seq;
                state.authorities = authorities.clone();
                state.places = self.known_places(now);
                if let Some(entry) = state.names.get_mut(name) {
                    entry.last_attempt = Some(last);
                }
            });
            if !started {
                // Written again with the time this one took on top.
                slack = self.memory.clock.at() - writing;
                continue;
            }
            self.memory.floors.remove(name);
            if first {
                let position = snapshot.declared.position(name).unwrap_or_default();
                current.cursor = Some(Cursor::at(name, position));
            }
            return Start::Order(Attempt {
                seq: self.memory.attempt_seq,
                word,
                record,
                snapshot,
            });
        }
        let detail = "the disk is too slow to write down the wait of an attempt";
        Start::Ended(self.not_sent(&view, name, began, previous.as_ref(), detail))
    }

    /// End a turn that wrote the wait of an attempt and then sent no order.
    /// Without a record in place the name is tried again in ten minutes. A
    /// record that is in place counts, synced or not, but no CA has failed:
    /// what stays is no longer than the wait before it, at least an hour, and
    /// the next backoff is the one this attempt would have had.
    fn not_sent(
        &mut self,
        view: &View,
        name: &str,
        began: At,
        previous: Option<&AttemptRecord>,
        detail: impl ToString,
    ) -> Ended {
        let directory = &view.snapshot.directory;
        let now = self.memory.clock.wall();
        let found = match store::read_attempt(directory, name) {
            AttemptRead::Present(found) if !is_over(&found, now) => found,
            _ => return self.retry(view, name, began, FailKind::Store, detail),
        };
        let unsent = unsent_record(&found, previous, now);
        if let Err(err) = store::write_attempt(directory, name, &unsent) {
            tracing::warn!(
                name,
                error = %err,
                "the wait of an attempt that was not sent may count as a failed one"
            );
        }
        Ended {
            state: "failed",
            kind: Some(FailKind::Store),
            detail: detail.to_string(),
        }
    }

    /// The order and what follows from it.
    async fn attempt(
        &mut self,
        attempt: Attempt,
        prepared: &Prepared,
        name: &str,
        work_deadline: Instant,
        deadline: Instant,
    ) {
        let net = self.net;
        let snapshot = Arc::clone(&attempt.snapshot);
        let mut created: Option<TxtId> = None;
        self.memory.heard.clear();
        let result = match self.memory.account.as_ref() {
            None => Err(OrderFail {
                message: "account is not open".into(),
                kind: FailKind::Internal,
                retry_after: None,
            }),
            Some((_, session)) => AssertUnwindSafe(net.obtain(
                &snapshot,
                session,
                name,
                prepared.dns.as_ref(),
                work_deadline,
                &mut created,
            ))
            .catch_unwind()
            .await
            .unwrap_or_else(|_| {
                tracing::error!(name, "issuance attempt panicked");
                Err(OrderFail {
                    message: "the attempt panicked".into(),
                    kind: FailKind::Internal,
                    retry_after: None,
                })
            }),
        };
        // The certificate is stored and handed over, or the longer wait written
        // down, before the TXT record is deleted. A slow Cloudflare then delays
        // neither.
        let (state, kind) = match result {
            Ok(pem) => self.commit_section(&attempt, name, &pem, deadline).await,
            Err(fail) => {
                // An order that was cut off or panicked may still have heard
                // when it may come back.
                let asked = fail.retry_after.max(self.memory.heard.left());
                self.extend(&attempt, name, asked);
                self.memory.note(name, "failed", &fail.message);
                ("failed", Some(fail.kind))
            }
        };
        let last = LastAttempt {
            seq: Some(attempt.seq),
            state,
            kind,
            ended_unix: Some(self.memory.clock.unix(self.memory.clock.at())),
        };
        self.memory.last.insert(name.to_owned(), last);
        {
            let current = self.shared.lock();
            self.shared.edit(&current, |state| {
                if let Some(entry) = state.names.get_mut(name) {
                    entry.last_attempt = Some(last);
                }
            });
        }
        if let (Some(txt), Some(dns)) = (&created, &prepared.dns) {
            net.delete_txt(&snapshot, &dns.token, name, txt, deadline)
                .await;
        }
    }

    /// Move the end of the recorded wait to a `Retry-After` that asks for more.
    fn extend(&mut self, attempt: &Attempt, name: &str, asked: Option<Duration>) {
        let wall = self.memory.clock.wall();
        let longer = asked.and_then(|asked| extended(&attempt.record, asked, wall));
        if let Some(longer) = longer {
            self.memory
                .lengthen(&attempt.snapshot.directory, name, longer);
        }
    }

    /// Store the certificate if the name still has the issuer that ordered it.
    /// Returns the attempt's state and its kind.
    async fn commit_section(
        &mut self,
        attempt: &Attempt,
        name: &str,
        pem: &[u8],
        deadline: Instant,
    ) -> (&'static str, Option<FailKind>) {
        // Every way out of here but one keeps the wait. The one that ends it
        // removes the record.
        self.extend(attempt, name, self.memory.heard.left());
        let directory = attempt.snapshot.directory.as_path();
        let lock = match store_lock(directory, deadline).await {
            Ok(lock) => lock,
            Err(err) => {
                let detail = format!("certificate dropped: {err}");
                self.memory.note(name, "failed", &detail);
                return ("failed", Some(FailKind::Store));
            }
        };
        let current = self.shared.lock();
        let read = store::read_authority(directory, name);
        self.memory
            .authorities
            .insert(name.to_owned(), read.clone());
        if !still_declared(&current.snapshot, name, attempt.word)
            || read != AuthorityRead::Word(attempt.word)
        {
            self.memory.note(
                name,
                "superseded",
                "the name's issuer changed during the order; its certificate was dropped",
            );
            return ("superseded", None);
        }
        let wall = self.memory.clock.wall();
        let served = self.shared.served.load_full();
        let served = served.stored.get(name);
        let stored = store::store_bundle(&lock, directory, name, pem, served, attempt.word, wall);
        let (material, durable) = match stored {
            Ok(stored) => stored,
            Err(err) => {
                self.memory.note(name, "failed", &err.to_string());
                return ("failed", Some(FailKind::Store));
            }
        };
        // A certificate that is due the moment it arrives keeps its wait, so it
        // is not ordered again at once. So does one a crash could still lose.
        let window = Some((material.not_before, material.not_after));
        let waits = !durable || is_due(window, attempt.snapshot.renew_before, wall);
        if !waits {
            self.memory.floors.remove(name);
            if let Err(err) = store::clear_attempt(directory, name) {
                tracing::error!(name, error = %err, "attempt file was not removed");
            }
        }
        let authorities = self.known_words();
        self.shared
            .edit(&current, |state| state.authorities = authorities);
        drop(current);
        drop(lock);
        let _ = self.stored.send(StoredCert {
            name: name.to_owned(),
            material,
        });
        self.memory.note(
            name,
            if waits {
                "certificate stored; the next order waits"
            } else {
                "certificate stored"
            },
            "",
        );
        ("stored", None)
    }

    /// Delete TXT records an earlier attempt left behind. One cap and one
    /// deadline cover the whole pass, however many names have a journal.
    ///
    /// A pass starts after the name the last one ended on, so records that
    /// cannot be deleted do not keep the journals behind them waiting.
    async fn tidy(&mut self, view: &View) {
        let snapshot = &view.snapshot;
        // Without a token nothing can be deleted. It is looked for again after
        // a reload, or after the time a turn waits before it looks again.
        let now = self.memory.clock.at();
        let missing = self.memory.cleanup_token;
        if missing.is_some_and(|(seen, until)| seen == view.seq && now < until) {
            return;
        }
        let Ok(names) = store::list_name_dirs(&snapshot.directory) else {
            return;
        };
        let first = match self.memory.replayed.as_ref() {
            Some(last) => names.partition_point(|name| name <= last),
            None => 0,
        };
        let mut left: Vec<(&String, TxtId)> = Vec::new();
        for name in names[first..].iter().chain(&names[..first]) {
            let ids = store::read_txt_ids(&snapshot.directory, name).unwrap_or_default();
            left.extend(ids.into_iter().map(|txt| (name, txt)));
            if left.len() >= REPLAY_CAP {
                break;
            }
        }
        if left.is_empty() {
            return;
        }
        let Ok(token) = self.token(snapshot, "cleanup") else {
            self.memory.cleanup_token = Some((view.seq, now + snapshot.pass_interval));
            return;
        };
        let deadline = Instant::now() + CLEANUP_RESERVE.min(snapshot.attempt_budget / 5);
        for (name, txt) in left.into_iter().take(REPLAY_CAP) {
            if Instant::now() >= deadline {
                return;
            }
            self.memory.replayed = Some(name.clone());
            self.net
                .delete_txt(snapshot, &token, name, &txt, deadline)
                .await;
        }
    }
}

fn by_request(snapshot: &Snapshot, name: &str) -> bool {
    let declaration = snapshot.declared.get(name);
    declaration.is_some_and(Declaration::by_request)
}

/// A request does not take a name whose record says that the operator's
/// configuration owned it.
fn is_held(declaration: &Declaration, read: &AuthorityRead) -> bool {
    declaration.by_request()
        && matches!(
            read,
            AuthorityRead::Word(Authority::Dns01 | Authority::Http01)
        )
}

/// Take the store lock, trying again until `until`. Nothing else is held while
/// waiting, so whoever holds the file lock delays no hand-over. A lock that
/// comes free after `until` is let go again: its section would start late.
async fn store_lock(directory: &Path, until: Instant) -> Result<StoreLock, String> {
    loop {
        let taken = StoreLock::try_take(directory);
        if Instant::now() >= until {
            return Err("the store lock was not free in time".into());
        }
        match taken {
            Ok(Some(lock)) => return Ok(lock),
            Ok(None) => tokio::time::sleep_until(until.min(Instant::now() + LOCK_POLL)).await,
            Err(err) => return Err(format!("the store lock cannot be taken: {err}")),
        }
    }
}

/// Whether `word` still is the issuer of the name, also with ACME off. A name
/// that is still declared then gets its certificate stored, not served.
fn still_declared(snapshot: &Snapshot, name: &str, word: Authority) -> bool {
    let declaration = snapshot.declared.get(name);
    declaration.and_then(Declaration::word) == Some(word)
}

/// The kinds an account's wait can have.
fn account_kind(kind: FailKind) -> FailKind {
    match kind {
        FailKind::RateLimited
        | FailKind::CaUnreachable
        | FailKind::Timeout
        | FailKind::Internal => kind,
        _ => FailKind::CaError,
    }
}

/// When a wait that starts at `now` ends. A wait too long to add to the clock
/// ends after [`BACKOFF_MAX`], the longest ordinary wait, instead of not
/// being kept at all.
fn wait_end(now: Instant, wait: Duration) -> Instant {
    now.checked_add(wait).unwrap_or(now + BACKOFF_MAX)
}

/// Whether the wait of a record has passed. The record has whole seconds, and
/// the clock is not rounded for the comparison: up, it would end the wait early.
fn is_over(record: &AttemptRecord, now: SystemTime) -> bool {
    store::from_unix(record.next_permitted_unix).is_some_and(|permitted| now >= permitted)
}

/// The record of a wait that starts at `now`, with the same fallback.
fn attempt_record(now: SystemTime, backoff: Duration) -> AttemptRecord {
    let (next, backoff) = match now.checked_add(backoff) {
        Some(next) => (next, backoff),
        None => (now + BACKOFF_MAX, BACKOFF_MAX),
    };
    AttemptRecord {
        next_permitted_unix: store::unix_secs(next),
        backoff_secs: backoff.as_secs(),
    }
}

/// Whether a record lasts for the whole of its backoff from `start`.
fn covers(record: &AttemptRecord, start: SystemTime) -> bool {
    store::from_unix(record.next_permitted_unix)
        .and_then(|end| end.duration_since(start).ok())
        .is_some_and(|left| left >= Duration::from_secs(record.backoff_secs))
}

/// What the record of an attempt that was not sent becomes. `backoff_secs` is
/// what [`next_backoff`] doubles, so it goes back to what it was before.
fn unsent_record(
    found: &AttemptRecord,
    previous: Option<&AttemptRecord>,
    now: SystemTime,
) -> AttemptRecord {
    let before = previous.map_or(0, |record| record.backoff_secs);
    let wait = Duration::from_secs(before).max(BACKOFF_MIN);
    let again = attempt_record(now, wait).next_permitted_unix;
    AttemptRecord {
        next_permitted_unix: again.min(found.next_permitted_unix),
        backoff_secs: before,
    }
}

/// The record of a `Retry-After` that asks for more than `record` has.
fn extended(record: &AttemptRecord, hint: Duration, now: SystemTime) -> Option<AttemptRecord> {
    // Round a fraction of a second up.
    let hint = Duration::from_secs(
        hint.as_secs()
            .saturating_add(u64::from(hint.subsec_nanos() > 0)),
    );
    let mut longer = attempt_record(now, hint);
    if longer.next_permitted_unix <= record.next_permitted_unix {
        return None;
    }
    longer.backoff_secs = longer.backoff_secs.max(record.backoff_secs);
    Some(longer)
}

fn read_token(snapshot: &Snapshot) -> Result<String, String> {
    if let Some(path) = &snapshot.token_file {
        let bytes = crate::files::read_regular(path, 4096).map_err(|e| e.to_string())?;
        let text = String::from_utf8(bytes).map_err(|_| "token file is not utf-8".to_owned())?;
        let token = text.trim().to_owned();
        if token.is_empty() {
            return Err("cloudflare token file is empty".into());
        }
        return Ok(token);
    }
    match std::env::var("CLOUDFLARE_API_TOKEN") {
        Ok(token) if !token.trim().is_empty() => Ok(token.trim().to_owned()),
        _ => Err("no Cloudflare API token".into()),
    }
}

/// The renewal lead, at most a third of the certificate's life. A short-lived
/// certificate is then not due the moment it is issued.
pub fn capped_lead(
    not_before: SystemTime,
    not_after: SystemTime,
    configured: Duration,
) -> Duration {
    let life = not_after.duration_since(not_before).unwrap_or_default();
    configured.min(life / 3)
}

/// `window` is `(not_before, not_after)` of the usable stored certificate.
pub fn is_due(
    window: Option<(SystemTime, SystemTime)>,
    renew_before: Duration,
    now: SystemTime,
) -> bool {
    let Some((not_before, not_after)) = window else {
        return true;
    };
    let left = not_after.duration_since(now).unwrap_or_default();
    left <= capped_lead(not_before, not_after, renew_before)
}

#[cfg(test)]
mod tests;
