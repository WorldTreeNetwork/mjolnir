//! What the running gateway serves, on a read-only unix socket.
//!
//! The listener holds the status and a table snapshot. It has nothing that
//! can store a route, a certificate, or a counter. Counters move only in
//! [`Writer::begin`] and [`Writer::finish_load`] / [`Writer::finish_refused`].

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream as StdUnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tokio::sync::watch;
use tracing::{info, warn};

use crate::certificates;
use crate::config::{CheckedHost, ConfigError, LoadedConfig, ParsedEndpoint};
use crate::route::{HostClass, RouteTable};

/// The whole answer line, including the `host` member and the newline.
pub const ANSWER_LIMIT: usize = 8 * 1024 * 1024;
const REQUEST_LIMIT: usize = 512;
const READ_LIMIT: Duration = Duration::from_secs(1);
const WRITE_LIMIT: Duration = Duration::from_secs(2);
const PROBE_LIMIT: Duration = Duration::from_millis(250);
/// The command-line client: connecting and each read, and the whole exchange.
const CLI_STEP_LIMIT: Duration = Duration::from_secs(2);
const CLI_LIMIT: Duration = Duration::from_secs(5);
/// Apart from [`PROBE_LIMIT`]. Bounds every other step of bring-up.
const BRING_UP_LIMIT: Duration = Duration::from_secs(5);
const MAX_CONNECTIONS: usize = 4;
const COUNTER_MAX: i64 = i64::MAX;

const TOO_LARGE: &[u8] = b"{\"v\":1,\"error\":\"too_large\"}\n";
const BAD_REQUEST: &[u8] = b"{\"v\":1,\"error\":\"bad_request\"}\n";
/// The store could not be asked about the host. Not "there is none".
const UNAVAILABLE: &[u8] = b"{\"v\":1,\"error\":\"unavailable\"}\n";
const UNSUPPORTED: &[u8] = b"{\"v\":1,\"error\":\"unsupported_version\"}\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectionKind {
    Io,
    Parse,
    Invalid,
    Marker,
    Internal,
}

impl RejectionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Io => "io",
            Self::Parse => "parse",
            Self::Invalid => "invalid",
            Self::Marker => "marker",
            Self::Internal => "internal",
        }
    }

    /// A missing base file is `invalid`: `load_existing` already turns it
    /// into that, and a `Missing` that still surfaces is the same fact.
    pub fn from_load(err: &ConfigError) -> Self {
        match err {
            ConfigError::Io(_) => Self::Io,
            ConfigError::TomlParse(_) => Self::Parse,
            ConfigError::Invalid(_) | ConfigError::InvalidAddr { .. } | ConfigError::Missing => {
                Self::Invalid
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejection {
    pub attempt: i64,
    pub kind: RejectionKind,
}

/// `applied` for one table. Every connection writes these same bytes.
struct Applied {
    body: Vec<u8>,
    /// The marked declaration of each hostname that has one.
    marks: HashMap<String, Mark>,
}

struct Mark {
    kind: &'static str,
    source: String,
}

#[derive(Clone)]
enum Prepared {
    Applied(Arc<Applied>),
    TooLarge,
}

struct State {
    started: i64,
    finished: i64,
    generation: i64,
    rejected: Option<Rejection>,
    prepared: Prepared,
    table: Arc<RouteTable>,
    /// A counter reached its bound, or the gateway is shutting down. No
    /// snapshot is taken from here on, by an accepted connection either.
    closed: bool,
}

struct Inner {
    instance: String,
    state: Mutex<State>,
    /// `State::closed`, for whoever waits on it. A `watch` keeps the value, so
    /// a waiter that arrives after the change still sees it.
    closed: watch::Sender<bool>,
    /// The name this process bound, until it is removed.
    bound: Mutex<Option<Bound>>,
    /// What the `certificates` operation answers from.
    certificates: std::sync::OnceLock<Arc<certificates::View>>,
    /// Held until the process drops this status, so the lock outlives the listener.
    lock_fd: Mutex<Option<OwnedFd>>,
}

/// The directory entry of the socket. Its inode is not the one `fstat` gives
/// for the descriptor: on Linux that one belongs to sockfs.
struct Bound {
    path: PathBuf,
    dev: u64,
    ino: u64,
}

impl Inner {
    fn close(&self) {
        lock_state(&self.state).closed = true;
        self.closed.send_replace(true);
    }

    fn is_closed(&self) -> bool {
        *self.closed.borrow()
    }

    /// `None` once the socket is closed. The check and the copy are under the
    /// one lock that closing takes.
    fn snapshot(&self) -> Option<Snapshot> {
        let state = lock_state(&self.state);
        if state.closed {
            return None;
        }
        Some(Snapshot {
            instance: self.instance.clone(),
            started: state.started,
            finished: state.finished,
            rejected: state.rejected.clone(),
            prepared: state.prepared.clone(),
            table: Arc::clone(&state.table),
        })
    }
}

fn lock_state(mutex: &Mutex<State>) -> MutexGuard<'_, State> {
    mutex.lock().unwrap_or_else(|err| err.into_inner())
}

/// The publisher's half.
#[derive(Clone)]
pub struct Writer {
    inner: Arc<Inner>,
}

/// The listener's half. Reading only.
pub struct Reader {
    inner: Arc<Inner>,
}

impl Reader {
    /// Answer the `certificates` operation from this. Once, before `spawn`.
    pub fn with_certificates(self, view: certificates::View) -> Self {
        let _ = self.inner.certificates.set(Arc::new(view));
        self
    }
}

struct Snapshot {
    instance: String,
    started: i64,
    finished: i64,
    rejected: Option<Rejection>,
    prepared: Prepared,
    table: Arc<RouteTable>,
}

pub struct Listener {
    inner: Arc<Inner>,
    joined: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl Writer {
    /// Raise `started`. The attempt that reaches the bound closes the socket
    /// for the rest of the process. `false` means the bound was reached
    /// before: the caller still reloads, without moving the counters.
    pub fn begin(&self) -> bool {
        let sealed = {
            let mut state = lock_state(&self.inner.state);
            if state.started == COUNTER_MAX {
                return false;
            }
            state.started += 1;
            state.closed |= state.started == COUNTER_MAX;
            state.started == COUNTER_MAX
        };
        if sealed {
            self.inner.closed.send_replace(true);
            warn!(
                event = "serving.sealed",
                "a reload counter reached its bound; the serving socket is closed"
            );
        }
        true
    }

    /// Swap the live table and this snapshot together. `swap` runs under the
    /// status lock and must only store. Drop what `swap` retires, and the
    /// previous prepared bytes, after this returns.
    pub fn finish_load(&self, table: Arc<RouteTable>, loaded: &LoadedConfig, swap: impl FnOnce()) {
        let generation = lock_state(&self.inner.state).started;
        let prepared = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            build_applied(loaded, &table, generation)
        }))
        .unwrap_or_else(|_| {
            warn!(
                event = "serving.build",
                "applied builder panicked; the table still swaps"
            );
            Prepared::TooLarge
        });
        let old = {
            let mut state = lock_state(&self.inner.state);
            swap();
            state.finished = state.started;
            state.generation = state.started;
            state.rejected = None;
            state.table = table;
            std::mem::replace(&mut state.prepared, prepared)
        };
        drop(old);
    }

    pub fn finish_refused(&self, kind: RejectionKind) {
        let mut state = lock_state(&self.inner.state);
        state.finished = state.started;
        state.rejected = Some(Rejection {
            attempt: state.finished,
            kind,
        });
    }
}

