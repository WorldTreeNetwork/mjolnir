//! Runs the real `mjolnir-gateway` binary on loopback and looks at what it
//! serves: the certificate bytes on TLS and QUIC, the HTTP answer of a route,
//! and the `applied-config` marker.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use time::OffsetDateTime;

use crate::fakes::World;

/// The gateway binary under test: the first of these that is a file.
///
/// 1. `CARGO_BIN_EXE_mjolnir-gateway` in the environment. Cargo sets it when
///    it runs the tests, and a person can set it to choose a binary.
/// 2. The same variable as it was when the tests were compiled. Some cargo
///    versions set it only at run time, so it may be absent here.
/// 3. `mjolnir-gateway` in the profile directory this test executable was
///    built into (`target/<profile>/deps/live_gateway-*` is two levels below
///    it). That finds the binary when a prebuilt test executable is run
///    directly, by another user or with an empty environment.
pub fn bin() -> &'static Path {
    static BIN: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    BIN.get_or_init(|| {
        const KEY: &str = "CARGO_BIN_EXE_mjolnir-gateway";
        let beside = std::env::current_exe().ok().and_then(|exe| {
            let profile_dir = exe.parent()?.parent()?;
            Some(profile_dir.join("mjolnir-gateway"))
        });
        let candidates: Vec<PathBuf> = [
            std::env::var_os(KEY).map(PathBuf::from),
            option_env!("CARGO_BIN_EXE_mjolnir-gateway").map(PathBuf::from),
            beside,
        ]
        .into_iter()
        .flatten()
        .collect();
        match candidates.iter().find(|path| path.is_file()) {
            Some(path) => path.clone(),
            None => panic!(
                "no mjolnir-gateway binary to test. Looked at {candidates:?}. Build it with \
                 `cargo test -p mjolnir-gateway --no-run`, or set {KEY} to a binary built with \
                 the issuance-test-hooks feature."
            ),
        }
    })
}

// The binary under test must carry the test seams. Without them it would talk
// to the real Cloudflare and ignore the timings below.
#[cfg(not(feature = "issuance-test-hooks"))]
compile_error!("these tests need the issuance-test-hooks feature; run plain `cargo test`");

pub fn fingerprint(der: &[u8]) -> String {
    hex::encode(Sha256::digest(der))
}

pub fn days(n: i64) -> OffsetDateTime {
    OffsetDateTime::now_utc() + time::Duration::days(n)
}

pub fn hours(n: i64) -> OffsetDateTime {
    OffsetDateTime::now_utc() + time::Duration::hours(n)
}

/// Poll `check` until it gives a value or `timeout` passes.
pub fn wait_for<T>(timeout: Duration, mut check: impl FnMut() -> Option<T>) -> Option<T> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(value) = check() {
            return Some(value);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

pub fn eventually(timeout: Duration, mut check: impl FnMut() -> bool) -> bool {
    wait_for(timeout, || check().then_some(())).is_some()
}

// ── Certificates the tests make themselves ───────────────────────────────────

pub struct Made {
    pub cert_pem: String,
    pub key_pem: String,
    pub der: Vec<u8>,
}

/// A self-signed certificate. A name that parses as an IP becomes an IP SAN.
pub fn self_signed(names: &[&str], not_before: OffsetDateTime, not_after: OffsetDateTime) -> Made {
    let mut params =
        rcgen::CertificateParams::new(names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>())
            .expect("certificate params");
    params.not_before = not_before;
    params.not_after = not_after;
    let key = rcgen::KeyPair::generate().expect("key");
    let cert = params.self_signed(&key).expect("self-signed certificate");
    Made {
        cert_pem: cert.pem(),
        key_pem: key.serialize_pem(),
        der: cert.der().to_vec(),
    }
}

fn write_private(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("create directory");
    std::fs::write(path, bytes).expect("write file");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).expect("chmod");
}

pub fn name_dir(state: &Path, name: &str) -> PathBuf {
    let dir = match name.strip_prefix("*.") {
        Some(rest) => format!("_wildcard.{rest}"),
        None => name.to_owned(),
    };
    state.join("acme").join("names").join(dir)
}

