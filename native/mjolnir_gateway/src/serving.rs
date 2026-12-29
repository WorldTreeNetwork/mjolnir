//! What the running gateway serves, on a read-only unix socket.
//!
//! The listener holds the status and a table snapshot. It has nothing that
//! can store a route, a certificate, or a counter. Counters move only in
//! [`Writer::begin`] and [`Writer::finish_load`] / [`Writer::finish_refused`].

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Notify;
use tracing::{info, warn};

use crate::config::{CheckedHost, ConfigError, LoadedConfig, ParsedEndpoint};
use crate::route::{HostClass, RouteTable};

/// The whole answer line, including the `host` member and the newline.
pub const ANSWER_LIMIT: usize = 8 * 1024 * 1024;
const REQUEST_LIMIT: usize = 512;
const READ_LIMIT: Duration = Duration::from_secs(1);
const WRITE_LIMIT: Duration = Duration::from_secs(2);
const PROBE_LIMIT: Duration = Duration::from_millis(250);
/// Apart from [`PROBE_LIMIT`]. Bounds every other step of bring-up.
const BRING_UP_LIMIT: Duration = Duration::from_secs(5);
const MAX_CONNECTIONS: usize = 4;
const COUNTER_MAX: i64 = i64::MAX;

const TOO_LARGE: &[u8] = b"{\"v\":1,\"error\":\"too_large\"}\n";
const BAD_REQUEST: &[u8] = b"{\"v\":1,\"error\":\"bad_request\"}\n";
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

#[derive(Clone)]
pub enum Prepared {
    Applied(Arc<[u8]>),
    TooLarge,
}

struct State {
    started: i64,
    finished: i64,
    generation: i64,
    rejected: Option<Rejection>,
    prepared: Prepared,
    table: Arc<RouteTable>,
}