/// Startup status for the table about to be served. `None` when the random
/// source fails: the caller serves routes and no socket.
pub fn start(loaded: &LoadedConfig, table: Arc<RouteTable>) -> Option<(Writer, Reader)> {
    let instance = instance_id()?;
    let at_bound = crate::hooks::var("MJOLNIR_TEST_SERVING_AT_BOUND").is_some();
    // The next reload is the one that reaches the bound.
    let count = if at_bound { COUNTER_MAX - 1 } else { 0 };
    let prepared = build_applied(loaded, &table, count);
    let inner = Arc::new(Inner {
        instance,
        state: Mutex::new(State {
            started: count,
            finished: count,
            generation: count,
            rejected: None,
            prepared,
            table,
            closed: false,
        }),
        closed: watch::Sender::new(false),
        bound: Mutex::new(None),
        certificates: Default::default(),
        lock_fd: Mutex::new(None),
    });
    Some((
        Writer {
            inner: Arc::clone(&inner),
        },
        Reader { inner },
    ))
}

fn instance_id() -> Option<String> {
    if crate::hooks::var("MJOLNIR_TEST_SERVING_RANDOM_FAIL").is_some() {
        return None;
    }
    let mut bytes = [0u8; 16];
    File::open("/dev/urandom")
        .ok()?
        .read_exact(&mut bytes)
        .ok()?;
    Some(hex::encode(bytes))
}

/// `$MJOLNIR_GATEWAY_SERVING_SOCKET`, else `$RUNTIME_DIRECTORY/serving.sock`.
pub fn socket_path_from_env() -> Option<PathBuf> {
    match std::env::var_os("MJOLNIR_GATEWAY_SERVING_SOCKET") {
        Some(value) if !value.is_empty() => return Some(PathBuf::from(value)),
        _ => {}
    }
    let dir = std::env::var_os("RUNTIME_DIRECTORY")?;
    if dir.is_empty() {
        None
    } else {
        Some(PathBuf::from(dir).join("serving.sock"))
    }
}

pub fn log_no_socket(reason: &str) {
    warn!(
        event = "serving.down",
        reason, "serving socket was not created"
    );
}

pub fn spawn(reader: Reader) -> Listener {
    let inner = reader.inner;
    let task = Arc::clone(&inner);
    let joined = tokio::spawn(async move {
        let Some(path) = socket_path_from_env() else {
            log_no_socket("not configured");
            return;
        };
        let listener = match bring_up(&task, &path).await {
            Ok(listener) => listener,
            Err(reason) => {
                log_no_socket(&reason);
                return;
            }
        };
        info!(event = "serving.ready", path = %path.display(), "serving socket is listening");
        if let Err(err) = accept_loop(task, listener).await {
            warn!(event = "serving.listener", error = %err, "serving listener ended");
        }
    });
    Listener {
        inner,
        joined: Mutex::new(Some(joined)),
    }
}

impl Listener {
    /// Close the socket and remove its name, also when the listener ended
    /// long before.
    pub async fn shutdown(&self) {
        self.inner.close();
        let handle = self
            .joined
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .take();
        let mut late = None;
        if let Some(mut handle) = handle {
            if tokio::time::timeout(Duration::from_secs(3), &mut handle)
                .await
                .is_err()
            {
                warn!(
                    event = "serving.shutdown",
                    "the serving task did not end in time"
                );
                late = Some(handle);
            }
        }
        let inner = Arc::clone(&self.inner);
        let removed = tokio::task::spawn_blocking(move || {
            let bound = inner
                .bound
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .is_some();
            if bound {
                crate::hooks::gate("serving:shutdown");
                remove_bound(&inner);
            } else {
                // A bring-up that is still at `bind` removes its own name:
                // see `listen_on`.
                info!(event = "serving.shutdown", "no socket name is recorded");
            }
        });
        if let Err(err) = removed.await {
            warn!(event = "serving.shutdown", error = %err, "the socket name was not removed");
        }
        // Whatever else the gateway ends after this keeps the runtime alive
        // for an unknown time. A test makes that outlast the bring-up.
        if let Some(late) =
            late.filter(|_| crate::hooks::var("MJOLNIR_TEST_SERVING_OUTLAST_BRING_UP").is_some())
        {
            if let Err(err) = late.await {
                warn!(event = "serving.shutdown", error = %err, "the serving task failed");
            }
        }
    }
}

async fn bring_up(inner: &Arc<Inner>, path: &Path) -> Result<tokio::net::UnixListener, String> {
    let path = path.to_path_buf();
    let inner = Arc::clone(inner);
    let started = Instant::now();
    tokio::task::spawn_blocking(move || bring_up_blocking(&inner, &path, started))
        .await
        .map_err(|err| format!("bring-up task: {err}"))?
}

fn bring_up_blocking(
    inner: &Inner,
    path: &Path,
    started: Instant,
) -> Result<tokio::net::UnixListener, String> {
    let go_on = |step: &str| -> Result<(), String> {
        if inner.is_closed() {
            Err("shutting down".into())
        } else if started.elapsed() > BRING_UP_LIMIT {
            Err(format!("{step}: bring-up budget"))
        } else {
            Ok(())
        }
    };
    go_on("directory")?;
    let dir = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .ok_or_else(|| "socket path has no directory".to_owned())?;
    check_directory(dir)?;
    let lock = open_lock(&dir.join("serving.lock"))?;
    *inner.lock_fd.lock().unwrap_or_else(|err| err.into_inner()) = Some(lock);
    go_on("lock")?;
    match examine(path)? {
        Examine::Absent => {}
        Examine::Stale => {
            crate::hooks::gate("serving:unlink");
            go_on("unlink")?;
            unlink_path(path)?;
        }
        Examine::Leave => return Err("path is in use".into()),
    }
    go_on("bind")?;
    bind_socket(inner, path)
}

fn check_directory(dir: &Path) -> Result<(), String> {
    let stat = lstat(dir).map_err(|err| format!("directory: {err}"))?;
    if is_link(&stat) || !is_dir(&stat) {
        return Err("directory is not a real directory".into());
    }
    if stat.st_uid != unsafe { libc::geteuid() } {
        return Err("directory is owned by another user".into());
    }
    if stat.st_mode & 0o022 != 0 {
        return Err("directory is writable by group or others".into());
    }
    Ok(())
}

fn open_lock(path: &Path) -> Result<OwnedFd, String> {
    let bytes = c_path(path)?;
    let flags = libc::O_CREAT | libc::O_RDWR | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    let fd = unsafe { libc::open(bytes.as_ptr(), flags, 0o600) };
    if fd < 0 {
        return Err(format!("lock file: {}", io_error()));
    }
    let owned = unsafe { OwnedFd::from_raw_fd(fd) };
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd, &mut stat) } != 0 || (stat.st_mode & libc::S_IFMT) != libc::S_IFREG
    {
        return Err("lock file is not a regular file".into());
    }
    if unsafe { libc::fchmod(fd, 0o600) } != 0 {
        return Err(format!("lock file mode: {}", io_error()));
    }
    if unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err("lock held".into());
    }
    Ok(owned)
}

enum Examine {
    Absent,
    Stale,
    Leave,
}