pub fn bundle_path(state: &Path, name: &str) -> PathBuf {
    name_dir(state, name).join("bundle.pem")
}

/// Put a per-name bundle in the store, as an earlier run would have.
pub fn seed_bundle(
    state: &Path,
    name: &str,
    not_before: OffsetDateTime,
    not_after: OffsetDateTime,
) -> Made {
    let made = self_signed(&[name], not_before, not_after);
    write_private(
        &bundle_path(state, name),
        format!("{}{}", made.key_pem, made.cert_pem).as_bytes(),
    );
    made
}

/// The three files the previous binary wrote for its one combined certificate.
pub fn seed_combined(state: &Path, names: &[&str], not_after: OffsetDateTime) -> Made {
    let made = self_signed(names, days(-30), not_after);
    let acme = state.join("acme");
    write_private(&acme.join("fullchain.pem"), made.cert_pem.as_bytes());
    write_private(&acme.join("privkey.pem"), made.key_pem.as_bytes());
    write_private(
        &acme.join("metadata.json"),
        format!(
            r#"{{"not_after_unix":{},"not_before_unix":{},"fingerprint_sha256":"{}"}}"#,
            not_after.unix_timestamp(),
            days(-30).unix_timestamp(),
            fingerprint(&made.der)
        )
        .as_bytes(),
    );
    made
}

/// An account file as `instant-acme` writes it, registered at `directory`.
pub fn seed_account(state: &Path, directory: &str) {
    let key = rcgen::KeyPair::generate().expect("account key");
    let doc = serde_json::json!({
        "id": format!("{}/acct/seeded", directory.trim_end_matches("/directory")),
        "key_pkcs8": crate::fakes::b64url_encode(&key.serialize_der()),
        "directory": directory,
    });
    write_private(
        &state.join("acme").join("account.json"),
        doc.to_string().as_bytes(),
    );
}

// ── A backend the gateway can route to ───────────────────────────────────────

/// An HTTP server that answers every request with `body`.
pub fn backend(body: &'static str) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind backend");
    let addr = listener.local_addr().expect("backend address");
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { continue };
            std::thread::spawn(move || {
                let _ = conn.set_read_timeout(Some(Duration::from_secs(5)));
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match conn.read(&mut chunk) {
                        Ok(n) if n > 0 => buf.extend_from_slice(&chunk[..n]),
                        _ => return,
                    }
                }
                let _ = conn.write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                );
            });
        }
    });
    addr
}

fn read_response(stream: &mut impl Read) -> Option<(u16, String)> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(_) => break,
        }
    }
    let text = String::from_utf8_lossy(&buf).to_string();
    let status = text.split_whitespace().nth(1)?.parse().ok()?;
    let body = text.split_once("\r\n\r\n").map(|(_, b)| b.to_owned())?;
    Some((status, body))
}

/// `GET /` on the plain listener with this `Host`. Status and body.
pub fn http_get(port: u16, host: &str) -> Option<(u16, String)> {
    let mut sock = TcpStream::connect_timeout(
        &SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_secs(5),
    )
    .ok()?;
    sock.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
    sock.write_all(
        format!("GET / HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").as_bytes(),
    )
    .ok()?;
    read_response(&mut sock)
}

/// One request for `path` on the plain listener. Status, head and body.
pub fn http_path(port: u16, method: &str, host: &str, path: &str) -> Option<(u16, String, String)> {
    let mut sock = TcpStream::connect_timeout(
        &SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_secs(5),
    )
    .ok()?;
    sock.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
    sock.write_all(
        format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").as_bytes(),
    )
    .ok()?;
    let mut buf = Vec::new();
    let _ = sock.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf).to_string();
    let status = text.split_whitespace().nth(1)?.parse().ok()?;
    let (head, body) = text.split_once("\r\n\r\n")?;
    Some((status, head.to_owned(), body.to_owned()))
}

// ── What a TLS or QUIC client is shown ───────────────────────────────────────