struct Inner {
    instance: String,
    state: Mutex<State>,
    /// A counter reached its bound. The listener closes and stays closed.
    sealed: AtomicBool,
    /// Shutdown has been asked. Distinct from [`Self::sealed`].
    halt: AtomicBool,
    stop: Notify,
    bound: Mutex<Option<(u64, u64)>>,
    /// Held until the process drops this status, so the lock outlives the listener.
    lock_fd: Mutex<Option<OwnedFd>>,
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
    /// Raise `started`. `false` means a counter is already at its bound: the
    /// socket is closed for the rest of the process and the caller still
    /// reloads, without moving the counters.
    pub fn begin(&self) -> bool {
        let mut state = lock_state(&self.inner.state);
        if state.started >= COUNTER_MAX || state.finished >= COUNTER_MAX {
            self.inner.sealed.store(true, Ordering::SeqCst);
            self.inner.stop.notify_waiters();
            return false;
        }
        state.started += 1;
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
            warn!(event = "serving.build", "applied builder panicked; the table still swaps");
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

impl Reader {
    fn snapshot(&self) -> Snapshot {
        let state = lock_state(&self.inner.state);
        Snapshot {
            instance: self.inner.instance.clone(),
            started: state.started,
            finished: state.finished,
            rejected: state.rejected.clone(),
            prepared: state.prepared.clone(),
            table: Arc::clone(&state.table),
        }
    }
}

/// Startup status for the table about to be served. `None` when the random
/// source fails: the caller serves routes and no socket.
pub fn start(loaded: &LoadedConfig, table: Arc<RouteTable>) -> Option<(Writer, Reader)> {
    let instance = instance_id()?;
    let at_bound = crate::hooks::var("MJOLNIR_TEST_SERVING_AT_BOUND").is_some();
    let (started, finished, generation) = if at_bound {
        (COUNTER_MAX, COUNTER_MAX, COUNTER_MAX)
    } else {
        (0, 0, 0)
    };
    let prepared = build_applied(loaded, &table, generation);
    let inner = Arc::new(Inner {
        instance,
        state: Mutex::new(State {
            started,
            finished,
            generation,
            rejected: None,
            prepared,
            table,
        }),
        sealed: AtomicBool::new(false),
        halt: AtomicBool::new(false),
        stop: Notify::new(),
        bound: Mutex::new(None),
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
    File::open("/dev/urandom").ok()?.read_exact(&mut bytes).ok()?;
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
    warn!(event = "serving.down", reason, "serving socket was not created");
}

pub fn spawn(reader: Reader) -> Listener {
    let inner = Arc::clone(&reader.inner);
    let joined = tokio::spawn(async move {
        let Some(path) = socket_path_from_env() else {
            log_no_socket("not configured");
            return;
        };
        let brought = match bring_up(&reader, &path).await {
            Ok(value) => value,
            Err(reason) => {
                log_no_socket(&reason);
                return;
            }
        };
        if crate::hooks::var("MJOLNIR_TEST_SERVING_LISTENER_FAIL").is_some() {
            warn!(event = "serving.listener", reason = "test hook", "serving listener ended");
            return;
        }
        info!(event = "serving.ready", path = %path.display(), "serving socket is listening");
        accept_loop(reader, brought, path).await;
    });
    Listener {
        inner,
        joined: Mutex::new(Some(joined)),
    }
}

impl Listener {
    pub async fn shutdown(&self) {
        self.inner.halt.store(true, Ordering::SeqCst);
        self.inner.stop.notify_waiters();
        let handle = self
            .joined
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .take();
        if let Some(handle) = handle {
            let _ = tokio::time::timeout(Duration::from_secs(3), handle).await;
        }
    }
}

struct Brought {
    listener: tokio::net::UnixListener,
}

async fn bring_up(reader: &Reader, path: &Path) -> Result<Brought, String> {
    let path = path.to_path_buf();
    let inner = Arc::clone(&reader.inner);
    let started = Instant::now();
    tokio::task::spawn_blocking(move || bring_up_blocking(&inner, &path, started))
        .await
        .map_err(|err| format!("bring-up task: {err}"))?
}

fn bring_up_blocking(inner: &Inner, path: &Path, started: Instant) -> Result<Brought, String> {
    let budget = |step: &str| -> Result<(), String> {
        if started.elapsed() > BRING_UP_LIMIT {
            Err(format!("{step}: bring-up budget"))
        } else {
            Ok(())
        }
    };
    let halted = || inner.halt.load(Ordering::SeqCst);
    budget("directory")?;
    if halted() {
        return Err("shutting down".into());
    }
    let dir = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .ok_or_else(|| "socket path has no directory".to_owned())?;
    check_directory(dir)?;
    let lock = open_lock(&dir.join("serving.lock"))?;
    *inner.lock_fd.lock().unwrap_or_else(|err| err.into_inner()) = Some(lock);
    budget("lock")?;
    if halted() {
        return Err("shutting down".into());
    }
    match examine(path)? {
        Examine::Absent => {}
        Examine::Stale => {
            crate::hooks::gate("serving:unlink");
            if halted() {
                return Err("shutting down".into());
            }
            unlink_path(path)?;
        }
        Examine::Leave => return Err("path is in use".into()),
    }
    budget("bind")?;
    if halted() {
        return Err("shutting down".into());
    }
    let (listener, dev, ino) = bind_socket(path)?;
    *inner.bound.lock().unwrap_or_else(|err| err.into_inner()) = Some((dev, ino));
    Ok(Brought { listener })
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
    let _ = unsafe { libc::fchmod(fd, 0o600) };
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
    Ok(match probe(path) {
        Probe::Refused => Examine::Stale,
        Probe::Live | Probe::Unclear => Examine::Leave,
    })
}

enum Probe {
    Refused,
    Live,
    Unclear,
}

fn probe(path: &Path) -> Probe {
    info!(event = "serving.connect", "probing a socket already at the path");
    let Ok(bytes) = c_path(path) else {
        return Probe::Unclear;
    };
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
    if fd < 0 {
        return Probe::Unclear;
    }
    let _ = unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    let _owned = unsafe { OwnedFd::from_raw_fd(fd) };
    let _ = unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) };
    let addr = unix_addr(&bytes);
    let rc = unsafe {
        libc::connect(
            fd,
            &addr.storage as *const _ as *const libc::sockaddr,
            addr_len(&bytes),
        )
    };
    if rc == 0 {
        return Probe::Live;
    }
    let err = std::io::Error::last_os_error();
    if err.kind() == std::io::ErrorKind::ConnectionRefused {
        return Probe::Refused;
    }
    let again = err.raw_os_error() == Some(libc::EINPROGRESS) || err.raw_os_error() == Some(libc::EAGAIN);
    if !again {
        return Probe::Unclear;
    }
    let mut pollfd = libc::pollfd {
        fd,
        events: libc::POLLOUT,
        revents: 0,
    };
    let prc = unsafe { libc::poll(&mut pollfd, 1, PROBE_LIMIT.as_millis() as i32) };
    if prc <= 0 {
        return Probe::Unclear;
    }
    let mut so: i32 = 0;
    let mut sol = std::mem::size_of::<i32>() as libc::socklen_t;
    let grc = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_ERROR,
            &mut so as *mut i32 as *mut libc::c_void,
            &mut sol,
        )
    };
    if grc != 0 {
        return Probe::Unclear;
    }
    if so == libc::ECONNREFUSED {
        Probe::Refused
    } else if so == 0 {
        Probe::Live
    } else {
        Probe::Unclear
    }
}

