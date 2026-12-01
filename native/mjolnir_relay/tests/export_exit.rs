//! Process-level export checks, each in a child process of this test binary.
//!
//! - A relay-like process whose stdout is a real OS pipe nobody reads: the
//!   periodic exporter fills it, shutdown returns by its deadline, the runtime
//!   drops, and the process exits, all bounded. The parent kills the child if
//!   it does not exit in time and fails.
//! - Process generations from many concurrent processes are distinct, and a
//!   process that aborts right after taking one does not let the next repeat it.
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const CHILD: &str = "MJOLNIR_EXPORT_EXIT_CHILD";

fn pipe() -> (OwnedFd, OwnedFd) {
    let mut fds = [0; 2];
    // SAFETY: room for two descriptors.
    assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
    // SAFETY: just created, owned here.
    unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) }
}

fn limits() -> mjolnir_relay::Limits {
    mjolnir_relay::Limits::owner_book_from(&[
        ("MJOLNIR_RELAY_MINT_PER_MIN", "120"),
        ("MJOLNIR_RELAY_MINT_FAIL_PER_MIN", "60"),
        ("MJOLNIR_RELAY_MINT_FAIL_BURST", "10"),
        ("MJOLNIR_RELAY_MINT_INFLIGHT", "4"),
        ("MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL", "32"),
        ("MJOLNIR_RELAY_MAX_OWNERS", "4096"),
        ("MJOLNIR_RELAY_MAX_SESSIONS", "64"),
        ("MJOLNIR_RELAY_MAX_PULLS", "48"),
        ("MJOLNIR_RELAY_INGRESS_BPS", "32000000"),
        ("MJOLNIR_RELAY_EGRESS_BPS", "64000000"),
        ("MJOLNIR_RELAY_BURST_MS", "2000"),
        ("MJOLNIR_RELAY_ROOM_BREAKOUT", "64"),
    ])
}

/// Child: the relay's export path against fd 1, then the same exit path as
/// `main` returning (runtime drop, then process exit with Rust's stdout flush).
fn child_blocked_stdout() -> ! {
    // libtest may have buffered its own header; push it out before fd 1 moves.
    let _ = std::io::Write::flush(&mut std::io::stdout());
    // The parent passed the unread pipe as fd 3. Make it stdout.
    // SAFETY: fds 3 and 1 are valid in this child.
    assert_eq!(unsafe { libc::dup2(3, 1) }, 1);
    let started = Instant::now();
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let enforcer = mjolnir_relay::Enforcer::start_with_generation(&limits(), 11).unwrap();
    for o in 0..2_000u32 {
        let mut owner = [6u8; 32];
        owner[..4].copy_from_slice(&o.to_be_bytes());
        enforcer.book().admit(&owner).unwrap();
    }
    // As in `main`: one stdout writer, tracing through it.
    let out = mjolnir_relay::export::LineOut::spawn(Box::new(mjolnir_relay::export::FdSink::stdout())).unwrap();
    let _ = tracing_subscriber::util::SubscriberInitExt::try_init(mjolnir_relay::export::log_subscriber(std::sync::Arc::clone(&out)));
    let sent = runtime.block_on(async {
        let exporter = mjolnir_relay::export::Exporter::start(
            enforcer,
            std::sync::Arc::clone(&out),
            Duration::from_millis(50),
            Duration::from_millis(200),
        );
        // A running relay: a heartbeat and ordinary logging while export blocks.
        let ticks = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let beat = {
            let ticks = std::sync::Arc::clone(&ticks);
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                    ticks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
            })
        };
        let mut slowest = Duration::ZERO;
        for n in 0..6_000u32 {
            let at = Instant::now();
            tracing::info!(n, "relay event while stdout is full");
            slowest = slowest.max(at.elapsed());
            if n % 200 == 0 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        let sent = exporter.shutdown(Duration::from_millis(300)).await;
        // `main`'s tail after export shutdown: a warning, then router shutdown.
        let at = Instant::now();
        tracing::warn!("could not clear the guest relay locator at exit");
        let warn_took = at.elapsed();
        let beats = ticks.load(std::sync::atomic::Ordering::SeqCst);
        beat.abort();
        eprintln!(
            "CHILD shutdown_returned at={:?} final_sent={sent} issued={} sent={} failures={} beats={beats} slowest_log={slowest:?} warn_after={warn_took:?} dropped={}",
            started.elapsed(),
            exporter.snapshots_issued(),
            exporter.snapshots_sent(),
            exporter.export_failures(),
            out.dropped()
        );
        assert!(beats >= 40, "heartbeat stalled: {beats}");
        assert!(slowest < Duration::from_millis(20), "a log call blocked for {slowest:?}");
        assert!(warn_took < Duration::from_millis(20));
        sent
    });
    // `main`'s bounded flush with stdout still unread.
    let flushing = Instant::now();
    let flushed = out.flush(Duration::from_millis(300));
    let flush_took = flushing.elapsed();
    let dropping = Instant::now();
    drop(runtime);
    eprintln!(
        "CHILD runtime_dropped took={:?} flushed={flushed} flush_took={flush_took:?} total={:?} sent={sent}",
        dropping.elapsed(),
        started.elapsed()
    );
    std::process::exit(0);
}