/// Accepts any certificate and keeps the leaf it was shown.
#[derive(Debug)]
struct Capture {
    leaf: Mutex<Option<Vec<u8>>>,
    schemes: Vec<rustls::SignatureScheme>,
}

impl rustls::client::danger::ServerCertVerifier for Capture {
    fn verify_server_cert(
        &self,
        end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        *self.leaf.lock().unwrap_or_else(|e| e.into_inner()) = Some(end_entity.as_ref().to_vec());
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        // The server must hold the key of the leaf it presents.
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &provider().signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.schemes.clone()
    }
}

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    #[allow(deprecated)]
    Arc::new(rustls::crypto::ring::default_provider())
}

fn capturing_config(send_sni: bool) -> (rustls::ClientConfig, Arc<Capture>) {
    let capture = Arc::new(Capture {
        leaf: Mutex::new(None),
        schemes: provider()
            .signature_verification_algorithms
            .supported_schemes(),
    });
    let mut config = rustls::ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .expect("TLS 1.3")
        .dangerous()
        .with_custom_certificate_verifier(capture.clone())
        .with_no_client_auth();
    config.enable_sni = send_sni;
    (config, capture)
}

/// Complete a TLS handshake on `port`. `None` as the name sends no SNI.
/// Returns the DER of the leaf the gateway presented.
pub fn tls_leaf(port: u16, sni: Option<&str>) -> Result<Vec<u8>, String> {
    let (config, capture) = capturing_config(sni.is_some());
    let name = rustls::pki_types::ServerName::try_from(sni.unwrap_or("no-sni.invalid").to_owned())
        .map_err(|e| e.to_string())?;
    let mut conn =
        rustls::ClientConnection::new(Arc::new(config), name).map_err(|e| e.to_string())?;
    let mut sock = TcpStream::connect_timeout(
        &SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_secs(5),
    )
    .map_err(|e| format!("connect: {e}"))?;
    sock.set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(|e| e.to_string())?;
    while conn.is_handshaking() {
        conn.complete_io(&mut sock)
            .map_err(|e| format!("handshake: {e}"))?;
    }
    let leaf = capture.leaf.lock().unwrap().clone();
    leaf.ok_or_else(|| "the server presented no certificate".to_owned())
}

/// Fingerprint of the leaf served on TLS for `sni`.
pub fn tls_fp(port: u16, sni: &str) -> Result<String, String> {
    tls_leaf(port, Some(sni)).map(|der| fingerprint(&der))
}

/// `GET /` over TLS with this SNI and `Host`. Status and body.
pub fn https_get(port: u16, host: &str) -> Option<(u16, String)> {
    let (config, _capture) = capturing_config(true);
    let name = rustls::pki_types::ServerName::try_from(host.to_owned()).ok()?;
    let mut conn = rustls::ClientConnection::new(Arc::new(config), name).ok()?;
    let mut sock = TcpStream::connect_timeout(
        &SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_secs(5),
    )
    .ok()?;
    sock.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
    let mut stream = rustls::Stream::new(&mut conn, &mut sock);
    stream
        .write_all(
            format!("GET / HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").as_bytes(),
        )
        .ok()?;
    read_response(&mut stream)
}

/// Complete a QUIC handshake with the gateway's QUIC listener and return the
/// leaf it presented.
pub fn quic_leaf(port: u16, sni: &str) -> Result<Vec<u8>, String> {
    let (config, capture) = capturing_config(true);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async {
        let endpoint = noq::Endpoint::client(SocketAddr::from(([127, 0, 0, 1], 0)))
            .map_err(|e| format!("client endpoint: {e}"))?;
        let client = iroh_relay::quic::QuicClient::new(endpoint.clone(), config);
        let conn = tokio::time::timeout(
            Duration::from_secs(10),
            client.create_conn(SocketAddr::from(([127, 0, 0, 1], port)), sni),
        )
        .await
        .map_err(|_| "QUIC handshake timed out".to_owned())?
        .map_err(|e| format!("QUIC handshake: {e:?}"))?;
        conn.close(0u32.into(), b"done");
        endpoint.wait_idle().await;
        Ok::<(), String>(())
    })?;
    let leaf = capture.leaf.lock().unwrap().clone();
    leaf.ok_or_else(|| "the QUIC server presented no certificate".to_owned())
}