fn bind_socket(path: &Path) -> Result<(tokio::net::UnixListener, u64, u64), String> {
    let bytes = c_path(path)?;
    let addr = unix_addr(&bytes);
    if bytes.to_bytes_with_nul().len() > addr.storage.sun_path.len() {
        return Err("socket path is too long".into());
    }
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
    if fd < 0 {
        return Err(format!("socket: {}", io_error()));
    }
    let _ = unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    // Production is Linux. The mode is set on the unbound socket, before
    // bind, and a failure there refuses the socket: the name is never
    // created and nothing is chmod'd by path. macOS returns ENOTSUP from
    // fchmod on a socket, so a development build ignores that failure and
    // the macOS socket mode is not the production promise. The Linux branch
    // below reads the bound name back and refuses it unless it is 0600.
    let chmod_rc = unsafe { libc::fchmod(fd, 0o600) };
    if chmod_rc != 0 && cfg!(target_os = "linux") {
        unsafe { libc::close(fd) };
        return Err(format!(
            "the socket crate cannot set the mode before bind: {}",
            io_error()
        ));
    }
    let rc = unsafe {
        libc::bind(
            fd,
            &addr.storage as *const _ as *const libc::sockaddr,
            addr_len(&bytes),
        )
    };
    if rc != 0 {
        let err = io_error();
        unsafe { libc::close(fd) };
        return Err(format!("bind: {err}"));
    }
    #[cfg(target_os = "linux")]
    {
        match std::fs::symlink_metadata(path) {
            Ok(meta) => {
                use std::os::unix::fs::PermissionsExt;
                if meta.permissions().mode() & 0o777 != 0o600 {
                    let _ = unsafe { libc::unlink(bytes.as_ptr()) };
                    unsafe { libc::close(fd) };
                    return Err("bound socket mode was not 0600".into());
                }
            }
            Err(err) => {
                let _ = unsafe { libc::unlink(bytes.as_ptr()) };
                unsafe { libc::close(fd) };
                return Err(format!("bound socket: {err}"));
            }
        }
    }
    if unsafe { libc::listen(fd, 128) } != 0 {
        let err = io_error();
        let _ = unsafe { libc::unlink(bytes.as_ptr()) };
        unsafe { libc::close(fd) };
        return Err(format!("listen: {err}"));
    }
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd, &mut stat) } != 0 {
        let err = io_error();
        unsafe { libc::close(fd) };
        return Err(format!("fstat: {err}"));
    }
    let std_listener = unsafe { std::os::unix::net::UnixListener::from_raw_fd(fd) };
    std_listener
        .set_nonblocking(true)
        .map_err(|err| err.to_string())?;
    let listener = tokio::net::UnixListener::from_std(std_listener).map_err(|err| err.to_string())?;
    Ok((listener, stat.st_dev as u64, stat.st_ino as u64))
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