fn examine(path: &Path) -> Result<Examine, String> {
    info!(event = "serving.path", "examined the socket path");
    let stat = match lstat(path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Examine::Absent),
        Err(err) => return Err(format!("socket path: {err}")),
        Ok(stat) => stat,
    };
    if is_link(&stat) || !is_sock(&stat) {
        return Ok(Examine::Leave);
    }
    if stat.st_uid != unsafe { libc::geteuid() } {
        return Ok(Examine::Leave);
    }
    crate::hooks::gate("serving:probe");
    Ok(match probe(path)? {
        Probe::Refused => Examine::Stale,
        Probe::Live | Probe::Unclear => Examine::Leave,
    })
}

enum Probe {
    Refused,
    Live,
    Unclear,
}

fn probe(path: &Path) -> Result<Probe, String> {
    info!(
        event = "serving.connect",
        "probing a socket already at the path"
    );
    Ok(match connect_within(path, PROBE_LIMIT)? {
        Ok(_) => Probe::Live,
        Err(err) if err.kind() == std::io::ErrorKind::ConnectionRefused => Probe::Refused,
        Err(_) => Probe::Unclear,
    })
}

/// Connect, waiting at most `limit` for a place in the listener's backlog, and
/// as long for each later read and write.
/// The outer error is a socket that could not be set up, which says nothing
/// about the peer. The connect blocks: a non-blocking one does not wait for a
/// full backlog on Linux, it fails at once.
fn connect_within(path: &Path, limit: Duration) -> Result<std::io::Result<StdUnixStream>, String> {
    let bytes = c_path(path)?;
    let addr = unix_addr(&bytes)?;
    let stream = StdUnixStream::from(unix_socket(false)?);
    stream
        .set_write_timeout(Some(limit))
        .and_then(|()| stream.set_read_timeout(Some(limit)))
        .map_err(|err| format!("socket timeout: {err}"))?;
    let rc = unsafe {
        libc::connect(
            stream.as_raw_fd(),
            &addr as *const _ as *const libc::sockaddr,
            addr_len(&bytes),
        )
    };
    Ok(if rc == 0 { Ok(stream) } else { Err(io_error()) })
}