fn child_generation(dir: &str, abort: bool) -> ! {
    let generation = mjolnir_relay::export::next_process_generation(std::path::Path::new(dir)).unwrap();
    eprintln!("GENERATION {generation}");
    if abort {
        std::process::abort();
    }
    std::process::exit(0);
}

fn child_mode() {
    match std::env::var(CHILD).as_deref() {
        Ok("blocked") => child_blocked_stdout(),
        Ok(mode) if mode.starts_with("gen:") => child_generation(&mode[4..], false),
        Ok(mode) if mode.starts_with("genabort:") => child_generation(&mode[9..], true),
        _ => {}
    }
}

fn spawn_child(test: &str, mode: &str, extra_fd: Option<&OwnedFd>) -> std::process::Child {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", test, "--nocapture", "--test-threads=1"])
        .env(CHILD, mode)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if let Some(fd) = extra_fd {
        let raw = fd.as_raw_fd();
        // SAFETY: only async-signal-safe dup2 between fork and exec.
        unsafe {
            command.pre_exec(move || {
                if libc::dup2(raw, 3) != 3 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    command.spawn().unwrap()
}

fn wait(mut child: std::process::Child, limit: Duration) -> (Option<std::process::ExitStatus>, String, Duration) {
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if started.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let mut err = String::new();
    child.stderr.take().unwrap().read_to_string(&mut err).unwrap();
    (status, err, started.elapsed())
}

#[test]
fn blocked_stdout_never_holds_shutdown_or_process_exit() {
    child_mode();
    let (read, write) = pipe();
    let child = spawn_child("blocked_stdout_never_holds_shutdown_or_process_exit", "blocked", Some(&write));
    drop(write);
    // `read` stays open and unread for the whole child lifetime.
    let (status, err, took) = wait(child, Duration::from_secs(10));
    drop(read);
    eprintln!("{err}");
    assert!(status.is_some(), "child did not exit within 10 s (killed)");
    assert!(status.unwrap().success(), "child status {status:?}");
    assert!(err.contains("CHILD shutdown_returned"), "{err}");
    assert!(err.contains("CHILD runtime_dropped"), "{err}");
    assert!(took < Duration::from_secs(4), "child took {took:?}");
}

#[test]
fn generations_are_distinct_across_processes_and_after_abort() {
    child_mode();
    let dir = tempfile::tempdir().unwrap();
    let mode = format!("gen:{}", dir.path().display());
    let children: Vec<_> = (0..16)
        .map(|_| spawn_child("generations_are_distinct_across_processes_and_after_abort", &mode, None))
        .collect();
    let mut seen = Vec::new();
    for child in children {
        let (status, err, _) = wait(child, Duration::from_secs(20));
        assert!(status.map(|s| s.success()).unwrap_or(false), "{err}");
        let line = err.lines().find(|l| l.starts_with("GENERATION ")).expect("generation line");
        seen.push(line[11..].trim().parse::<u64>().unwrap());
    }
    let mut sorted = seen.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), 16, "repeated generation: {seen:?}");
    assert_eq!(sorted[15] - sorted[0], 15, "not consecutive: {seen:?}");
    // A process that aborts right after taking a generation: the next is higher.
    let abort_mode = format!("genabort:{}", dir.path().display());
    let (status, err, _) =
        wait(spawn_child("generations_are_distinct_across_processes_and_after_abort", &abort_mode, None), Duration::from_secs(20));
    assert!(status.map(|s| !s.success()).unwrap_or(false), "abort child status {status:?}");
    let aborted: u64 = err.lines().find(|l| l.starts_with("GENERATION ")).unwrap()[11..].trim().parse().unwrap();
    assert_eq!(aborted, sorted[15] + 1);
    let after = mjolnir_relay::export::next_process_generation(dir.path()).unwrap();
    assert_eq!(after, aborted + 1);
    eprintln!("GENERATIONS first={} last={} aborted={aborted} after={after}", sorted[0], sorted[15]);
}