fn unlink_ours(inner: &Inner, path: &Path) {
    crate::hooks::gate("serving:shutdown");
    let Some((dev, ino)) = *inner.bound.lock().unwrap_or_else(|err| err.into_inner()) else {
        return;
    };
    let Ok(stat) = lstat(path) else {
        return;
    };
    if stat.st_dev as u64 != dev || stat.st_ino as u64 != ino {
        return;
    }
    if let Ok(bytes) = c_path(path) {
        info!(event = "serving.unlink", "removed the socket this process bound");
        let _ = unsafe { libc::unlink(bytes.as_ptr()) };
    }
}

async fn accept_loop(reader: Reader, brought: Brought, path: PathBuf) {
    let listener = brought.listener;
    let inflight = Arc::new(AtomicUsize::new(0));
    loop {
        if reader.inner.halt.load(Ordering::SeqCst) || reader.inner.sealed.load(Ordering::SeqCst) {
            break;
        }
        tokio::select! {
            _ = reader.inner.stop.notified() => break,
            accepted = listener.accept() => {
                let Ok((stream, _)) = accepted else { break };
                if !reserve(&inflight) {
                    drop(stream);
                    continue;
                }
                let inner = Arc::clone(&reader.inner);
                let inflight = Arc::clone(&inflight);
                tokio::spawn(async move {
                    let _slot = Slot(inflight);
                    handle(inner, stream).await;
                });
            }
        }
    }
    let halt = reader.inner.halt.load(Ordering::SeqCst);
    drop(listener);
    if halt {
        let inner = Arc::clone(&reader.inner);
        let _ = tokio::task::spawn_blocking(move || unlink_ours(&inner, &path)).await;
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

async fn handle(inner: Arc<Inner>, mut stream: tokio::net::UnixStream) {
    let reader = Reader { inner };
    let accepted = Instant::now();
    if !peer_ok(&stream) {
        return;
    }
    if crate::hooks::var("MJOLNIR_TEST_SERVING_PANIC").is_some() {
        static ONCE: AtomicBool = AtomicBool::new(false);
        if ONCE
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            panic!("serving test hook");
        }
    }
    let Ok(request) = read_request(&mut stream, accepted).await else {
        return;
    };
    let reply = match parse_request(&request) {
        Ok(request) => answer(&reader, request.host.as_deref()),
        Err(error) => error.to_vec(),
    };
    let left = WRITE_LIMIT.saturating_sub(accepted.elapsed());
    let _ = tokio::time::timeout(left, stream.write_all(&reply)).await;
}

fn peer_ok(stream: &tokio::net::UnixStream) -> bool {
    let Ok((uid, _)) = peer_cred_raw(stream.as_raw_fd()) else {
        return false;
    };
    peer_allowed(uid, unsafe { libc::geteuid() })
}

/// Root, or this process. Anyone else is closed with nothing read or written.
pub fn peer_allowed(peer_uid: u32, our_uid: u32) -> bool {
    peer_uid == 0 || peer_uid == our_uid
}

/// The CLI prints the answering pid. `u32::MAX` is the macOS sentinel for
/// "uid was readable, pid was not" (`LOCAL_PEERPID` failed). That is a
/// failure, not a pid to print.
pub fn peer_pid_for_cli(pid: u32) -> Result<u32, String> {
    if pid == u32::MAX {
        Err("peer credentials unreadable".into())
    } else {
        Ok(pid)
    }
}

/// Whether a resting answer (counters at 0, `rejected` null, a fixed
/// instance) passes 8 MiB once `host` is attached. `host` None is the line
/// without that member. The length matches [`encode`] for that snapshot.
pub fn resting_line_too_large(applied: &[u8], host: Option<&str>) -> bool {
    let prefix = format!(
        "{{\"v\":1,\"instance\":\"{}\",\"reload\":{{\"started\":0,\"finished\":0,\"rejected\":null}},\"applied\":",
        "0".repeat(32)
    );
    let host_len = host
        .map(|name| {
            let body = serde_json::json!({
                "name": name,
                "class": "reject",
                "apex": null,
                "serving": null,
            })
            .to_string();
            // `replacen` of the first `{` with `,"host":{` adds seven bytes.
            body.len() + 7
        })
        .unwrap_or(0);
    prefix.len() + applied.len() + host_len + 2 > ANSWER_LIMIT
}

struct ParsedRequest {
    host: Option<String>,
}

fn parse_request(bytes: &[u8]) -> Result<ParsedRequest, &'static [u8]> {
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| BAD_REQUEST)?;
    let object = value.as_object().ok_or(BAD_REQUEST)?;
    let version = object.get("v").ok_or(BAD_REQUEST)?;
    if !matches!(version.as_u64(), Some(1)) {
        return Err(UNSUPPORTED);
    }
    match object.get("op").and_then(|value| value.as_str()) {
        Some("serving") => {}
        _ => return Err(BAD_REQUEST),
    }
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
    Ok(ParsedRequest { host })
}