/// A unix stream socket, close-on-exec (U2).
#[cfg(target_os = "linux")]
fn unix_socket(nonblocking: bool) -> Result<OwnedFd, String> {
    let flags = libc::SOCK_CLOEXEC | if nonblocking { libc::SOCK_NONBLOCK } else { 0 };
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | flags, 0) };
    if fd < 0 {
        return Err(format!("socket: {}", io_error()));
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

#[cfg(not(target_os = "linux"))]
fn unix_socket(nonblocking: bool) -> Result<OwnedFd, String> {
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
    if fd < 0 {
        return Err(format!("socket: {}", io_error()));
    }
    let owned = unsafe { OwnedFd::from_raw_fd(fd) };
    set_fd(fd, libc::F_SETFD, libc::FD_CLOEXEC)?;
    if nonblocking {
        set_fd(fd, libc::F_SETFL, libc::O_NONBLOCK)?;
    }
    Ok(owned)
}

#[cfg(not(target_os = "linux"))]
fn set_fd(fd: RawFd, command: i32, value: i32) -> Result<(), String> {
    if unsafe { libc::fcntl(fd, command, value) } < 0 {
        return Err(format!("socket flags: {}", io_error()));
    }
    Ok(())
}

fn bind_socket(inner: &Inner, path: &Path) -> Result<tokio::net::UnixListener, String> {
    let bytes = c_path(path)?;
    let addr = unix_addr(&bytes)?;
    let socket = unix_socket(true)?;
    // Production is Linux. The mode is set on the unbound socket, so the name
    // has it from the moment it exists and nothing is chmod'd by path. macOS
    // refuses fchmod on a socket; a development build goes on without it.
    let mode_set = unsafe { libc::fchmod(socket.as_raw_fd(), 0o600) } == 0;
    if !mode_set && cfg!(target_os = "linux") {
        return Err(format!("socket mode before bind: {}", io_error()));
    }
    let rc = unsafe {
        libc::bind(
            socket.as_raw_fd(),
            &addr as *const _ as *const libc::sockaddr,
            addr_len(&bytes),
        )
    };
    if rc != 0 {
        return Err(format!("bind: {}", io_error()));
    }
    crate::hooks::gate("serving:bound");
    let listening = listen_on(inner, path, socket);
    if listening.is_err() {
        remove_bound(inner);
    }
    listening
}

/// The steps after `bind`. The name is recorded first, so that a failure
/// here, or a shutdown later, can remove it. Only then is the close looked
/// for. `shutdown` closes first and looks for the name second, so whichever
/// of the two comes last sees the other and removes the name. The lock is in
/// `inner`, which both hold.
fn listen_on(
    inner: &Inner,
    path: &Path,
    socket: OwnedFd,
) -> Result<tokio::net::UnixListener, String> {
    let stat = lstat(path).map_err(|err| format!("bound socket: {err}"))?;
    *inner.bound.lock().unwrap_or_else(|err| err.into_inner()) = Some(Bound {
        path: path.to_path_buf(),
        dev: stat.st_dev as u64,
        ino: stat.st_ino,
    });
    if inner.is_closed() {
        return Err("shutting down".into());
    }
    if cfg!(target_os = "linux") && stat.st_mode & 0o777 != 0o600 {
        return Err("bound socket mode was not 0600".into());
    }
    if unsafe { libc::listen(socket.as_raw_fd(), 128) } != 0 {
        return Err(format!("listen: {}", io_error()));
    }
    let listener = std::os::unix::net::UnixListener::from(socket);
    tokio::net::UnixListener::from_std(listener).map_err(|err| format!("listener: {err}"))
}

fn unlink_path(path: &Path) -> Result<(), String> {
    let bytes = c_path(path)?;
    info!(event = "serving.unlink", "removed a stale socket");
    if unsafe { libc::unlink(bytes.as_ptr()) } != 0 {
        let err = io_error();
        if err.kind() != std::io::ErrorKind::NotFound {
            return Err(format!("unlink: {err}"));
        }
    }
    Ok(())
}

/// Remove the name this process bound, if it is still that entry.
fn remove_bound(inner: &Inner) {
    let mut bound = inner.bound.lock().unwrap_or_else(|err| err.into_inner());
    let Some(Bound { path, dev, ino }) = bound.take() else {
        return;
    };
    let Ok(stat) = lstat(&path) else {
        return;
    };
    if (stat.st_dev as u64, stat.st_ino) != (dev, ino) {
        return;
    }
    let removed = c_path(&path).map(|bytes| unsafe { libc::unlink(bytes.as_ptr()) } == 0);
    if removed == Ok(true) {
        info!(
            event = "serving.unlink",
            "removed the socket this process bound"
        );
    } else {
        warn!(
            event = "serving.unlink",
            "the socket this process bound was not removed"
        );
    }
}

/// `fail` is a test's request for an error, once a first connection was served.
/// The kernel gives it: a socket that does not listen takes the listener's
/// descriptor, and `accept` on that is `EINVAL`. Shutting the listener down
/// would not do. A nonblocking accept then gives `EAGAIN` on Linux, for ever.
async fn accept(
    listener: &tokio::net::UnixListener,
    fail: bool,
) -> std::io::Result<(tokio::net::UnixStream, tokio::net::unix::SocketAddr)> {
    if fail {
        let deaf = unix_socket(true).map_err(std::io::Error::other)?;
        if unsafe { libc::dup2(deaf.as_raw_fd(), listener.as_raw_fd()) } < 0 {
            return Err(io_error());
        }
    }
    listener.accept().await
}

/// `Ok` when the socket was closed, an error when the listener failed. The
/// caller logs it, once.
async fn accept_loop(inner: Arc<Inner>, listener: tokio::net::UnixListener) -> std::io::Result<()> {
    let mut closed = inner.closed.subscribe();
    let inflight = Arc::new(AtomicUsize::new(0));
    let hook = crate::hooks::var("MJOLNIR_TEST_SERVING_LISTENER_FAIL").is_some();
    let mut fail = false;
    loop {
        let (stream, _) = tokio::select! {
            biased;
            _ = async { closed.wait_for(|closed| *closed).await.is_ok() } => return Ok(()),
            accepted = accept(&listener, fail) => accepted?,
        };
        let accepted = Instant::now();
        fail = hook;
        if !reserve(&inflight) {
            continue;
        }
        let slot = Slot(Arc::clone(&inflight));
        let inner = Arc::clone(&inner);
        tokio::spawn(async move {
            let _slot = slot;
            if let Some(ms) = crate::hooks::var("MJOLNIR_TEST_SERVING_HANDLER_DELAY_MS") {
                tokio::time::sleep(Duration::from_millis(ms.parse().unwrap_or(0))).await;
            }
            handle(&inner, stream, accepted).await;
        });
    }
}

struct Slot(Arc<AtomicUsize>);
impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn reserve(inflight: &AtomicUsize) -> bool {
    loop {
        let now = inflight.load(Ordering::SeqCst);
        if now >= MAX_CONNECTIONS {
            return false;
        }
        if inflight
            .compare_exchange(now, now + 1, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            return true;
        }
    }
}

/// Both limits run from `accepted`, whenever this first gets to run.
async fn handle(inner: &Inner, stream: tokio::net::UnixStream, accepted: Instant) {
    if !peer_ok(&stream) {
        return;
    }
    if crate::hooks::var("MJOLNIR_TEST_SERVING_PANIC").is_some() {
        static ONCE: AtomicBool = AtomicBool::new(false);
        if !ONCE.swap(true, Ordering::SeqCst) {
            panic!("serving test hook");
        }
    }
    let Some(request) = read_request(&stream, accepted + READ_LIMIT).await else {
        return;
    };
    let reply = match parse_request(&request) {
        Ok(request) => {
            let Some(snapshot) = inner.snapshot() else {
                return;
            };
            match (request.op, inner.certificates.get().cloned()) {
                (Op::Serving, _) => encode(&snapshot, request.host.as_deref()),
                (Op::Certificates, None) => Reply::Fixed(BAD_REQUEST),
                (Op::Certificates, Some(view)) => {
                    let answer = certificates_reply(view, snapshot.instance, request.host);
                    match tokio::time::timeout_at((accepted + WRITE_LIMIT).into(), answer).await {
                        Ok(Some(reply)) => reply,
                        _ => return,
                    }
                }
            }
        }
        Err(error) => Reply::Fixed(error),
    };
    write_reply(&stream, &reply, accepted + WRITE_LIMIT).await;
}

/// Wait until the socket is `ready`. `false` once `deadline` has passed: a
/// timeout polls what it wraps before its timer, so a socket that is ready
/// late still wins there, and the clock is read again after it. The caller
/// then does one read or write that cannot wait.
async fn ready_in_time(
    ready: impl std::future::Future<Output = std::io::Result<()>>,
    deadline: Instant,
) -> bool {
    let ready = tokio::time::timeout_at(deadline.into(), ready).await;
    matches!(ready, Ok(Ok(()))) && Instant::now() < deadline
}

async fn write_reply(stream: &tokio::net::UnixStream, reply: &Reply, deadline: Instant) {
    for part in reply.parts() {
        let mut rest = part;
        while !rest.is_empty() {
            if !ready_in_time(stream.writable(), deadline).await {
                return;
            }
            match stream.try_write(rest) {
                Ok(written) if written > 0 => rest = &rest[written..],
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {}
                _ => return,
            }
        }
    }
}

fn peer_ok(stream: &tokio::net::UnixStream) -> bool {
    let Ok((uid, _)) = peer_cred_raw(stream.as_raw_fd()) else {
        return false;
    };
    peer_allowed(uid, unsafe { libc::geteuid() })
}

/// Root, or this process. Anyone else is closed with nothing read or written.
fn peer_allowed(peer_uid: u32, our_uid: u32) -> bool {
    peer_uid == 0 || peer_uid == our_uid
}

/// The CLI prints the answering pid. `u32::MAX` is the macOS sentinel for
/// "uid was readable, pid was not" (`LOCAL_PEERPID` failed). That is a
/// failure, not a pid to print.
fn peer_pid_for_cli(pid: u32) -> Result<u32, String> {
    if pid == u32::MAX {
        Err("peer credentials unreadable".into())
    } else {
        Ok(pid)
    }
}

/// The limit of a `certificates` answer. A live test lowers it: a debug build
/// on a small machine cannot write out eight MiB within `WRITE_LIMIT`.
fn certificates_limit() -> usize {
    crate::hooks::var("MJOLNIR_TEST_ANSWER_LIMIT")
        .and_then(|limit| limit.parse().ok())
        .unwrap_or(ANSWER_LIMIT)
}

/// The answer about certificates, made on a blocking thread: it looks at the
/// file system for the host, and a whole catalog takes a while to write out.
async fn certificates_reply(
    view: Arc<certificates::View>,
    instance: String,
    host: Option<String>,
) -> Option<Reply> {
    let made = tokio::task::spawn_blocking(move || {
        let now = std::time::SystemTime::now();
        certificates::answer(&view, &instance, host.as_deref(), now, certificates_limit())
    });
    Some(match made.await.ok()? {
        Ok(line) => Reply::Built(line),
        Err(certificates::Fault::TooLarge) => Reply::Fixed(TOO_LARGE),
        Err(certificates::Fault::Unavailable) => Reply::Fixed(UNAVAILABLE),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Serving,
    Certificates,
}

struct ParsedRequest {
    op: Op,
    host: Option<String>,
}

fn parse_request(bytes: &[u8]) -> Result<ParsedRequest, &'static [u8]> {
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| BAD_REQUEST)?;
    let object = value.as_object().ok_or(BAD_REQUEST)?;
    let version = object.get("v").ok_or(BAD_REQUEST)?;
    if !matches!(version.as_u64(), Some(1)) {
        return Err(UNSUPPORTED);
    }
    let op = match object.get("op").and_then(|value| value.as_str()) {
        Some("serving") => Op::Serving,
        Some("certificates") => Op::Certificates,
        _ => return Err(BAD_REQUEST),
    };
    let host = match object.get("host") {
        None => None,
        Some(value) => {
            let text = value.as_str().ok_or(BAD_REQUEST)?;
            if text.len() > 253 {
                return Err(BAD_REQUEST);
            }
            Some(text.to_owned())
        }
    };
    Ok(ParsedRequest { op, host })
}

/// One answer line. The large part is the prepared one, not a copy.
enum Reply {
    Fixed(&'static [u8]),
    Built(Vec<u8>),
    Answer {
        prefix: String,
        applied: Arc<Applied>,
        tail: String,
    },
}

impl Reply {
    fn parts(&self) -> [&[u8]; 3] {
        match self {
            Self::Fixed(line) => [line, b"", b""],
            Self::Built(line) => [line, b"", b""],
            Self::Answer {
                prefix,
                applied,
                tail,
            } => [prefix.as_bytes(), &applied.body, tail.as_bytes()],
        }
    }
}

/// The line up to the value of `applied`.
fn line_prefix(
    instance: &str,
    started: i64,
    finished: i64,
    rejected: Option<&Rejection>,
) -> String {
    let rejected = match rejected {
        None => "null".to_owned(),
        Some(rejection) => format!(
            "{{\"attempt\":{},\"kind\":\"{}\"}}",
            rejection.attempt,
            rejection.kind.as_str()
        ),
    };
    format!(
        "{{\"v\":1,\"instance\":\"{instance}\",\"reload\":{{\"started\":{started},\"finished\":{finished},\"rejected\":{rejected}}},\"applied\":"
    )
}

fn encode(snapshot: &Snapshot, host: Option<&str>) -> Reply {
    let Prepared::Applied(applied) = &snapshot.prepared else {
        return Reply::Fixed(TOO_LARGE);
    };
    let prefix = line_prefix(
        &snapshot.instance,
        snapshot.started,
        snapshot.finished,
        snapshot.rejected.as_ref(),
    );
    let mut tail = host
        .map(|name| host_member(&snapshot.table, &applied.marks, name))
        .unwrap_or_default();
    tail.push_str("}\n");
    if prefix.len() + applied.body.len() + tail.len() > ANSWER_LIMIT {
        return Reply::Fixed(TOO_LARGE);
    }
    Reply::Answer {
        prefix,
        applied: Arc::clone(applied),
        tail,
    }
}

fn host_member(table: &RouteTable, marks: &HashMap<String, Mark>, name: &str) -> String {
    let (declared, apex) = match table.classify_host(name) {
        HostClass::Local(route) => (
            Some(crate::config::declared_fqdn(&route.apex, &route.subdomain)),
            Some(route.apex.as_str()),
        ),
        HostClass::Alias(alias) => (
            Some(crate::config::declared_fqdn(&alias.apex, &alias.subdomain)),
            Some(alias.apex.as_str()),
        ),
        HostClass::Iroh { apex, .. } | HostClass::Parked { apex, .. } => {
            (None, Some(apex.suffix.as_str()))
        }
        HostClass::Reject => (None, table.host_apex(name).map(|apex| apex.suffix.as_str())),
    };
    let serving = declared.and_then(|fqdn| {
        let mark = marks.get(&fqdn)?;
        Some(serde_json::json!({
            "fqdn": fqdn,
            "kind": mark.kind,
            "source": mark.source,
        }))
    });
    let member = serde_json::json!({
        "name": name,
        "class": table.class_word(name),
        "apex": apex,
        "serving": serving,
    });
    format!(",\"host\":{member}")
}

fn build_applied(loaded: &LoadedConfig, table: &RouteTable, generation: i64) -> Prepared {
    build_from(loaded, loaded.hosts.iter(), table, generation)
}

/// `applied`, bounded by the shortest line this load can be answered with:
/// at rest at its own generation, nothing refused, no `host`. Every other
/// line around it is measured in [`encode`]. It stops before the first
/// declaration that does not fit and stores `too_large`, never a shorter list.
fn build_from<'a>(
    loaded: &LoadedConfig,
    hosts: impl Iterator<Item = &'a CheckedHost>,
    table: &RouteTable,
    generation: i64,
) -> Prepared {
    let around = line_prefix(&"0".repeat(32), generation, generation, None).len() + "}\n".len();
    let room = ANSWER_LIMIT - around;
    let mut marks = HashMap::new();
    let mut body = format!(
        "{{\"generation\":{generation},\"digest\":{},\"apexes\":[",
        serde_json::Value::from(loaded.digest.as_str())
    );
    for (index, apex) in loaded.apexes.iter().enumerate() {
        let entry = serde_json::json!({
            "suffix": apex.suffix,
            "fallthrough": apex.fallthrough.as_str(),
        })
        .to_string();
        if !push_entry(&mut body, &entry, index > 0, room) {
            return Prepared::TooLarge;
        }
    }
    body.push_str("],\"hosts\":[");
    for (index, host) in hosts.enumerate() {
        let serving = mark_serving(host, table, &mut marks);
        let entry = host_value(host, serving).to_string();
        if !push_entry(&mut body, &entry, index > 0, room) {
            return Prepared::TooLarge;
        }
    }
    body.push_str("]}");
    if body.len() > room {
        return Prepared::TooLarge;
    }
    Prepared::Applied(Arc::new(Applied {
        body: body.into_bytes(),
        marks,
    }))
}

/// Append `entry` if it and the closing `]}` still fit.
fn push_entry(body: &mut String, entry: &str, comma: bool, room: usize) -> bool {
    if body.len() + usize::from(comma) + entry.len() + "]}".len() > room {
        return false;
    }
    if comma {
        body.push(',');
    }
    body.push_str(entry);
    true
}

fn mark_serving(host: &CheckedHost, table: &RouteTable, marks: &mut HashMap<String, Mark>) -> bool {
    if marks.contains_key(&host.fqdn) {
        return false;
    }
    let serves = match table.classify_host(&host.fqdn) {
        HostClass::Local(_) => host.kind == "route",
        HostClass::Alias(_) => host.kind == "alias",
        _ => false,
    };
    if serves {
        marks.insert(
            host.fqdn.clone(),
            Mark {
                kind: host.kind,
                source: host.source.clone(),
            },
        );
    }
    serves
}

fn host_value(host: &CheckedHost, serving: bool) -> serde_json::Value {
    let mut value = serde_json::json!({
        "fqdn": host.fqdn,
        "kind": host.kind,
        "source": host.source,
        "backend": host.backend,
        "serving": serving,
    });
    match &host.endpoint {
        Some(ParsedEndpoint::Tcp { ip, port, scope }) => {
            let mut tcp = serde_json::json!({"ip": ip, "port": port});
            if let Some(scope) = scope {
                tcp["scope"] = serde_json::json!(scope);
            }
            value["tcp"] = tcp;
        }
        Some(ParsedEndpoint::Unix(path)) => {
            value["unix"] = serde_json::json!(path);
        }
        None => {}
    }
    value
}

pub fn run_cli(
    host: Option<&str>,
    socket: Option<&Path>,
) -> Result<(), Box<dyn std::error::Error>> {
    let path = socket
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("/run/mjolnir-gateway/serving.sock"));
    match exchange(&path, host) {
        Ok((line, pid)) => {
            let mut out = std::io::stdout().lock();
            out.write_all(&line)?;
            out.flush()?;
            eprintln!("{pid}");
            Ok(())
        }
        Err(reason) => {
            eprintln!("{}", one_line(&reason));
            std::process::exit(1);
        }
    }
}