// ── The publisher barrier, test side ─────────────────────────────────────────

#[derive(Default)]
struct GateState {
    hold: Vec<String>,
    at: Option<String>,
    let_go: bool,
    seen: Vec<String>,
    closed: bool,
}

/// The other end of the gateway's `MJOLNIR_TEST_PUBLISH_GATE` socket. The
/// publisher announces each step and waits. A step the test holds stays
/// blocked until `release`.
pub struct Gate {
    pub path: PathBuf,
    state: Arc<(Mutex<GateState>, Condvar)>,
}

impl Gate {
    pub fn new(dir: &Path) -> Self {
        Self::named(dir, "gate.sock")
    }

    pub fn named(dir: &Path, name: &str) -> Self {
        let path = dir.join(name);
        let listener = UnixListener::bind(&path).expect("bind gate socket");
        let state = Arc::new((Mutex::new(GateState::default()), Condvar::new()));
        let shared = Arc::clone(&state);
        std::thread::spawn(move || {
            // A restarted gateway connects again.
            for conn in listener.incoming() {
                if shared.0.lock().unwrap_or_else(|e| e.into_inner()).closed {
                    return;
                }
                let Ok(conn) = conn else { continue };
                let shared = Arc::clone(&shared);
                std::thread::spawn(move || {
                    let mut writer = conn.try_clone().expect("clone gate socket");
                    let mut lines = BufReader::new(conn).lines();
                    while let Some(Ok(step)) = lines.next() {
                        let (lock, changed) = &*shared;
                        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
                        state.seen.push(step.clone());
                        if state.hold.contains(&step) && !state.closed {
                            state.at = Some(step.clone());
                            changed.notify_all();
                            while !state.let_go && !state.closed {
                                state = changed.wait(state).unwrap_or_else(|e| e.into_inner());
                            }
                            state.let_go = false;
                            state.at = None;
                        }
                        changed.notify_all();
                        drop(state);
                        if writer.write_all(b".").is_err() {
                            break;
                        }
                    }
                });
            }
        });
        Self { path, state }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, GateState> {
        self.state.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Stop the publisher the next time it reaches `step`.
    pub fn hold(&self, step: &str) {
        self.lock().hold.push(step.to_owned());
    }

    pub fn unhold(&self, step: &str) {
        self.lock().hold.retain(|held| held != step);
    }

    /// Wait until the publisher is blocked at `step`.
    pub fn wait_at(&self, step: &str) {
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut state = self.lock();
        while state.at.as_deref() != Some(step) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                let seen = state.seen.clone();
                drop(state);
                panic!("the publisher never stopped at {step}; it announced {seen:?}");
            }
            state = self
                .state
                .1
                .wait_timeout(state, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    /// Let the publisher leave the step it is blocked at.
    pub fn release(&self) {
        self.lock().let_go = true;
        self.state.1.notify_all();
    }

    /// Stop holding `step` and let the publisher go on from it.
    pub fn pass(&self, step: &str) {
        self.unhold(step);
        self.release();
    }

    pub fn seen(&self) -> Vec<String> {
        self.lock().seen.clone()
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        self.lock().closed = true;
        self.state.1.notify_all();
        // The listener's thread sees it at the next connection.
        let _ = UnixStream::connect(&self.path);
    }
}

// ── The gateway process ──────────────────────────────────────────────────────

/// Timings handed to the binary through its test seams, in milliseconds.
#[derive(Clone)]
pub struct Timing {
    pub budget: u64,
    pub http: u64,
    pub poll: u64,
    pub pass: u64,
    pub propagation: u64,
    pub account_retry: u64,
    pub local_retry: u64,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            budget: 20_000,
            http: 5_000,
            poll: 20,
            pass: 400,
            propagation: 0,
            account_retry: 600_000,
            local_retry: 400,
        }
    }
}

pub struct Gw {
    child: Child,
    /// The gateway exits when this closes, so a test process that dies
    /// leaves no gateway behind.
    _stdin: Option<std::process::ChildStdin>,
    pub state: PathBuf,
    pub config: PathBuf,
    log_path: PathBuf,
    pub plain: u16,
    pub tls: u16,
    pub quic: Option<u16>,
}

fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn port_after(log: &str, marker: &str) -> Option<u16> {
    let rest = &log[log.find(marker)? + marker.len()..];
    let start = rest.find("127.0.0.1:")? + "127.0.0.1:".len();
    let digits: String = rest[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

impl Gw {
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn log(&self) -> String {
        strip_ansi(&std::fs::read_to_string(&self.log_path).unwrap_or_default())
    }

    pub fn wait_log(&self, needle: &str) {
        assert!(
            eventually(Duration::from_secs(30), || self.log().contains(needle)),
            "the gateway never logged {needle:?}\n{}",
            self.log()
        );
    }

    pub fn running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn signal(&self, signal: &str) {
        let status = Command::new("kill")
            .args([signal, &self.pid().to_string()])
            .status()
            .expect("run kill");
        assert!(status.success(), "kill {signal} failed");
    }

    pub fn hup(&self) {
        self.signal("-HUP");
    }

    /// Wait until the process has ended by itself.
    pub fn wait_exit(&mut self) -> std::process::ExitStatus {
        wait_for(Duration::from_secs(30), || {
            self.child.try_wait().expect("wait for the gateway")
        })
        .unwrap_or_else(|| panic!("the gateway did not end\n{}", self.log()))
    }

    /// SIGKILL, as a crash or power loss would end it.
    pub fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Raw contents of `applied-config`, if the file is there.
    pub fn marker(&self) -> Option<String> {
        read_marker(&self.state)
    }

    pub fn marker_mode(&self) -> Option<u32> {
        std::fs::metadata(self.state.join("applied-config"))
            .ok()
            .map(|meta| meta.permissions().mode() & 0o777)
    }

    /// The digest `config check` computes for the files on disk now, as the
    /// marker would hold it.
    pub fn disk_marker(&self) -> String {
        format!("{}\n", check_digest(&self.config))
    }
}

impl Drop for Gw {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Run `config check --json` and return the parsed object.
/// Raw contents of `applied-config` in `state`. Something that is not a
/// regular file there counts as no marker, and opening a pipe would block.
pub fn read_marker(state: &Path) -> Option<String> {
    let path = state.join("applied-config");
    if !std::fs::symlink_metadata(&path).ok()?.is_file() {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// Run `command` to its end. A command that does not end in 90 seconds is
/// killed and fails the test.
fn bounded(mut command: Command, what: &str) -> std::process::Output {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the gateway");
    // Read while it runs. A full pipe would stop it.
    fn drain(mut pipe: impl Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut all = Vec::new();
            pipe.read_to_end(&mut all).expect("read output");
            all
        })
    }
    let stdout = drain(child.stdout.take().expect("stdout"));
    let stderr = drain(child.stderr.take().expect("stderr"));
    let Some(status) = wait_for(Duration::from_secs(90), || child.try_wait().expect("wait")) else {
        child.kill().expect("kill the gateway");
        panic!("`mjolnir-gateway {what}` did not finish");
    };
    std::process::Output {
        status,
        stdout: stdout.join().expect("stdout"),
        stderr: stderr.join().expect("stderr"),
    }
}

pub fn config_check(config: &Path) -> Result<serde_json::Value, String> {
    let mut command = Command::new(bin());
    // Whose requests file counts depends on who owns the state directory, and
    // the machine may have a gateway of its own.
    command
        .env("STATE_DIRECTORY", config.parent().expect("a directory"))
        .args(["config", "check", "--json", "--config"])
        .arg(config);
    let out = bounded(command, "config check");
    if !out.status.success() {
        assert!(out.stdout.is_empty(), "a failed check printed to stdout");
        return Err(String::from_utf8_lossy(&out.stderr).to_string());
    }
    serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())
}

pub fn check_digest(config: &Path) -> String {
    config_check(config).expect("config check")["digest"]
        .as_str()
        .expect("digest")
        .to_owned()
}

/// `chown` of `path` and everything below it.
pub fn give_to(path: &Path, uid: u32, gid: u32) {
    std::os::unix::fs::lchown(path, Some(uid), Some(gid)).expect("chown");
    if path.symlink_metadata().expect("lstat").is_dir() {
        for entry in std::fs::read_dir(path).expect("read directory") {
            give_to(&entry.expect("entry").path(), uid, gid);
        }
    }
}

/// One test's directory, fakes and gateway settings.
pub struct Env {
    pub tmp: tempfile::TempDir,
    pub world: Arc<World>,
    pub timing: Timing,
    pub gate: Option<Gate>,
    /// Stops the issuer, on a socket of its own.
    pub issue_gate: Option<Gate>,
    pub extra_env: Vec<(String, String)>,
    /// Start this binary, and not the one under test.
    pub program: Option<PathBuf>,
    /// Take the CA's address from the configuration alone.
    pub directory_from_file: bool,
    /// Run the gateway as this user and group. The test must be root.
    pub run_as: Option<(u32, u32)>,
    /// The `[tls]` certificate a config without ACME is given.
    pub static_cert: Made,
    starts: std::cell::Cell<u32>,
    finished: std::cell::Cell<bool>,
}

impl Env {
    pub fn new() -> Self {
        Self::new_in(&std::env::temp_dir())
    }

    pub fn new_in(parent: &Path) -> Self {
        let tmp = tempfile::tempdir_in(parent).expect("temp dir");
        let world = World::new();
        world.grant("tok", &["example.com"]);
        std::fs::write(tmp.path().join("token"), "tok\n").expect("write token");
        std::fs::create_dir(tmp.path().join("state")).expect("state dir");
        let static_cert = self_signed(&["static.example.com"], days(-1), days(365));
        std::fs::write(tmp.path().join("static.crt"), &static_cert.cert_pem).expect("static cert");
        std::fs::write(tmp.path().join("static.key"), &static_cert.key_pem).expect("static key");
        Self {
            tmp,
            world,
            timing: Timing::default(),
            gate: None,
            issue_gate: None,
            extra_env: Vec::new(),
            program: None,
            directory_from_file: false,
            run_as: None,
            static_cert,
            starts: std::cell::Cell::new(0),
            finished: std::cell::Cell::new(false),
        }
    }

    pub fn with_gate(mut self) -> Self {
        self.gate = Some(Gate::new(self.tmp.path()));
        self
    }

    pub fn with_issue_gate(mut self) -> Self {
        self.issue_gate = Some(Gate::named(self.tmp.path(), "issue.sock"));
        self
    }

    pub fn issue_gate(&self) -> &Gate {
        self.issue_gate
            .as_ref()
            .expect("this test has an issue gate")
    }

    pub fn requests_path(&self) -> PathBuf {
        self.dir().join("cert-requests.json")
    }

    /// Replace the requests file, as the controller does. Returns its digest.
    pub fn request(&self, names: &[&str]) -> String {
        static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let write = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let rows: Vec<_> = names
            .iter()
            .map(|name| {
                serde_json::json!({
                    "name": name, "binding": "app", "binding_ref": "shop",
                    "requested_by": "u1", "requested_unix": 1_798_675_200,
                })
            })
            .collect();
        let doc = serde_json::json!({
            "version": 1, "write": format!("{write:032x}"), "names": rows, "withdrawing": [],
        });
        self.write_requests(doc.to_string().as_bytes())
    }

    pub fn write_requests(&self, bytes: &[u8]) -> String {
        let new = self.dir().join("cert-requests.json.new");
        std::fs::write(&new, bytes).expect("write requests");
        // Whatever the umask of the user who runs the tests.
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o640))
            .expect("mode of requests");
        std::fs::rename(&new, self.requests_path()).expect("rename requests");
        fingerprint(bytes)
    }

    pub fn gate(&self) -> &Gate {
        self.gate.as_ref().expect("this test has a gate")
    }

    pub fn dir(&self) -> &Path {
        self.tmp.path()
    }

    pub fn state(&self) -> PathBuf {
        self.dir().join("state")
    }

    pub fn config_path(&self) -> PathBuf {
        self.dir().join("gateway.toml")
    }

    pub fn set_token(&self, token: &str) {
        std::fs::write(self.dir().join("token"), format!("{token}\n")).expect("write token");
    }

    /// The listener lines every config starts with. Port 0 lets the kernel
    /// choose; the harness reads the real ports from the log.
    pub fn listeners(&self) -> String {
        "listen = \"127.0.0.1:0\"\nlisten_tls = \"127.0.0.1:0\"\nconnect_timeout_secs = 2\n"
            .to_owned()
    }

    /// An `[acme]` section pointing at the stand-in CA. `extra` is appended.
    pub fn acme(&self, extra: &str) -> String {
        self.acme_as("certs@example.com", extra)
    }

    pub fn acme_as(&self, email: &str, extra: &str) -> String {
        format!(
            "\n[acme]\nenabled = true\nemail = \"{email}\"\ndirectory = \"{}\"\ncloudflare_api_token_file = \"{}\"\n{extra}\n",
            self.world.directory_url(),
            self.dir().join("token").display(),
        )
    }

    /// The `[tls]` section naming the static certificate.
    pub fn static_tls(&self) -> String {
        format!(
            "\n[tls]\ncert = \"{}\"\nkey = \"{}\"\n",
            self.dir().join("static.crt").display(),
            self.dir().join("static.key").display(),
        )
    }

    /// The whole base file: listeners, then `body`. A body with neither ACME
    /// nor a certificate of its own gets the static one, because a TLS
    /// listener without a certificate source does not load.
    pub fn config_text(&self, body: &str) -> String {
        let tls = if body.contains("[acme]") || body.contains("[tls]") {
            String::new()
        } else {
            self.static_tls()
        };
        format!("{}{body}{tls}", self.listeners())
    }

    pub fn write_config(&self, body: &str) -> PathBuf {
        let path = self.config_path();
        std::fs::write(&path, self.config_text(body)).expect("write config");
        path
    }

    pub fn command(&self) -> Command {
        self.command_of(self.program.as_deref().unwrap_or(bin()))
    }

    fn command_of(&self, program: &Path) -> Command {
        let mut command = Command::new(program);
        command
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("NO_COLOR", "1")
            .env("STATE_DIRECTORY", self.state())
            .env("GATEWAY_CONFIG", self.config_path())
            .env("MJOLNIR_TEST_RELAY", "off")
            .env("MJOLNIR_TEST_CLOUDFLARE_API", self.world.cloudflare_url())
            .env(
                "MJOLNIR_TEST_ATTEMPT_BUDGET_MS",
                self.timing.budget.to_string(),
            )
            .env("MJOLNIR_TEST_HTTP_TIMEOUT_MS", self.timing.http.to_string())
            .env("MJOLNIR_TEST_ORDER_POLL_MS", self.timing.poll.to_string())
            .env(
                "MJOLNIR_TEST_PASS_INTERVAL_MS",
                self.timing.pass.to_string(),
            )
            .env(
                "MJOLNIR_TEST_PROPAGATION_MS",
                self.timing.propagation.to_string(),
            )
            .env(
                "MJOLNIR_TEST_ACCOUNT_RETRY_MS",
                self.timing.account_retry.to_string(),
            )
            .env(
                "MJOLNIR_TEST_LOCAL_RETRY_MS",
                self.timing.local_retry.to_string(),
            );
        if !self.directory_from_file {
            command.env("MJOLNIR_TEST_ACME_DIRECTORY", self.world.directory_url());
        }
        if let Some(gate) = &self.issue_gate {
            command.env("MJOLNIR_TEST_ISSUE_GATE", &gate.path);
        }
        if let Some(gate) = &self.gate {
            command.env("MJOLNIR_TEST_PUBLISH_GATE", &gate.path);
        }
        for (key, value) in &self.extra_env {
            command.env(key, value);
        }
        command
    }

    /// Start the gateway and wait until it accepts connections.
    pub fn start(&self) -> Gw {
        self.start_hooked(|_| {}).0
    }

    /// As `start`. `while_starting` gets the process id as soon as the gateway
    /// has logged that it is starting. The flag says whether that was before
    /// it was ready.
    pub fn start_hooked(&self, while_starting: impl FnOnce(u32)) -> (Gw, bool) {
        let mut while_starting = Some(while_starting);
        let mut early = false;
        let n = self.starts.get() + 1;
        self.starts.set(n);
        let log_path = self.dir().join(format!("gateway.{n}.log"));
        let log = std::fs::File::create(&log_path).expect("log file");
        let mut command = self.command();
        if let Some((uid, gid)) = self.run_as {
            // The build directory may be closed to that user.
            let copy = self.dir().join("mjolnir-gateway");
            if !copy.exists() {
                // Copied by a child. A write descriptor of this process would
                // be inherited by whatever another test starts at that moment,
                // and a file open for writing cannot be executed.
                let copied = Command::new("cp").arg(bin()).arg(&copy).status();
                assert!(copied.expect("run cp").success(), "copy the gateway");
            }
            give_to(self.dir(), uid, gid);
            command = self.command_of(&copy);
            command.uid(uid).gid(gid);
        }
        self.world.validate_at(None);
        let mut child = command
            .env("MJOLNIR_TEST_EXIT_WITH_STDIN", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .expect("spawn the gateway");
        let stdin = child.stdin.take();
        let read = || strip_ansi(&std::fs::read_to_string(&log_path).unwrap_or_default());
        // A configuration of tens of thousands of routes builds its table
        // after the drop-in log and before "Gateway ready". The default
        // minute is the whole suite. One test raises this.
        let ready_secs = std::env::var("MJOLNIR_TEST_READY_SECS")
            .ok()
            .and_then(|text| text.parse().ok())
            .unwrap_or(60);
        let deadline = Instant::now() + Duration::from_secs(ready_secs);
        loop {
            let text = read();
            let ready = text.contains("Gateway ready");
            if text.contains("gateway starting") {
                if let Some(hook) = while_starting.take() {
                    early = !ready;
                    hook(child.id());
                }
            }
            if ready {
                break;
            }
            if let Ok(Some(status)) = child.try_wait() {
                panic!("the gateway exited at startup with {status}\n{text}");
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                panic!("the gateway did not become ready\n{text}");
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let text = read();
        self.world
            .validate_at(port_after(&text, "Plaintext listener on"));
        let gw = Gw {
            child,
            _stdin: stdin,
            state: self.state(),
            config: self.config_path(),
            plain: port_after(&text, "Plaintext listener on").unwrap_or(0),
            tls: port_after(&text, "TLS listener on").unwrap_or(0),
            quic: port_after(&text, "QUIC listener ready"),
            log_path,
        };
        (gw, early)
    }

    /// Run the binary to completion with these arguments.
    pub fn run(&self, args: &[&str]) -> std::process::Output {
        let mut command = self.command();
        command.args(args);
        if args.starts_with(&["cert", "issue"]) {
            // The old path may run beside no gateway at all.
            self.world.trust_answers_without_a_gateway();
        }
        bounded(command, &args.join(" "))
    }

    /// End the test: the fakes must have seen nothing they were not told to
    /// expect, and no TXT record may be left behind.
    pub fn finish(self) {
        self.finished.set(true);
        let violations = self.world.violations();
        assert!(violations.is_empty(), "the fakes saw: {violations:#?}");
        // The record goes after the certificate is served.
        eventually(Duration::from_secs(15), || {
            self.world.live_records().is_empty()
        });
        let left = self.world.live_records();
        assert!(left.is_empty(), "TXT records left behind: {left:?}");
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        self.world.shutdown();
        if !self.finished.get() && !std::thread::panicking() {
            panic!("the test ended without Env::finish, so the fakes were never checked");
        }
    }
}