fn answer(reader: &Reader, host: Option<&str>) -> Vec<u8> {
    let snapshot = reader.snapshot();
    encode(&snapshot, host)
}

fn encode(snapshot: &Snapshot, host: Option<&str>) -> Vec<u8> {
    let Prepared::Applied(applied) = &snapshot.prepared else {
        return TOO_LARGE.to_vec();
    };
    let rejected = match &snapshot.rejected {
        None => "null".to_owned(),
        Some(rejection) => format!(
            "{{\"attempt\":{},\"kind\":\"{}\"}}",
            rejection.attempt,
            rejection.kind.as_str()
        ),
    };
    let prefix = format!(
        "{{\"v\":1,\"instance\":\"{}\",\"reload\":{{\"started\":{},\"finished\":{},\"rejected\":{}}},\"applied\":",
        snapshot.instance, snapshot.started, snapshot.finished, rejected
    );
    let host_json = host.map(|name| host_member(snapshot, applied, name));
    let host_len = host_json.as_ref().map(|text| text.len()).unwrap_or(0);
    if prefix.len() + applied.len() + host_len + 2 > ANSWER_LIMIT {
        return TOO_LARGE.to_vec();
    }
    let mut out = Vec::with_capacity(prefix.len() + applied.len() + host_len + 2);
    out.extend_from_slice(prefix.as_bytes());
    out.extend_from_slice(applied);
    if let Some(host_json) = host_json {
        out.extend_from_slice(host_json.as_bytes());
    }
    out.extend_from_slice(b"}\n");
    out
}

fn host_member(snapshot: &Snapshot, applied: &[u8], name: &str) -> String {
    let class = snapshot.table.class_word(name);
    let apex = match snapshot.table.classify_host(name) {
        HostClass::Local(route) => Some(route.apex.clone()),
        HostClass::Alias(alias) => Some(alias.apex.clone()),
        HostClass::Iroh { apex, .. } | HostClass::Parked { apex, .. } => Some(apex.suffix.clone()),
        HostClass::Reject => snapshot
            .table
            .match_host(name.split(':').next().unwrap_or(name))
            .map(|(apex, _)| apex.suffix.clone()),
    };
    let serving = marked_declaration(applied, &snapshot.table, name);
    serde_json::json!({
        "name": name,
        "class": class,
        "apex": apex,
        "serving": serving,
    })
    .to_string()
    .replacen('{', ",\"host\":{", 1)
}

fn marked_declaration(applied: &[u8], table: &RouteTable, name: &str) -> Option<serde_json::Value> {
    let (kind, fqdn) = match table.classify_host(name) {
        HostClass::Local(route) => (
            "route",
            crate::config::declared_fqdn(&route.apex, &route.subdomain),
        ),
        HostClass::Alias(alias) => (
            "alias",
            crate::config::declared_fqdn(&alias.apex, &alias.subdomain),
        ),
        _ => return None,
    };
    let value: serde_json::Value = serde_json::from_slice(applied).ok()?;
    let host = value.get("hosts")?.as_array()?.iter().find(|host| {
        host.get("serving") == Some(&serde_json::Value::Bool(true))
            && host.get("fqdn").and_then(|v| v.as_str()) == Some(fqdn.as_str())
            && host.get("kind").and_then(|v| v.as_str()) == Some(kind)
    })?;
    Some(serde_json::json!({
        "fqdn": host.get("fqdn")?.clone(),
        "kind": host.get("kind")?.clone(),
        "source": host.get("source")?.clone(),
    }))
}