/// Ask at `path`: the answer line, whole and checked, and the process id of
/// the listener.
pub fn exchange(path: &Path, host: Option<&str>) -> Result<(Vec<u8>, u32), String> {
    let deadline = Instant::now() + CLI_LIMIT;
    let mut stream = connect_within(path, CLI_STEP_LIMIT)?.map_err(|err| err.to_string())?;
    let (_uid, pid) =
        peer_cred_raw(stream.as_raw_fd()).map_err(|_| "peer credentials unreadable".to_owned())?;
    let pid = peer_pid_for_cli(pid)?;
    let mut request = serde_json::json!({"v": 1, "op": "serving"});
    if let Some(host) = host {
        request["host"] = serde_json::Value::String(host.to_owned());
    }
    stream
        .write_all(format!("{request}\n").as_bytes())
        .map_err(|err| format!("request: {err}"))?;
    let mut line = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        if Instant::now() >= deadline {
            return Err("the answer did not end in time".into());
        }
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => line.extend_from_slice(&chunk[..read]),
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(err) => return Err(format!("answer: {err}")),
        }
        if line.len() > ANSWER_LIMIT {
            return Err("the answer is longer than 8 MiB".into());
        }
    }
    check_answer(&line, host.is_some())?;
    Ok((line, pid))
}

