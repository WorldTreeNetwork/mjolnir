//! Test seams. They exist only in a build with `issuance-test-hooks`, which
//! `cargo test` turns on and a release build cannot have: `build.rs` refuses
//! the release profile, and this file a build without debug assertions.

#[cfg(all(feature = "issuance-test-hooks", not(debug_assertions)))]
compile_error!(
    "issuance-test-hooks is compiled into a release build. Run the tests with plain `cargo test`."
);

/// Stop at a named step of the publisher until the test lets it go.
///
/// With `MJOLNIR_TEST_PUBLISH_GATE` set to a Unix socket path, the step name
/// is written to that socket and the caller blocks until one byte comes back.
/// The caller is a blocking thread, never an async worker.
#[cfg(feature = "issuance-test-hooks")]
pub fn gate(step: &str) {
    static GATE: Slot = Slot::new();
    stop_at(&GATE, "MJOLNIR_TEST_PUBLISH_GATE", step);
}

/// The same for the steps of the issuer, on a socket of its own
/// (`MJOLNIR_TEST_ISSUE_GATE`). An issuer that is held then holds nobody at
/// the publisher's gate, so what a reload waits for is the issuer's own lock.
#[cfg(feature = "issuance-test-hooks")]
pub fn issue_gate(step: &str) {
    static GATE: Slot = Slot::new();
    stop_at(&GATE, "MJOLNIR_TEST_ISSUE_GATE", step);
}

#[cfg(not(feature = "issuance-test-hooks"))]
#[inline(always)]
pub fn issue_gate(_step: &str) {}

#[cfg(feature = "issuance-test-hooks")]
type Slot = std::sync::OnceLock<Option<std::sync::Mutex<std::os::unix::net::UnixStream>>>;

#[cfg(feature = "issuance-test-hooks")]
fn stop_at(slot: &'static Slot, key: &str, step: &str) {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::sync::Mutex;

    let gate = slot.get_or_init(|| {
        let path = std::env::var_os(key)?;
        let stream = UnixStream::connect(path).expect("test gate socket");
        Some(Mutex::new(stream))
    });
    let Some(gate) = gate else { return };
    let mut stream = gate.lock().unwrap_or_else(|e| e.into_inner());
    let mut ack = [0u8; 1];
    if stream.write_all(format!("{step}\n").as_bytes()).is_err()
        || stream.read_exact(&mut ack).is_err()
    {
        // The test is gone. Nothing waits for this step any more.
    }
}

#[cfg(not(feature = "issuance-test-hooks"))]
#[inline(always)]
pub fn gate(_step: &str) {}

/// A test value from the environment, in a test build only.
#[cfg(feature = "issuance-test-hooks")]
pub fn var(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|value| !value.is_empty())
}

#[cfg(not(feature = "issuance-test-hooks"))]
pub fn var(_key: &str) -> Option<String> {
    None
}

/// Exit when stdin closes, so a gateway started by a test does not outlive it.
#[cfg(feature = "issuance-test-hooks")]
pub fn exit_with_stdin() {
    if var("MJOLNIR_TEST_EXIT_WITH_STDIN").is_none() {
        return;
    }
    std::thread::spawn(|| {
        use std::io::Read;
        let mut sink = [0u8; 64];
        while matches!(std::io::stdin().read(&mut sink), Ok(n) if n > 0) {}
        std::process::exit(0);
    });
}