/// `applied`, counted against the worst-case line around it. Stops before a
/// declaration that would pass 8 MiB, and then stores `too_large` instead of
/// a shorter list.
pub fn build_applied(loaded: &LoadedConfig, table: &RouteTable, generation: i64) -> Prepared {
    let room = applied_room();
    let mut marked = std::collections::HashSet::new();
    let mut body = format!("{{\"generation\":{generation},\"digest\":");
    body.push_str(&serde_json::to_string(&loaded.digest).unwrap_or_else(|_| "\"\"".into()));
    body.push_str(",\"apexes\":[");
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
    for (index, host) in loaded.hosts.iter().enumerate() {
        let serving = mark_serving(host, table, &mut marked);
        let entry = host_value(host, serving).to_string();
        if !push_entry(&mut body, &entry, index > 0, room) {
            return Prepared::TooLarge;
        }
    }
    body.push_str("]}");
    if body.len() > room {
        return Prepared::TooLarge;
    }
    Prepared::Applied(Arc::<[u8]>::from(body.into_bytes().into_boxed_slice()))
}

fn push_entry(body: &mut String, entry: &str, comma: bool, room: usize) -> bool {
    let extra = entry.len() + usize::from(comma) + 2;
    if body.len() + extra > room {
        return false;
    }
    if comma {
        body.push(',');
    }
    body.push_str(entry);
    true
}

fn applied_room() -> usize {
    let prefix = format!(
        "{{\"v\":1,\"instance\":\"{}\",\"reload\":{{\"started\":{max},\"finished\":{max},\"rejected\":{{\"attempt\":{max},\"kind\":\"internal\"}}}},\"applied\":",
        "0".repeat(32),
        max = COUNTER_MAX,
    );
    ANSWER_LIMIT.saturating_sub(prefix.len() + 2)
}

fn mark_serving(
    host: &CheckedHost,
    table: &RouteTable,
    marked: &mut std::collections::HashSet<String>,
) -> bool {
    if marked.contains(&host.fqdn) {
        return false;
    }
    let serves = match table.classify_host(&host.fqdn) {
        HostClass::Local(_) => host.kind == "route",
        HostClass::Alias(_) => host.kind == "alias",
        _ => false,
    };
    if serves {
        marked.insert(host.fqdn.clone());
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

pub fn run_cli(host: Option<&str>, socket: Option<&Path>) -> Result<(), Box<dyn std::error::Error>> {
    let path = socket
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("/run/mjolnir-gateway/serving.sock"));
    match exchange(&path, host) {
        Ok((line, pid)) => {
            let mut out = std::io::stdout().lock();
            out.write_all(&line)?;
            if !line.ends_with(b"\n") {
                out.write_all(b"\n")?;
            }
            eprintln!("{pid}");
            Ok(())
        }
        Err(reason) => {
            eprintln!("{}", one_line(&reason));
            std::process::exit(1);
        }
    }
}

pub fn exchange(path: &Path, host: Option<&str>) -> Result<(Vec<u8>, u32), String> {
    let mut stream =
        std::os::unix::net::UnixStream::connect(path).map_err(|err| one_line(&err.to_string()))?;
    let (_uid, pid) = peer_cred_raw(stream.as_raw_fd()).map_err(|_| "peer credentials unreadable".to_owned())?;
    let pid = peer_pid_for_cli(pid)?;
    let mut request = serde_json::json!({"v": 1, "op": "serving"});
    if let Some(host) = host {
        request["host"] = serde_json::Value::String(host.to_owned());
    }
    let mut line = request.to_string();
    line.push('\n');
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .map_err(|err| one_line(&err.to_string()))?;
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .map_err(|err| one_line(&err.to_string()))?;
    stream
        .write_all(line.as_bytes())
        .map_err(|err| one_line(&err.to_string()))?;
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        if buf.len() >= ANSWER_LIMIT {
            return Err("too_large".into());
        }
        match stream.read(&mut byte) {
            Ok(0) => break,
            Ok(_) => {
                buf.push(byte[0]);
                if byte[0] == b'\n' {
                    break;
                }
            }
            Err(err) => return Err(one_line(&err.to_string())),
        }
    }
    if buf.is_empty() {
        return Err("no answer".into());
    }
    if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&buf) {
        if let Some(error) = value.get("error").and_then(|v| v.as_str()) {
            return Err(one_line(error));
        }
    }
    Ok((buf, pid))
}