/// One complete line that is a version 1 answer and not an error.
fn check_answer(line: &[u8], named: bool) -> Result<(), String> {
    if line.is_empty() {
        return Err("no answer".into());
    }
    let text = match line.iter().position(|byte| *byte == b'\n') {
        None => return Err("the answer ended before its newline".into()),
        Some(end) if end + 1 < line.len() => {
            return Err("the answer goes on after its first newline".into())
        }
        Some(end) => &line[..end],
    };
    let value: serde_json::Value = serde_json::from_slice(text)
        .map_err(|err| format!("the answer is not one JSON line: {err}"))?;
    if let Some(error) = value.get("error") {
        return Err(error.as_str().unwrap_or("unnamed error").to_owned());
    }
    let applied = &value["applied"];
    let whole = value["v"] == 1
        && value["instance"].is_string()
        && value["reload"]["started"].is_i64()
        && value["reload"]["finished"].is_i64()
        && value["reload"].get("rejected").is_some()
        && applied["generation"].is_i64()
        && applied["digest"].is_string()
        && applied["apexes"].is_array()
        && applied["hosts"].is_array()
        && value["host"].is_object() == named;
    if whole {
        Ok(())
    } else {
        Err("the answer is not a version 1 answer".into())
    }
}

fn one_line(text: &str) -> String {
    text.lines().next().unwrap_or(text).to_owned()
}

/// The request without its newline, or `None` when it is late, too long or
/// cut off.
async fn read_request(stream: &tokio::net::UnixStream, deadline: Instant) -> Option<Vec<u8>> {
    let mut line = [0u8; REQUEST_LIMIT];
    let mut filled = 0;
    while filled < REQUEST_LIMIT {
        if !ready_in_time(stream.readable(), deadline).await {
            return None;
        }
        if crate::hooks::var("MJOLNIR_TEST_SERVING_LOG_READS").is_some() {
            info!(event = "serving.read", "reading a request");
        }
        let end = match stream.try_read(&mut line[filled..]) {
            Ok(read) if read > 0 => filled + read,
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => continue,
            _ => return None,
        };
        if Instant::now() >= deadline {
            return None;
        }
        if let Some(at) = line[filled..end].iter().position(|byte| *byte == b'\n') {
            return Some(line[..filled + at].to_vec());
        }
        filled = end;
    }
    None
}

fn c_path(path: &Path) -> Result<std::ffi::CString, String> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(|_| "path contains NUL".into())
    }
}

fn addr_len(bytes: &std::ffi::CStr) -> libc::socklen_t {
    (std::mem::size_of::<libc::sa_family_t>() + bytes.to_bytes_with_nul().len()) as libc::socklen_t
}

fn unix_addr(bytes: &std::ffi::CStr) -> Result<libc::sockaddr_un, String> {
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    let path = bytes.to_bytes_with_nul();
    if path.len() > addr.sun_path.len() {
        return Err("socket path is too long".into());
    }
    for (slot, byte) in addr.sun_path.iter_mut().zip(path) {
        *slot = *byte as libc::c_char;
    }
    #[cfg(target_os = "macos")]
    {
        addr.sun_len = addr_len(bytes) as u8;
    }
    Ok(addr)
}

fn lstat(path: &Path) -> std::io::Result<libc::stat> {
    let bytes =
        c_path(path).map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidInput, err))?;
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::lstat(bytes.as_ptr(), &mut stat) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(stat)
}

fn is_link(stat: &libc::stat) -> bool {
    (stat.st_mode & libc::S_IFMT) == libc::S_IFLNK
}
fn is_dir(stat: &libc::stat) -> bool {
    (stat.st_mode & libc::S_IFMT) == libc::S_IFDIR
}
fn is_sock(stat: &libc::stat) -> bool {
    (stat.st_mode & libc::S_IFMT) == libc::S_IFSOCK
}

fn io_error() -> std::io::Error {
    std::io::Error::last_os_error()
}

fn peer_cred_raw(fd: RawFd) -> Result<(u32, u32), ()> {
    #[cfg(target_os = "linux")]
    {
        let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        let rc = unsafe {
            libc::getsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                &mut cred as *mut libc::ucred as *mut libc::c_void,
                &mut len,
            )
        };
        if rc != 0 {
            return Err(());
        }
        Ok((cred.uid, cred.pid as u32))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let mut uid: libc::uid_t = 0;
        let mut gid: libc::gid_t = 0;
        if unsafe { libc::getpeereid(fd, &mut uid, &mut gid) } != 0 {
            return Err(());
        }
        let mut pid: libc::pid_t = -1;
        let mut len = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
        let rc = unsafe {
            libc::getsockopt(
                fd,
                0,
                0x002,
                &mut pid as *mut libc::pid_t as *mut libc::c_void,
                &mut len,
            )
        };
        if rc != 0 {
            return Ok((uid, u32::MAX));
        }
        let _ = gid;
        Ok((uid, pid as u32))
    }
}