fn one_line(text: &str) -> String {
    text.lines().next().unwrap_or(text).to_owned()
}

async fn read_request(stream: &mut tokio::net::UnixStream, accepted: Instant) -> Result<Vec<u8>, ()> {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        let left = READ_LIMIT.saturating_sub(accepted.elapsed());
        if left.is_zero() {
            return Err(());
        }
        let read = tokio::time::timeout(left, stream.read(&mut byte)).await;
        match read {
            Ok(Ok(0)) | Err(_) | Ok(Err(_)) => return Err(()),
            Ok(Ok(_)) => {
                buf.push(byte[0]);
                if byte[0] == b'\n' {
                    if buf.len() > REQUEST_LIMIT {
                        return Err(());
                    }
                    buf.pop();
                    return Ok(buf);
                }
                if buf.len() >= REQUEST_LIMIT {
                    return Err(());
                }
            }
        }
    }
}

struct UnixAddr {
    storage: libc::sockaddr_un,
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

fn unix_addr(bytes: &std::ffi::CStr) -> UnixAddr {
    let mut storage: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    storage.sun_family = libc::AF_UNIX as libc::sa_family_t;
    let path = bytes.to_bytes_with_nul();
    if path.len() > storage.sun_path.len() {
        return UnixAddr { storage };
    }
    for (index, byte) in path.iter().enumerate() {
        storage.sun_path[index] = *byte as libc::c_char;
    }
    #[cfg(target_os = "macos")]
    {
        storage.sun_len = addr_len(bytes) as u8;
    }
    UnixAddr { storage }
}

fn lstat(path: &Path) -> std::io::Result<libc::stat> {
    let bytes = c_path(path).map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidInput, err))?;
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
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builder_stops_at_the_bound_and_keeps_every_declaration_under_it() {
        let mut loaded = crate::config::load_from_toml_str(
            "[[domain]]\nsuffix = \"example.com\"\nfallthrough = \"none\"\n",
        )
        .unwrap();
        let table = RouteTable::from_config(&loaded);
        let seed = CheckedHost {
            fqdn: "a.example.com".into(),
            kind: "route",
            source: "gateway.toml".into(),
            backend: "127.0.0.1:1".into(),
            endpoint: Some(ParsedEndpoint::Tcp {
                ip: "127.0.0.1".into(),
                port: 1,
                scope: None,
            }),
        };
        let mut low = 1usize;
        let mut high = 120_000usize;
        while low < high {
            let mid = (low + high) / 2;
            loaded.hosts = (0..mid)
                .map(|n| CheckedHost {
                    fqdn: format!("h{n}.example.com"),
                    ..seed.clone()
                })
                .collect();
            if matches!(build_applied(&loaded, &table, 0), Prepared::TooLarge) {
                high = mid;
            } else {
                low = mid + 1;
            }
        }
        loaded.hosts = (0..low - 1)
            .map(|n| CheckedHost {
                fqdn: format!("h{n}.example.com"),
                ..seed.clone()
            })
            .collect();
        match build_applied(&loaded, &table, 0) {
            Prepared::Applied(bytes) => {
                let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(value["hosts"].as_array().unwrap().len(), loaded.hosts.len());
            }
            Prepared::TooLarge => panic!("a size under the bound was stored as too_large"),
        }
        loaded.hosts.push(seed);
        assert!(matches!(
            build_applied(&loaded, &table, 0),
            Prepared::TooLarge
        ));
    }

    #[test]
    fn an_unreadable_peer_pid_is_not_printed() {
        let err = peer_pid_for_cli(u32::MAX).unwrap_err();
        assert!(err.contains("peer credentials unreadable"), "{err}");
        assert_eq!(peer_pid_for_cli(1).unwrap(), 1);
    }
}

pub fn retire<T>(slot: &arc_swap::ArcSwap<T>, next: Arc<T>) -> Arc<T> {
    slot.swap(next)
}