/// Retire an `ArcSwap` slot and hand the previous value back so the caller
/// can drop it outside the status lock.
pub fn retire<T>(slot: &arc_swap::ArcSwap<T>, next: Arc<T>) -> Arc<T> {
    slot.swap(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const APEX: &str = "[[domain]]\nsuffix = \"example.com\"\nfallthrough = \"none\"\n";
    const ASK: &[u8] = b"{\"v\":1,\"op\":\"serving\"}\n";

    fn load(text: &str) -> (LoadedConfig, Arc<RouteTable>) {
        let loaded = crate::config::load_from_toml_str(text).unwrap().config;
        let table = Arc::new(RouteTable::from_config(&loaded));
        (loaded, table)
    }

    fn one_route() -> (LoadedConfig, Arc<RouteTable>) {
        load(&format!(
            "{APEX}[[route]]\napex = \"example.com\"\nsubdomain = \"a\"\nbackend = \"127.0.0.1:1\"\n"
        ))
    }

    #[test]
    fn tg36_the_certificates_have_the_limit_of_the_socket() {
        assert_eq!(certificates_limit(), 8 * 1024 * 1024);
    }

    fn line(reply: &Reply) -> Vec<u8> {
        reply.parts().concat()
    }

    /// The line D1 describes for `one_route` with `backend`, written out here
    /// and not taken from the builder. `host` is a rejected name.
    fn line_by_hand(instance: &str, digest: &str, backend: &str, host: Option<&str>) -> String {
        let host = host
            .map(|name| {
                format!(
                    r#","host":{{"name":"{name}","class":"reject","apex":null,"serving":null}}"#
                )
            })
            .unwrap_or_default();
        format!(
            concat!(
                r#"{{"v":1,"instance":"{}","reload":{{"started":0,"finished":0,"rejected":null}},"#,
                r#""applied":{{"generation":0,"digest":"{}","#,
                r#""apexes":[{{"suffix":"example.com","fallthrough":"none"}}],"#,
                r#""hosts":[{{"fqdn":"a.example.com","kind":"route","source":"{}","backend":"{}","#,
                r#""serving":true,"tcp":{{"ip":"127.0.0.1","port":1}}}}]}}{}}}"#,
                "\n"
            ),
            instance, digest, "gateway.toml", backend, host
        )
    }

    /// Lines of 8 MiB less one byte, 8 MiB, and one byte more. The length is
    /// counted on the line written by hand.
    #[test]
    fn the_limit_is_the_length_of_the_actual_line() {
        const EIGHT_MIB: usize = 8_388_608;
        let long_name = "h".repeat(253);
        for host in [None, Some(long_name.as_str())] {
            let (mut loaded, table) = one_route();
            loaded.hosts[0].source = "gateway.toml".into();
            let empty = line_by_hand(&"0".repeat(32), &loaded.digest, "", host).len();
            for (length, fits) in [
                (EIGHT_MIB - 81, true),
                (EIGHT_MIB - 1, true),
                (EIGHT_MIB, true),
                (EIGHT_MIB + 1, false),
            ] {
                loaded.hosts[0].backend = "b".repeat(length - empty);
                let (_writer, reader) = start(&loaded, Arc::clone(&table)).unwrap();
                let snapshot = reader.inner.snapshot().unwrap();
                let got = line(&encode(&snapshot, host));
                if !fits {
                    assert_eq!(got, TOO_LARGE, "{length} bytes, host {}", host.is_some());
                    // Without the member the same load is still answered.
                    if host.is_some() {
                        assert_ne!(line(&encode(&snapshot, None)), TOO_LARGE);
                    }
                    continue;
                }
                assert_eq!(got.len(), length, "host {}", host.is_some());
                let by_hand = line_by_hand(
                    &snapshot.instance,
                    &loaded.digest,
                    &loaded.hosts[0].backend,
                    host,
                );
                let got: serde_json::Value = serde_json::from_slice(&got).unwrap();
                let by_hand: serde_json::Value = serde_json::from_str(&by_hand).unwrap();
                assert!(
                    got == by_hand,
                    "the line of {length} bytes is another answer"
                );
            }
        }
    }

    #[test]
    fn a_line_that_only_fits_at_rest_is_too_large_after_a_refusal() {
        let (mut loaded, table) = one_route();
        loaded.hosts[0].source = "gateway.toml".into();
        let empty = line_by_hand(&"0".repeat(32), &loaded.digest, "", None).len();
        loaded.hosts[0].backend = "b".repeat(8_388_608 - empty);
        let (writer, reader) = start(&loaded, table).unwrap();
        assert_ne!(
            line(&encode(&reader.inner.snapshot().unwrap(), None)),
            TOO_LARGE
        );
        assert!(writer.begin());
        writer.finish_refused(RejectionKind::Io);
        assert_eq!(
            line(&encode(&reader.inner.snapshot().unwrap(), None)),
            TOO_LARGE
        );
    }

    #[test]
    fn the_builder_stops_at_the_first_declaration_that_does_not_fit() {
        let (mut loaded, table) = one_route();
        loaded.hosts[0].backend = "b".repeat(1024 * 1024);
        let host = loaded.hosts[0].clone();
        let mut taken = 0;
        let many = std::iter::repeat_n(&host, 1000).inspect(|_| taken += 1);
        assert!(matches!(
            build_from(&loaded, many, &table, 0),
            Prepared::TooLarge
        ));
        assert_eq!(taken, 8, "seven of these fit, the eighth passes 8 MiB");
    }

    #[test]
    fn answers_share_the_prepared_bytes() {
        let (loaded, table) = one_route();
        let (_writer, reader) = start(&loaded, table).unwrap();
        // All three are alive together, so equal means the same bytes.
        let replies = [None, None, Some("a.example.com")]
            .map(|host| encode(&reader.inner.snapshot().unwrap(), host));
        let bodies = replies.each_ref().map(|reply| reply.parts()[1].as_ptr());
        assert_eq!(bodies, [bodies[0]; 3]);
    }

    /// The declaration behind a name is looked up, not searched for in the
    /// prepared text. Here that text is not even JSON.
    #[test]
    fn a_named_host_does_not_decode_the_inventory() {
        let (loaded, table) = one_route();
        let Prepared::Applied(built) = build_applied(&loaded, &table, 0) else {
            panic!("too large");
        };
        let built = Arc::into_inner(built).unwrap();
        let snapshot = Snapshot {
            instance: String::new(),
            started: 0,
            finished: 0,
            rejected: None,
            prepared: Prepared::Applied(Arc::new(Applied {
                body: b"!".to_vec(),
                marks: built.marks,
            })),
            table,
        };
        let Reply::Answer { tail, .. } = encode(&snapshot, Some("A.example.com.")) else {
            panic!("no answer");
        };
        let host: serde_json::Value = serde_json::from_str(&format!("{{{}", &tail[1..])).unwrap();
        assert_eq!(host["host"]["class"], "local");
        assert_eq!(host["host"]["serving"]["fqdn"], "a.example.com");
        assert_eq!(host["host"]["serving"]["kind"], "route");
        assert_eq!(host["host"]["serving"]["source"], loaded.hosts[0].source);
    }

    #[test]
    fn a_rejected_name_keeps_its_apex_however_it_is_written() {
        let (_loaded, table) = one_route();
        for name in [
            "x.example.com",
            "x.example.com.",
            "X.Example.com.:443",
            " x.example.com. ",
        ] {
            let member = host_member(&table, &HashMap::new(), name);
            let host: serde_json::Value =
                serde_json::from_str(&format!("{{{}}}", &member[1..])).unwrap();
            assert_eq!(host["host"]["class"], "reject", "{name:?}");
            assert_eq!(host["host"]["apex"], "example.com", "{name:?}");
        }
        let member = host_member(&table, &HashMap::new(), "x.other.test.");
        assert!(member.contains(r#""apex":null"#), "{member}");
    }

    async fn all_of(mut stream: tokio::net::UnixStream) -> Vec<u8> {
        let mut got = Vec::new();
        stream.read_to_end(&mut got).await.unwrap();
        got
    }

    #[tokio::test]
    async fn an_expired_request_is_neither_read_nor_answered() {
        let (loaded, table) = one_route();
        let (_writer, reader) = start(&loaded, table).unwrap();
        for (late, answered) in [(0, true), (1100, false)] {
            let (mut client, server) = tokio::net::UnixStream::pair().unwrap();
            client.write_all(ASK).await.unwrap();
            let accepted = Instant::now() - Duration::from_millis(late);
            handle(&reader.inner, server, accepted).await;
            let mut got = Vec::new();
            // A close with the request unread is a reset on Linux.
            let end = client.read_to_end(&mut got).await;
            assert_eq!(!got.is_empty(), answered, "{late} ms late: {end:?}");
        }
        // The answer was ready, and its time had passed.
        let (client, server) = tokio::net::UnixStream::pair().unwrap();
        write_reply(&server, &Reply::Fixed(BAD_REQUEST), Instant::now()).await;
        drop(server);
        assert!(all_of(client).await.is_empty());
    }

    /// A wait that began in time and whose socket is ready only after the
    /// deadline. This runtime has one thread, and the test blocks it over the
    /// deadline: the next poll finds the socket and the timer both ready.
    #[tokio::test]
    async fn what_is_ready_after_the_deadline_is_neither_read_nor_written() {
        let left = Duration::from_millis(500);
        let (loaded, table) = one_route();
        let (_writer, reader) = start(&loaded, table).unwrap();
        for late in [false, true] {
            let (mut client, server) = tokio::net::UnixStream::pair().unwrap();
            let accepted = Instant::now() + left - READ_LIMIT;
            let inner = Arc::clone(&reader.inner);
            let task = tokio::spawn(async move { handle(&inner, server, accepted).await });
            tokio::time::sleep(left / 10).await;
            assert!(!task.is_finished(), "it did not wait for the request");
            if late {
                std::thread::sleep(left);
            }
            assert_eq!(client.try_write(ASK).unwrap(), ASK.len());
            task.await.unwrap();
            let mut got = Vec::new();
            let end = client.read_to_end(&mut got).await;
            assert_eq!(got.is_empty(), late, "{end:?}");
        }

        let long: &'static [u8] = Box::leak(vec![b'x'; 4 * 1024 * 1024].into_boxed_slice());
        for late in [false, true] {
            let (mut client, server) = tokio::net::UnixStream::pair().unwrap();
            let deadline = Instant::now() + left;
            let task = tokio::spawn(async move {
                write_reply(&server, &Reply::Fixed(long), deadline).await;
            });
            tokio::time::sleep(left / 10).await;
            assert!(!task.is_finished(), "it did not wait for the client");
            if late {
                std::thread::sleep(left);
            }
            // What was sent in time. There is room for more afterwards.
            let mut sent = 0;
            let mut chunk = [0u8; 64 * 1024];
            while let Ok(read) = client.try_read(&mut chunk) {
                sent += read;
            }
            assert!(sent > 0 && sent < long.len());
            let mut more = Vec::new();
            client.read_to_end(&mut more).await.unwrap();
            task.await.unwrap();
            assert_eq!(more.is_empty(), late, "{} bytes more", more.len());
        }
    }

    #[tokio::test]
    async fn a_connection_accepted_before_the_bound_gets_no_snapshot_after_it() {
        let (loaded, table) = one_route();
        let (writer, reader) = start(&loaded, table).unwrap();
        lock_state(&writer.inner.state).started = COUNTER_MAX - 1;
        lock_state(&writer.inner.state).finished = COUNTER_MAX - 1;
        assert!(reader.inner.snapshot().is_some());
        let (mut client, server) = tokio::net::UnixStream::pair().unwrap();
        let accepted = Instant::now();
        assert!(
            writer.begin(),
            "the attempt that reaches the bound is counted"
        );
        client.write_all(ASK).await.unwrap();
        handle(&reader.inner, server, accepted).await;
        assert!(accepted.elapsed() < READ_LIMIT, "too slow to show anything");
        assert!(all_of(client).await.is_empty());
        writer.finish_refused(RejectionKind::Io);
        assert!(!writer.begin(), "a counter never passes its bound");
        assert_eq!(lock_state(&writer.inner.state).started, COUNTER_MAX);
        assert!(reader.inner.snapshot().is_none());
    }

    /// The close lands anywhere around the listener's check and its wait.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_close_at_any_moment_ends_the_listener() {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        for round in 0..2000 {
            let (loaded, table) = one_route();
            let (_writer, reader) = start(&loaded, table).unwrap();
            let listener =
                tokio::net::UnixListener::bind(dir.path().join(round.to_string())).unwrap();
            let task = tokio::spawn(accept_loop(Arc::clone(&reader.inner), listener));
            for _ in 0..round % 50 {
                std::hint::spin_loop();
            }
            reader.inner.close();
            tokio::time::timeout(Duration::from_secs(10), task)
                .await
                .unwrap_or_else(|_| panic!("round {round}: the close was missed"))
                .unwrap()
                .unwrap();
        }
    }

    /// U2, on both systems. The live test reads the same two flags of the
    /// running process from `/proc`.
    #[tokio::test]
    async fn the_listener_and_the_lock_are_close_on_exec() {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let (loaded, table) = one_route();
        let (_writer, reader) = start(&loaded, table).unwrap();
        let path = dir.path().join("s.sock");
        let listener = bring_up(&reader.inner, &path).await.unwrap();
        let lock = reader
            .inner
            .lock_fd
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .as_raw_fd();
        for (what, fd) in [("listener", listener.as_raw_fd()), ("lock", lock)] {
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
            assert!(flags >= 0);
            assert_ne!(
                flags & libc::FD_CLOEXEC,
                0,
                "the {what} is not close-on-exec"
            );
        }
        let nonblocking = unsafe { libc::fcntl(listener.as_raw_fd(), libc::F_GETFL) };
        assert_ne!(nonblocking & libc::O_NONBLOCK, 0);
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn a_socket_flag_that_cannot_be_set_is_an_error() {
        assert!(set_fd(-1, libc::F_SETFD, libc::FD_CLOEXEC).is_err());
        assert!(set_fd(-1, libc::F_SETFL, libc::O_NONBLOCK).is_err());
    }

    #[test]
    fn only_a_whole_answer_is_an_answer() {
        let (loaded, table) = one_route();
        let (_writer, reader) = start(&loaded, table).unwrap();
        let snapshot = reader.inner.snapshot().unwrap();
        let plain = line(&encode(&snapshot, None));
        let named = line(&encode(&snapshot, Some("a.example.com")));
        assert_eq!(check_answer(&plain, false), Ok(()));
        assert_eq!(check_answer(&named, true), Ok(()));
        assert!(
            check_answer(&plain, true).is_err(),
            "the host was asked for"
        );
        assert_eq!(check_answer(BAD_REQUEST, false), Err("bad_request".into()));
        for cut in 0..plain.len() {
            assert!(check_answer(&plain[..cut], false).is_err(), "{cut} bytes");
        }
        for bad in ["{}\n", "null\n", "[]\n", "{\"v\":1}\n", "\n", "nonsense\n"] {
            assert!(check_answer(bad.as_bytes(), false).is_err(), "{bad:?}");
        }
        // One line: the first newline is the last byte. JSON itself would
        // take a newline between two members, or after the end.
        let mut split = plain.clone();
        split.insert(
            plain.iter().position(|byte| *byte == b',').unwrap() + 1,
            b'\n',
        );
        assert!(serde_json::from_slice::<serde_json::Value>(&split).is_ok());
        for more in [
            split,
            [&plain[..], b"\n"].concat(),
            [&plain[..], b" "].concat(),
            [&plain[..], &plain[..]].concat(),
        ] {
            let err = check_answer(&more, false).unwrap_err();
            assert!(err.contains("after its first newline"), "{err}");
        }
    }

    #[test]
    fn an_unreadable_peer_pid_is_not_printed() {
        let err = peer_pid_for_cli(u32::MAX).unwrap_err();
        assert!(err.contains("peer credentials unreadable"), "{err}");
        assert_eq!(peer_pid_for_cli(1).unwrap(), 1);
    }

    #[test]
    fn root_and_the_same_user_are_allowed() {
        assert!(peer_allowed(0, 55));
        assert!(peer_allowed(55, 55));
        assert!(!peer_allowed(56, 55));
    }
}
