//! The serving socket, against the real binary. A case that needs Linux, root
//! or systemd prints `skipped: <reason>` where that is missing. With
//! `MJOLNIR_TEST_REQUIRE_LINUX_FIXTURES=1` a Linux run without root, the user
//! `nobody` or systemd fails instead.

use std::io::{Read, Write};
use std::net::SocketAddr;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{symlink, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::fakes::Stage;
use super::harness::*;

fn domain(suffix: &str, fallthrough: &str, wildcard: Option<bool>) -> String {
    let wildcard = match wildcard {
        Some(value) => format!("wildcard = {value}\n"),
        None => String::new(),
    };
    format!("\n[[domain]]\nsuffix = \"{suffix}\"\nfallthrough = \"{fallthrough}\"\n{wildcard}")
}

fn route(apex: &str, subdomain: &str, backend: SocketAddr) -> String {
    format!(
        "\n[[route]]\napex = \"{apex}\"\nsubdomain = \"{subdomain}\"\nbackend = \"{backend}\"\n"
    )
}

const WAIT: Duration = Duration::from_secs(30);

const ASK: &[u8] = b"{\"v\":1,\"op\":\"serving\"}\n";
const NO_SOCKET: &str = "serving socket was not created";

/// A directory of mode 0700 under `/tmp`, short enough for a socket path, and
/// gone with the test.
pub(super) struct Dir(tempfile::TempDir);

impl std::ops::Deref for Dir {
    type Target = Path;
    fn deref(&self) -> &Path {
        self.0.path()
    }
}

pub(super) fn sock_dir() -> Dir {
    let dir = tempfile::Builder::new()
        .prefix("mgs")
        .tempdir_in("/tmp")
        .unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    Dir(dir)
}

fn set_socket(env: &mut Env, sock: &Path) {
    env.extra_env.push((
        "MJOLNIR_GATEWAY_SERVING_SOCKET".into(),
        sock.display().to_string(),
    ));
}

/// Give the gateway a socket in `dir`. Returns its path.
pub(super) fn give_socket(env: &mut Env, dir: &Path) -> PathBuf {
    let sock = dir.join("s.sock");
    set_socket(env, &sock);
    sock
}

fn hook(env: &mut Env, key: &str, value: &str) {
    env.extra_env.push((key.into(), value.into()));
}

fn env_with_socket(dir: &Path) -> (Env, PathBuf) {
    let mut env = Env::new().with_gate();
    let sock = dir.join("s.sock");
    set_socket(&mut env, &sock);
    (env, sock)
}

/// `app.example.com` is routed to the backend that answers `body`.
pub(super) fn proxied(gw: &Gw, body: &str) {
    assert_eq!(
        http_get(gw.plain, "app.example.com"),
        Some((200, body.to_owned())),
        "{}",
        gw.log()
    );
}

/// The bring-up ended without a socket, said so once, and routes are served.
fn no_socket(gw: &Gw, body: &str) {
    gw.wait_log(NO_SOCKET);
    proxied(gw, body);
    let log = gw.log();
    assert_eq!(log.matches(NO_SOCKET).count(), 1, "{log}");
    assert!(!log.contains("serving socket is listening"), "{log}");
}

/// The process id of the listener, from the kernel, after a whole answer.
fn answered_by(sock: &Path) -> u32 {
    let asked = mjolnir_gateway::serving::exchange(sock, None);
    asked.unwrap_or_else(|err| panic!("ask {sock:?}: {err}")).1
}

/// `(device, inode)` of the entry itself.
fn entry(path: &Path) -> (u64, u64) {
    let meta = std::fs::symlink_metadata(path).unwrap();
    (meta.dev(), meta.ino())
}

fn stale_socket(path: &Path) {
    // Dropping a std listener leaves the name. A connect is then refused.
    drop(UnixListener::bind(path).unwrap());
}

pub(super) fn wait_ready(gw: &Gw) {
    gw.wait_log("serving socket is listening");
}

fn read_line(stream: &mut UnixStream) -> Vec<u8> {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        if std::time::Instant::now() > deadline {
            panic!("answer had no newline after {} bytes", buf.len());
        }
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if let Some(pos) = chunk[..n].iter().position(|byte| *byte == b'\n') {
                    buf.extend_from_slice(&chunk[..=pos]);
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            Err(err)
                if err.kind() == std::io::ErrorKind::TimedOut
                    || err.kind() == std::io::ErrorKind::WouldBlock =>
            {
                continue;
            }
            Err(err) => panic!("read: {err}; {} bytes so far", buf.len()),
        }
    }
    buf
}

pub(super) fn ask(sock: &Path, host: Option<&str>) -> serde_json::Value {
    let mut stream =
        UnixStream::connect(sock).unwrap_or_else(|err| panic!("connect {sock:?}: {err}"));
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let mut request = serde_json::json!({"v": 1, "op": "serving"});
    if let Some(host) = host {
        request["host"] = serde_json::json!(host);
    }
    let mut line = request.to_string();
    line.push('\n');
    stream.write_all(line.as_bytes()).unwrap();
    let buf = read_line(&mut stream);
    serde_json::from_slice(&buf)
        .unwrap_or_else(|err| panic!("json {err} after {} bytes", buf.len()))
}

/// Send `bytes` and read to the end. The gateway must close the connection.
pub(super) fn raw(sock: &Path, bytes: &[u8]) -> Vec<u8> {
    let mut stream = UnixStream::connect(sock).unwrap();
    stream.write_all(bytes).unwrap();
    until_closed(&mut stream)
}

/// Everything up to the close. A reset is a close with something unread.
pub(super) fn until_closed(stream: &mut UnixStream) -> Vec<u8> {
    if let Err(err) = stream.set_read_timeout(Some(Duration::from_secs(10))) {
        // macOS refuses this once the peer has closed. No read blocks then.
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    }
    let mut got = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => return got,
            Ok(read) => got.extend_from_slice(&chunk[..read]),
            Err(err) if err.kind() == std::io::ErrorKind::ConnectionReset => return got,
            Err(err) => panic!("the connection was not closed: {err}"),
        }
    }
}

pub(super) fn error_of(sock: &Path, request: &str) -> String {
    let answer: serde_json::Value = serde_json::from_slice(&raw(sock, request.as_bytes())).unwrap();
    assert_eq!(answer.as_object().unwrap().len(), 2, "{answer}");
    assert_eq!(answer["v"], 1);
    answer["error"].as_str().unwrap().to_owned()
}

pub(super) fn generation(value: &serde_json::Value) -> i64 {
    value["applied"]["generation"].as_i64().unwrap()
}

fn started(value: &serde_json::Value) -> i64 {
    value["reload"]["started"].as_i64().unwrap()
}

fn finished(value: &serde_json::Value) -> i64 {
    value["reload"]["finished"].as_i64().unwrap()
}

fn hosts_of(value: &serde_json::Value) -> Vec<String> {
    value["applied"]["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|host| host["fqdn"].as_str().unwrap().to_owned())
        .collect()
}

fn backend_of(value: &serde_json::Value, fqdn: &str) -> String {
    value["applied"]["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|host| host["fqdn"] == fqdn && host["serving"] == true)
        .unwrap_or_else(|| panic!("no serving {fqdn} in {value}"))["backend"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn body_routing(addr: std::net::SocketAddr) -> String {
    format!(
        "{}{}",
        domain("example.com", "none", Some(false)),
        route("example.com", "app", addr)
    )
}

#[test]
fn g2a_the_count_is_raised_before_the_first_read() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    let first = backend("g2a-a");
    let second = backend("g2a-b");
    env.write_config(&body_routing(first));
    env.gate().hold("reload:start");
    let gw = env.start();
    wait_ready(&gw);
    let boot = ask(&sock, None);
    assert_eq!(started(&boot), 0);
    assert_eq!(finished(&boot), 0);
    assert_eq!(generation(&boot), 0);

    gw.hup();
    env.gate().wait_at("reload:start");
    let held = ask(&sock, None);
    assert_eq!(
        started(&held),
        finished(&held) + 1,
        "started must already be raised at reload:start, before the read"
    );
    env.write_config(&body_routing(second));
    env.gate().pass("reload:start");
    gw.wait_log("route table swapped");
    let after = ask(&sock, None);
    assert!(generation(&after) > generation(&boot));
    assert_eq!(backend_of(&after, "app.example.com"), second.to_string());
    assert_eq!(
        http_get(gw.plain, "app.example.com"),
        Some((200, "g2a-b".into()))
    );
    env.finish();
}

#[test]
fn g2b_an_older_load_never_shows_a_newer_file() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    let kept = backend("g2b-old");
    let added = backend("g2b-new");
    env.write_config(&body_routing(kept));
    env.gate().hold("reload:built");
    env.gate().hold("reload:done");
    let gw = env.start();
    wait_ready(&gw);
    gw.hup();
    env.gate().wait_at("reload:built");
    env.write_config(&format!(
        "{}{}",
        body_routing(kept),
        route("example.com", "fresh", added)
    ));
    let during = ask(&sock, None);
    let s = started(&during);
    gw.hup();
    env.gate().pass("reload:built");
    env.gate().wait_at("reload:done");
    let at_s = ask(&sock, None);
    assert_eq!(
        generation(&at_s),
        s,
        "generation at reload:done is the attempt that was held"
    );
    assert!(
        !hosts_of(&at_s)
            .iter()
            .any(|fqdn| fqdn == "fresh.example.com"),
        "generation {s} showed a file written after that attempt had read: {at_s}"
    );
    env.gate().unhold("reload:built");
    env.gate().unhold("reload:done");
    env.gate().release();
    assert!(eventually(WAIT, || {
        UnixStream::connect(&sock)
            .ok()
            .map(|_| {
                generation(&ask(&sock, None)) > s
                    && hosts_of(&ask(&sock, None))
                        .iter()
                        .any(|f| f == "fresh.example.com")
            })
            .unwrap_or(false)
    }));
    let later = ask(&sock, None);
    assert!(generation(&later) > s);
    assert!(hosts_of(&later)
        .iter()
        .any(|fqdn| fqdn == "fresh.example.com"));
    env.finish();
}

#[test]
fn g2c_the_wanted_route_from_an_older_load() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    let to_a = backend("g2c-a");
    let to_b = backend("g2c-b");
    env.write_config(&body_routing(to_a));
    env.gate().hold("reload:built");
    env.gate().hold("reload:done");
    let gw = env.start();
    wait_ready(&gw);
    let boot = ask(&sock, None);
    let g = generation(&boot);
    assert_eq!(backend_of(&boot, "app.example.com"), to_a.to_string());

    env.write_config(&body_routing(to_b));
    gw.hup();
    env.gate().wait_at("reload:built");
    let at_g = ask(&sock, None);
    assert_eq!(generation(&at_g), g);
    assert_eq!(backend_of(&at_g, "app.example.com"), to_a.to_string());

    env.write_config(&body_routing(to_a));
    let s = started(&ask(&sock, None));
    gw.hup();
    env.gate().pass("reload:built");
    env.gate().wait_at("reload:done");
    let at_s = ask(&sock, None);
    assert_eq!(generation(&at_s), s);
    assert_eq!(backend_of(&at_s, "app.example.com"), to_b.to_string());

    env.gate().unhold("reload:built");
    env.gate().unhold("reload:done");
    env.gate().release();
    assert!(eventually(WAIT, || {
        let value = ask(&sock, None);
        generation(&value) > s && backend_of(&value, "app.example.com") == to_a.to_string()
    }));
    env.finish();
}

#[test]
fn g6_unchanged_reload_digest_and_restart() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    let addr = backend("g6-digest");
    let path = env.write_config(&body_routing(addr));
    let gw = env.start();
    wait_ready(&gw);
    assert!(eventually(WAIT, || gw.marker().is_some()));
    let boot = ask(&sock, None);
    let digest = check_digest(&path);
    assert_eq!(boot["applied"]["digest"], digest);
    assert_eq!(gw.marker().unwrap().trim(), digest);
    assert_eq!(generation(&boot), 0);
    let instance = boot["instance"].as_str().unwrap().to_owned();

    gw.hup();
    assert!(eventually(WAIT, || generation(&ask(&sock, None)) == 1));
    let same = ask(&sock, None);
    assert_eq!(same["applied"]["digest"], digest);
    assert_eq!(finished(&same), started(&same));
    assert!(same["reload"]["rejected"].is_null());

    env.write_config(&format!("{}# changed\n", body_routing(addr)));
    let path = env.config_path();
    gw.hup();
    let next_digest = check_digest(&path);
    assert!(eventually(WAIT, || ask(&sock, None)["applied"]["digest"]
        == next_digest));
    assert!(eventually(WAIT, || gw.marker()
        == Some(format!(
            "{next_digest}
"
        ))));

    drop(gw);
    let gw = env.start();
    wait_ready(&gw);
    let restarted = ask(&sock, None);
    assert_ne!(restarted["instance"].as_str().unwrap(), instance);
    assert_eq!(generation(&restarted), 0);
    env.finish();
}

#[test]
fn g6_refused_reloads_name_a_kind_and_keep_the_old_table() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    let addr = backend("g6-keep");
    let good = body_routing(addr);
    let cfg = env.write_config(&good);
    let gw = env.start();
    wait_ready(&gw);
    assert!(eventually(WAIT, || gw.marker().is_some()));
    let marker = gw.marker();
    let boot = ask(&sock, None);

    let mut attempt = 0;
    let mut refused = |kind: &str| {
        attempt += 1;
        gw.hup();
        assert!(
            eventually(WAIT, || finished(&ask(&sock, None)) == attempt),
            "{}",
            gw.log()
        );
        let answer = ask(&sock, None);
        // Digest, generation, apexes and every declaration.
        assert_eq!(answer["applied"], boot["applied"], "{kind}");
        assert_eq!(
            answer["reload"],
            serde_json::json!({
                "started": attempt,
                "finished": attempt,
                "rejected": {"attempt": attempt, "kind": kind},
            })
        );
        assert!(!answer.to_string().contains("zzsecretzz"), "{answer}");
        assert_eq!(gw.marker(), marker);
        proxied(&gw, "g6-keep");
    };

    env.write_config("zzsecretzz is not toml [[[");
    refused("parse");
    env.write_config(&format!(
        "{}{}",
        domain("example.com", "zzsecretzz", Some(false)),
        route("example.com", "app", addr)
    ));
    refused("invalid");
    std::fs::remove_file(&cfg).unwrap();
    refused("invalid");
    // A directory is not a readable file, for root either.
    std::fs::create_dir(&cfg).unwrap();
    refused("io");
    std::fs::remove_dir(&cfg).unwrap();

    env.write_config(&good);
    gw.hup();
    assert!(eventually(WAIT, || generation(&ask(&sock, None)) == 5));
    assert!(ask(&sock, None)["reload"]["rejected"].is_null());
    env.finish();
}

#[test]
fn g6_a_listener_change_is_applied_and_the_listeners_stay() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    let first = backend("g6-listen-a");
    let second = backend("g6-listen-b");
    env.write_config(&body_routing(first));
    let gw = env.start();
    wait_ready(&gw);
    proxied(&gw, "g6-listen-a");
    let free = {
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        probe.local_addr().unwrap().port()
    };
    // The listener alone, then together with another backend.
    for (attempt, addr, body) in [(1, first, "g6-listen-a"), (2, second, "g6-listen-b")] {
        std::fs::write(
            env.config_path(),
            format!(
                "listen = \"127.0.0.1:{free}\"\nlisten_tls = \"127.0.0.1:0\"\nconnect_timeout_secs = 2\n{}{}",
                body_routing(addr),
                env.static_tls()
            ),
        )
        .unwrap();
        gw.hup();
        assert!(eventually(WAIT, || finished(&ask(&sock, None)) == attempt));
        let applied = ask(&sock, None);
        assert_eq!(generation(&applied), attempt);
        assert!(applied["reload"]["rejected"].is_null());
        assert_eq!(backend_of(&applied, "app.example.com"), addr.to_string());
        assert_eq!(applied["applied"]["digest"], check_digest(&gw.config));
        assert!(
            eventually(WAIT, || gw.marker() == Some(gw.disk_marker())),
            "applied-config is {:?}",
            gw.marker()
        );
        proxied(&gw, body);
        assert_eq!(http_get(free, "app.example.com"), None, "a listener moved");
        assert!(eventually(WAIT, || {
            gw.log().matches("listener settings changed").count() == attempt as usize
        }));
    }
    env.finish();
}

#[test]
fn g6_marker_failure_before_the_swap_is_refused_and_after_is_applied() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    let one = backend("g6-m1");
    let two = backend("g6-m2");
    env.write_config(&body_routing(one));
    let gw = env.start();
    wait_ready(&gw);
    assert!(eventually(WAIT, || gw.marker().is_some()));
    let boot = ask(&sock, None);
    let is_refused = |attempt: i64| {
        assert!(eventually(WAIT, || finished(&ask(&sock, None)) == attempt));
        let answer = ask(&sock, None);
        assert_eq!(
            answer["reload"]["rejected"],
            serde_json::json!({"attempt": attempt, "kind": "marker"})
        );
        assert_eq!(answer["applied"], boot["applied"]);
        proxied(&gw, "g6-m1");
    };
    env.write_config(&body_routing(two));

    // Staging fails: the state directory is a file, so nothing can be
    // written beside the marker, by root either.
    let aside = env.dir().join("state-aside");
    std::fs::rename(&gw.state, &aside).unwrap();
    std::fs::write(&gw.state, b"").unwrap();
    gw.hup();
    is_refused(1);
    assert!(!env
        .gate()
        .seen()
        .iter()
        .any(|step| step == "publish:staged"));
    std::fs::remove_file(&gw.state).unwrap();
    std::fs::rename(&aside, &gw.state).unwrap();

    // Staged, and the old marker cannot be removed.
    let marker = gw.state.join("applied-config");
    std::fs::remove_file(&marker).unwrap();
    std::fs::create_dir(&marker).unwrap();
    std::fs::write(marker.join("keep"), b"").unwrap();
    gw.hup();
    is_refused(2);
    assert!(env
        .gate()
        .seen()
        .iter()
        .any(|step| step == "publish:staged"));
    std::fs::remove_dir_all(&marker).unwrap();

    // Swapped, and the new marker cannot be written.
    env.gate().hold("publish:swapped");
    gw.hup();
    env.gate().wait_at("publish:swapped");
    std::fs::create_dir(&marker).unwrap();
    env.gate().pass("publish:swapped");
    gw.wait_log("applied-config was not written; the new table is live");
    let applied = ask(&sock, None);
    assert_eq!(generation(&applied), 3);
    assert_eq!(finished(&applied), 3);
    assert!(applied["reload"]["rejected"].is_null());
    proxied(&gw, "g6-m2");
    env.finish();
}

#[test]
fn g6_a_stored_certificate_does_not_move_the_counters() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    env.world.allow_orders("a.example.com", 1);
    env.world.hold(Stage::Finalize, "a.example.com");
    env.write_config(&format!(
        "{}{}",
        domain("example.com", "none", Some(false)),
        env.acme("domains = [\"a.example.com\"]\n")
    ));
    let gw = env.start();
    wait_ready(&gw);
    env.world.wait_held(Stage::Finalize, "a.example.com");
    let before = ask(&sock, None);
    assert!(!gw.log().contains("stored certificate is now served"));
    env.world.release(Stage::Finalize, "a.example.com");
    gw.wait_log("stored certificate is now served");
    let leaf = tls_leaf(gw.tls, Some("a.example.com")).unwrap();
    assert_eq!(env.world.issued("a.example.com"), [leaf]);
    assert_eq!(ask(&sock, None), before);
    env.finish();
}

/// An HTTP server on a unix socket that answers every request with `body`.
fn unix_backend(path: &Path, body: &'static str) {
    let listener = UnixListener::bind(path).unwrap();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let mut conn = conn.unwrap();
            let mut seen = Vec::new();
            let mut chunk = [0u8; 1024];
            while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                match conn.read(&mut chunk) {
                    Ok(read) if read > 0 => seen.extend_from_slice(&chunk[..read]),
                    _ => break,
                }
            }
            let length = body.len();
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}"
            );
            if conn.write_all(reply.as_bytes()).is_err() {
                continue;
            }
        }
    });
}

const NODE: &str = "ybndrfg8ejkmcpqxot1uwisza345h769ybndrfg8ejkmcpqxot1u";

fn alias(subdomain: &str) -> String {
    format!("\n[[alias]]\napex = \"example.com\"\nsubdomain = \"{subdomain}\"\nnode = \"{NODE}\"\n")
}

#[test]
fn g6_what_is_marked_and_classed_is_what_is_served() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    let unix = dir.join("u.sock");
    unix_backend(&unix, "to-unix");
    let first = backend("to-first");
    let second = backend("to-second");
    env.write_config(
        &[
            domain("example.com", "none", Some(false)),
            domain("sub.example.com", "iroh", Some(true)),
            domain("parked.test", "parked", Some(true)),
            domain("sites.test", "sites", Some(true)),
            route("example.com", "two", first),
            route("example.com", "two", second),
            route("example.com", "same", first),
            route("example.com", "same", first),
            route("example.com", "both", second),
            route("example.com", "in.sub", first),
            alias("both"),
            alias("only"),
            format!(
                "\n[[route]]\napex = \"example.com\"\nsubdomain = \"unixd\"\nbackend = \"unix:{}\"\nrequire_tls = true\n",
                unix.display()
            ),
        ]
        .concat(),
    );
    std::fs::create_dir(env.dir().join("gateway.d")).unwrap();
    std::fs::write(
        env.dir().join("gateway.d/apps.toml"),
        route("example.com", "drop", second),
    )
    .unwrap();
    let gw = env.start();
    wait_ready(&gw);
    let table = ask(&sock, None);
    assert!(table.get("host").is_none());
    let hosts = table["applied"]["hosts"].as_array().unwrap();
    assert_eq!(hosts.len(), 10, "every declaration is listed: {table}");
    let base = "gateway.toml";

    // Name, class, apex, then for a declared name its declarations in order
    // and the source and text of a real answer.
    type Declared = Option<(&'static [&'static str], &'static str, Option<&'static str>)>;
    let cases: [(&str, &str, Option<&str>, Declared); 12] = [
        (
            "two.example.com",
            "local",
            Some("example.com"),
            Some((&["route", "route"], base, Some("to-first"))),
        ),
        (
            "same.example.com",
            "local",
            Some("example.com"),
            Some((&["route", "route"], base, Some("to-first"))),
        ),
        (
            "both.example.com",
            "local",
            Some("example.com"),
            Some((&["route", "alias"], base, Some("to-second"))),
        ),
        (
            "in.sub.example.com",
            "local",
            Some("example.com"),
            Some((&["route"], base, Some("to-first"))),
        ),
        (
            "unixd.example.com",
            "local",
            Some("example.com"),
            Some((&["route"], base, Some("to-unix"))),
        ),
        (
            "drop.example.com",
            "local",
            Some("example.com"),
            Some((&["route"], "gateway.d/apps.toml", Some("to-second"))),
        ),
        (
            "only.example.com",
            "iroh",
            Some("example.com"),
            Some((&["alias"], base, None)),
        ),
        ("x.sub.example.com", "iroh", Some("sub.example.com"), None),
        ("x.parked.test", "parked", Some("parked.test"), None),
        ("x.sites.test", "reject", Some("sites.test"), None),
        ("nope.example.com", "reject", Some("example.com"), None),
        ("elsewhere.test", "reject", None, None),
    ];
    for (name, class, apex, declared) in cases {
        let answer = ask(&sock, Some(name));
        assert_eq!(answer["applied"], table["applied"]);
        let host = &answer["host"];
        assert_eq!(host["name"], name);
        assert_eq!(host["class"], class, "{name}");
        assert_eq!(host["apex"], serde_json::json!(apex), "{name}");
        let word = env.run(&[
            "config",
            "classify",
            name,
            "--config",
            gw.config.to_str().unwrap(),
        ]);
        assert_eq!(
            String::from_utf8(word.stdout).unwrap().trim(),
            class,
            "{name}"
        );

        let rows: Vec<_> = hosts.iter().filter(|row| row["fqdn"] == name).collect();
        let marks: Vec<_> = rows.iter().map(|row| row["serving"] == true).collect();
        let served = if name == "unixd.example.com" {
            https_get(gw.tls, name)
        } else {
            http_get(gw.plain, name)
        };
        let Some((kinds, source, body)) = declared else {
            assert!(rows.is_empty() && host["serving"].is_null(), "{host}");
            let (_, text) = served.unwrap();
            assert!(!text.starts_with("to-"), "{name} reached a backend: {text}");
            continue;
        };
        let listed: Vec<_> = rows
            .iter()
            .map(|row| row["kind"].as_str().unwrap())
            .collect();
        assert_eq!(listed, kinds, "{name}");
        // Only the first can be, and is, marked in each of these.
        let only_first: Vec<_> = (0..rows.len()).map(|at| at == 0).collect();
        assert_eq!(marks, only_first, "{name}");
        assert_eq!(
            host["serving"],
            serde_json::json!({"fqdn": name, "kind": kinds[0], "source": source})
        );
        assert_eq!(rows[0]["source"], source);
        match body {
            Some(body) => assert_eq!(served, Some((200, body.to_owned())), "{name}"),
            // The node does not exist, so the dial fails. No route answered.
            // The log says which node was dialled for it.
            None => {
                let status = served.map(|(status, _)| status);
                assert!(matches!(status, Some(502 | 504)), "{name}: {status:?}");
                let log = gw.log();
                let dialled: Vec<_> = log
                    .lines()
                    .filter(|line| line.contains("proxy decision"))
                    .filter(|line| line.contains(&format!("subdomain={NODE} ")))
                    .collect();
                assert_eq!(dialled.len(), 1, "{log}");
                assert!(dialled[0].contains("route=\"iroh\""), "{dialled:?}");
                assert!(dialled[0].contains("apex=example.com "), "{dialled:?}");
            }
        }
    }
    let row = |name: &str| hosts.iter().find(|row| row["fqdn"] == name).unwrap();
    assert_eq!(row("two.example.com")["backend"], first.to_string());
    let unixd = row("unixd.example.com");
    assert_eq!(unixd["unix"], unix.to_str().unwrap());
    assert!(unixd.get("tcp").is_none());
    let only = row("only.example.com");
    assert_eq!(only["backend"], NODE);
    assert!(only.get("tcp").is_none() && only.get("unix").is_none());
    env.finish();
}

#[test]
fn g6_a_class_belongs_to_the_generation_of_its_answer() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g6-class")));
    let gw = env.start();
    wait_ready(&gw);
    let name = Some("app.example.com");
    env.write_config(&domain("example.com", "parked", Some(false)));
    env.gate().hold("reload:built");
    gw.hup();
    env.gate().wait_at("reload:built");
    // The new files are read and not yet served.
    let held = ask(&sock, name);
    assert_eq!((started(&held), generation(&held)), (1, 0));
    assert_eq!(held["host"]["class"], "local");
    env.gate().pass("reload:built");
    let mut last = 0;
    assert!(eventually(WAIT, || {
        let answer = ask(&sock, name);
        last = generation(&answer);
        let (class, declared) = if last == 0 {
            ("local", 1)
        } else {
            ("parked", 0)
        };
        assert_eq!(answer["host"]["class"], class, "{answer}");
        assert_eq!(hosts_of(&answer).len(), declared);
        assert_eq!(answer["host"]["serving"].is_null(), declared == 0);
        last == 1
    }));
    env.finish();
}

#[test]
fn g6_addresses_and_names_are_reported_as_parsed() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    let zeros = format!("127.0.0.1:{}80", "0".repeat(1025));
    let label = |letter: &str| letter.repeat(63);
    let long_apex = format!("{}.{}.{}.test", label("a"), label("b"), label("c"));
    let long_sub = format!("{}.{}.{}", label("d"), label("e"), label("f"));
    let rows = [
        (
            "mapped",
            "[::ffff:10.1.2.3]:9",
            serde_json::json!({"ip": "10.1.2.3", "port": 9}),
        ),
        (
            "mappedscope",
            "[::ffff:10.0.0.30%3]:80",
            serde_json::json!({"ip": "10.0.0.30", "port": 80, "scope": 3}),
        ),
        (
            "plain6",
            "[fe80::1]:9",
            serde_json::json!({"ip": "fe80::1", "port": 9}),
        ),
        (
            "scoped",
            "[fe80::1%1]:9",
            serde_json::json!({"ip": "fe80::1", "port": 9, "scope": 1}),
        ),
        (
            "zero",
            "127.0.0.1:0",
            serde_json::json!({"ip": "127.0.0.1", "port": 0}),
        ),
        (
            "padded",
            zeros.as_str(),
            serde_json::json!({"ip": "127.0.0.1", "port": 80}),
        ),
    ];
    let mut body = body_routing(backend("g6-addr"));
    body.push_str(&domain(&long_apex, "none", Some(false)));
    body.push_str(&route(
        &long_apex,
        &long_sub,
        "127.0.0.1:9".parse().unwrap(),
    ));
    for (subdomain, backend, _) in &rows {
        body.push_str(&format!(
            "\n[[route]]\napex = \"example.com\"\nsubdomain = \"{subdomain}\"\nbackend = \"{backend}\"\n"
        ));
    }
    env.write_config(&body);
    let gw = env.start();
    wait_ready(&gw);
    let value = ask(&sock, None);
    let hosts = value["applied"]["hosts"].as_array().unwrap();
    for (subdomain, backend, tcp) in &rows {
        let fqdn = format!("{subdomain}.example.com");
        let row = hosts.iter().find(|row| row["fqdn"] == fqdn).unwrap();
        assert_eq!(row["tcp"], *tcp, "{subdomain}");
        assert_eq!(row["backend"], *backend, "as written, whole");
    }
    let long = format!("{long_sub}.{long_apex}");
    assert!(long.len() > 253);
    assert_eq!(backend_of(&value, &long), "127.0.0.1:9");
    proxied(&gw, "g6-addr");
    env.finish();
}

const ENDPOINTS: &str = include_str!("../fixtures/config-check/endpoints.toml");

/// The table of the fixture without its listener: `write_config` adds one.
fn endpoint_routes() -> String {
    let (listen, routes) = ENDPOINTS.split_once("\n\n").unwrap();
    assert_eq!(listen, "listen = \"127.0.0.1:0\"");
    routes.to_owned()
}

/// Only what D3 adds or keeps of a declaration.
fn declared(host: &serde_json::Value) -> serde_json::Value {
    let mut host = host.clone();
    host.as_object_mut().unwrap().remove("serving");
    host
}

/// `config check --json` and the socket name the same endpoint for each
/// declaration of the same files.
#[test]
fn tg1_the_check_prints_the_endpoint_the_running_gateway_reports() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    env.write_config(&endpoint_routes());
    let gw = env.start();
    wait_ready(&gw);
    let check = config_check(&gw.config).unwrap();
    assert_eq!(check["version"], 1);
    let checked = check["hosts"].as_array().unwrap();

    let tcp = |ip: &str, port: u16| serde_json::json!({"ip": ip, "port": port});
    let scoped = |ip: &str, port: u16| serde_json::json!({"ip": ip, "port": port, "scope": 3});
    for (subdomain, expected) in [
        ("plain", tcp("10.0.0.2", 3000)),
        ("mapped", tcp("10.0.0.2", 3000)),
        ("scope", scoped("fe80::1", 80)),
        ("scope-zero", tcp("fe80::1", 80)),
        ("mapped-scope", scoped("10.0.0.2", 3000)),
        ("mapped-scope-zero", tcp("10.0.0.2", 3000)),
        ("port-zero", tcp("10.0.0.2", 0)),
        ("scope-zero-port-zero", tcp("fe80::1", 0)),
        ("padded", tcp("10.0.0.2", 3000)),
        ("six", tcp("::102:304", 80)),
    ] {
        let fqdn = format!("{subdomain}.example.com");
        let row = checked.iter().find(|row| row["fqdn"] == fqdn).unwrap();
        assert_eq!(row["tcp"], expected, "{subdomain}");
        assert!(row.get("unix").is_none(), "{subdomain}");
    }
    let row = |name: &str| checked.iter().find(|row| row["fqdn"] == name).unwrap();
    let socket = row("socket.example.com");
    assert_eq!(socket["unix"], "/run/mjolnir-call/ingress.sock");
    assert!(socket.get("tcp").is_none());
    let alias = row("shop.example.com");
    assert!(alias.get("tcp").is_none() && alias.get("unix").is_none());

    let answer = ask(&sock, None);
    assert_eq!(answer["applied"]["digest"], check["digest"]);
    let live = answer["applied"]["hosts"].as_array().unwrap();
    assert_eq!(live.iter().map(declared).collect::<Vec<_>>(), *checked);
    assert_eq!(checked.len(), 12);
    env.finish();
}

/// The text of a check without the two keys G1 adds.
fn without_endpoints(mut text: String) -> (String, usize) {
    let mut removed = 0;
    for (start, end) in [(",\"tcp\":{", '}'), (",\"unix\":\"", '"')] {
        while let Some(at) = text.find(start) {
            let from = at + start.len();
            let to = from + text[from..].find(end).unwrap() + 1;
            text.replace_range(at..to, "");
            removed += 1;
        }
    }
    (text, removed)
}

/// `*.before-g1.json` is what the binary before G1 printed for these files.
#[test]
fn tg2_the_check_is_byte_equal_to_before_apart_from_the_endpoints() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/config-check");
    let env = Env::new();
    for (name, routes) in [
        ("one-route", 1),
        ("one-domain", 0),
        ("parked-alias", 0),
        ("endpoints", 11),
    ] {
        let config = fixtures.join(format!("{name}.toml"));
        let config = config.to_str().unwrap();
        let out = env.run(&["config", "check", "--json", "--config", config]);
        assert!(out.status.success(), "{name}");
        let before = std::fs::read_to_string(fixtures.join(format!("{name}.before-g1.json")));
        let (now, endpoints) = without_endpoints(String::from_utf8(out.stdout).unwrap());
        assert_eq!(now, before.unwrap(), "{name}");
        assert_eq!(endpoints, routes, "{name}");
    }
    env.finish();
}

#[test]
fn tg3_a_check_with_a_candidate_prints_the_endpoints_of_its_routes() {
    let env = Env::new();
    env.write_config(&domain("example.com", "none", Some(false)));
    let dropins = env.dir().join("gateway.d");
    std::fs::create_dir(&dropins).unwrap();
    let route = |backend: &str| {
        format!("[[route]]\napex = \"example.com\"\nsubdomain = \"app\"\nbackend = \"{backend}\"\n")
    };
    std::fs::write(dropins.join("apps.toml"), route("10.0.0.1:3000")).unwrap();
    let candidate = dropins.join("apps.toml.1.candidate");
    std::fs::write(&candidate, route("[::ffff:10.0.0.2]:3000")).unwrap();
    let config = env.config_path();
    let replace = format!("apps.toml={}", candidate.display());
    let out = env.run(&[
        "config",
        "check",
        "--json",
        "--config",
        config.to_str().unwrap(),
        "--replace",
        &replace,
    ]);
    assert!(out.status.success());
    let check: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        check["hosts"],
        serde_json::json!([{
            "fqdn": "app.example.com",
            "kind": "route",
            "source": "gateway.d/apps.toml",
            "backend": "[::ffff:10.0.0.2]:3000",
            "tcp": {"ip": "10.0.0.2", "port": 3000},
        }])
    );
    env.finish();
}

#[test]
fn g6_a_panicking_handler_ends_its_own_connection_only() {
    let dir = sock_dir();
    let (mut env, sock) = env_with_socket(&dir);
    hook(&mut env, "MJOLNIR_TEST_SERVING_PANIC", "1");
    env.write_config(&body_routing(backend("g6-panic")));
    let gw = env.start();
    wait_ready(&gw);
    assert!(
        raw(&sock, ASK).is_empty(),
        "the panicking request was answered"
    );
    gw.wait_log("serving test hook");
    let before = ask(&sock, None);
    gw.hup();
    assert!(eventually(WAIT, || generation(&ask(&sock, None)) == 1));
    assert_eq!(ask(&sock, None)["instance"], before["instance"]);
    proxied(&gw, "g6-panic");
    env.finish();
}

#[test]
fn g6_request_framing_and_errors_change_nothing() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g6-frame")));
    let gw = env.start();
    wait_ready(&gw);
    let before = ask(&sock, None);

    let padded = |length: usize| {
        let spaces = " ".repeat(length - ASK.len());
        let line = format!("{{\"v\":1,\"op\":\"serving\"{spaces}}}\n");
        assert_eq!(line.len(), length);
        line
    };
    let exact: serde_json::Value =
        serde_json::from_slice(&raw(&sock, padded(512).as_bytes())).unwrap();
    assert_eq!(exact, before);
    assert!(
        raw(&sock, padded(513).as_bytes()).is_empty(),
        "513 bytes were answered"
    );

    let host = |value: &str| format!("{{\"v\":1,\"op\":\"serving\",\"host\":{value}}}\n");
    let quoted = |length: usize| host(&format!("\"{}\"", "h".repeat(length)));
    for bad in [
        "{\"v\":1,\"op\":\"other\"}\n".to_owned(),
        "{\"v\":1,\"op\":\"serving\"\n".to_owned(),
        "not json\n".to_owned(),
        "[]\n".to_owned(),
        "{\"v\":1}\n".to_owned(),
        host("1"),
        quoted(254),
    ] {
        assert_eq!(error_of(&sock, &bad), "bad_request", "{bad}");
    }
    assert_eq!(
        error_of(&sock, "{\"v\":2,\"op\":\"serving\"}\n"),
        "unsupported_version"
    );
    let longest: serde_json::Value =
        serde_json::from_slice(&raw(&sock, quoted(253).as_bytes())).unwrap();
    assert_eq!(longest["host"]["class"], "reject");

    assert_eq!(ask(&sock, None), before);
    proxied(&gw, "g6-frame");
    env.finish();
}

#[test]
fn g6_two_hundred_connections_hold_at_most_four_places() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g6-cap")));
    let gw = env.start();
    wait_ready(&gw);
    let opened = Instant::now();
    let mut open: Vec<UnixStream> = (0..200)
        .map(|_| {
            // The backlog may be full for a moment.
            let stream = wait_for(WAIT, || UnixStream::connect(&sock).ok()).unwrap();
            stream.set_nonblocking(true).unwrap();
            stream
        })
        .collect();
    // A connection that has a place keeps it for a second. The others are
    // closed at once.
    while open.len() > 4 && opened.elapsed() < Duration::from_millis(900) {
        open.retain_mut(|stream| {
            matches!(stream.read(&mut [0u8; 1]), Err(err) if err.kind() == std::io::ErrorKind::WouldBlock)
        });
    }
    assert!(open.len() <= 4, "{} connections are held", open.len());
    assert!(!open.is_empty(), "no connection was given a place");
    proxied(&gw, "g6-cap");
    drop(open);
    assert!(
        eventually(WAIT, || !raw_or_refused(&sock).is_empty()),
        "the places are free again"
    );
    env.finish();
}

/// As `raw` with `ASK`, where the gateway may close before it has read.
fn raw_or_refused(sock: &Path) -> Vec<u8> {
    let mut stream = UnixStream::connect(sock).unwrap();
    match stream.write_all(ASK) {
        Ok(()) => until_closed(&mut stream),
        Err(_) => Vec::new(),
    }
}

/// A route whose backend is spelled with `zeros` leading zeroes in the port.
fn padded_route(subdomain: &str, zeros: usize) -> String {
    format!(
        "\n[[route]]\napex = \"example.com\"\nsubdomain = \"{subdomain}\"\nbackend = \"127.0.0.1:{}80\"\n",
        "0".repeat(zeros)
    )
}

#[test]
fn g6_hung_clients_are_dropped_in_time_while_a_reload_and_requests_go_on() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    // The answer is far more than a socket buffer holds. The reload is to a
    // small file, so that its own cost, which grows with the file and is a
    // second and more for this one in a debug build, hides no wait.
    let small = body_routing(backend("g6-hung-b"));
    let big = body_routing(backend("g6-hung-a")) + &padded_route("wide", 1_100_000);
    env.write_config(&big);
    let gw = env.start();
    wait_ready(&gw);
    let whole = raw(&sock, ASK).len();
    assert!(whole > 1_000_000);

    let begun = Instant::now();
    let mut idle = UnixStream::connect(&sock).unwrap();
    let idle = std::thread::spawn(move || {
        assert!(until_closed(&mut idle).is_empty());
        begun.elapsed()
    });
    let mut blocked = UnixStream::connect(&sock).unwrap();
    blocked.write_all(ASK).unwrap();
    let blocked = std::thread::spawn(move || {
        // Never reads. A write fails once the gateway has closed its end.
        while blocked.write_all(b" ").is_ok() {
            assert!(
                begun.elapsed() < WAIT,
                "a client that never reads is still held"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        (begun.elapsed(), until_closed(&mut blocked).len())
    });

    proxied(&gw, "g6-hung-a");
    env.write_config(&small);
    gw.hup();
    assert!(eventually(WAIT, || gw
        .log()
        .contains("route table swapped")));
    proxied(&gw, "g6-hung-b");
    let served = begun.elapsed();
    eprintln!("reloaded and answered {served:?} after the clients connected");

    let idle = idle.join().unwrap();
    let (blocked, got) = blocked.join().unwrap();
    assert!(
        served < idle && served < blocked,
        "the reload was not over while both hung: {served:?}, {idle:?}, {blocked:?}"
    );
    assert!(
        idle >= Duration::from_millis(900) && idle < Duration::from_millis(1500),
        "{idle:?}"
    );
    assert!(
        blocked >= Duration::from_millis(1900) && blocked < Duration::from_millis(2500),
        "{blocked:?}"
    );
    assert!(got < whole, "the answer was written to the end");
    assert_eq!(generation(&ask(&sock, None)), 1);
    env.finish();
}

#[test]
fn g6_a_handler_that_starts_late_gets_no_extra_time() {
    let dir = sock_dir();
    let (mut env, sock) = env_with_socket(&dir);
    hook(&mut env, "MJOLNIR_TEST_SERVING_HANDLER_DELAY_MS", "1300");
    env.write_config(&body_routing(backend("g6-late")));
    let gw = env.start();
    wait_ready(&gw);
    let late: Vec<_> = (0..4)
        .map(|_| {
            let sock = sock.clone();
            std::thread::spawn(move || raw(&sock, ASK))
        })
        .collect();
    gw.hup();
    gw.wait_log("route table swapped");
    proxied(&gw, "g6-late");
    for reply in late {
        assert!(
            reply.join().unwrap().is_empty(),
            "a request past its limit was answered"
        );
    }
    env.finish();
}

#[test]
fn g6_a_random_source_that_fails_gives_routes_and_no_socket() {
    let dir = sock_dir();
    let (mut env, sock) = env_with_socket(&dir);
    hook(&mut env, "MJOLNIR_TEST_SERVING_RANDOM_FAIL", "1");
    env.write_config(&body_routing(backend("g6-rand")));
    let gw = env.start();
    no_socket(&gw, "g6-rand");
    assert!(!sock.exists());
    env.finish();
}

/// The hook only replaces the descriptor. The error is the kernel's, from the
/// same `accept` that serves.
#[test]
fn g6_a_listener_that_fails_is_logged_once_and_cleaned_up_at_shutdown() {
    let dir = sock_dir();
    let (mut env, sock) = env_with_socket(&dir);
    hook(&mut env, "MJOLNIR_TEST_SERVING_LISTENER_FAIL", "1");
    env.write_config(&body_routing(backend("g6-listen-fail")));
    let mut gw = env.start();
    wait_ready(&gw);
    assert_eq!(generation(&ask(&sock, None)), 0);
    gw.wait_log("serving listener ended");
    assert!(gw.log().contains("Invalid argument"), "{}", gw.log());
    for attempt in 1..=2 {
        assert!(
            UnixStream::connect(&sock).is_err(),
            "something still listens"
        );
        gw.hup();
        assert!(eventually(WAIT, || {
            gw.log().matches("route table swapped").count() == attempt
        }));
        proxied(&gw, "g6-listen-fail");
    }
    assert_eq!(gw.log().matches("serving listener ended").count(), 1);

    // The name is still this process's, and so is the lock.
    let bound = entry(&sock);
    let mut other = Env::new();
    set_socket(&mut other, &sock);
    other.write_config(&body_routing(backend("g6-listen-other")));
    let second = other.start();
    no_socket(&second, "g6-listen-other");
    assert_eq!(entry(&sock), bound);
    other.finish();
    gw.signal("-TERM");
    assert!(gw.wait_exit().success(), "{}", gw.log());
    assert!(
        sock.symlink_metadata().is_err(),
        "the name outlived the process"
    );
    assert!(dir.join("serving.lock").is_file());
    env.finish();
}

/// The gateway starts one below the bound, so the first reload reaches it.
#[test]
fn g6_the_socket_closes_when_a_counter_reaches_its_bound() {
    let dir = sock_dir();
    let (mut env, sock) = env_with_socket(&dir);
    hook(&mut env, "MJOLNIR_TEST_SERVING_AT_BOUND", "1");
    env.write_config(&body_routing(backend("g6-bound-a")));
    let mut gw = env.start();
    wait_ready(&gw);
    let last = ask(&sock, None);
    assert_eq!(started(&last), i64::MAX - 1);
    assert_eq!(finished(&last), i64::MAX - 1);

    // Closed as soon as the count is raised, not at the end of that reload
    // or at the next one.
    env.write_config(&body_routing(backend("g6-bound-b")));
    env.gate().hold("reload:start");
    gw.hup();
    env.gate().wait_at("reload:start");
    assert!(eventually(Duration::from_secs(5), || UnixStream::connect(
        &sock
    )
    .is_err()));
    proxied(&gw, "g6-bound-a");
    env.gate().pass("reload:start");
    gw.wait_log("route table swapped");
    proxied(&gw, "g6-bound-b");

    env.write_config(&body_routing(backend("g6-bound-c")));
    gw.hup();
    assert!(eventually(WAIT, || gw
        .log()
        .matches("route table swapped")
        .count()
        == 2));
    proxied(&gw, "g6-bound-c");
    for _ in 0..5 {
        assert!(UnixStream::connect(&sock).is_err(), "the socket came back");
    }
    assert_eq!(gw.log().matches("the serving socket is closed").count(), 1);
    gw.signal("-TERM");
    assert!(gw.wait_exit().success(), "{}", gw.log());
    assert!(
        sock.symlink_metadata().is_err(),
        "the name outlived the process"
    );
    env.finish();
}

/// A listener that reads one request, writes `reply` and closes.
fn replying(path: &Path, reply: Vec<u8>) -> std::thread::JoinHandle<()> {
    let listener = UnixListener::bind(path).unwrap();
    std::thread::spawn(move || {
        let (mut conn, _) = listener.accept().unwrap();
        let mut request = vec![0u8; 512];
        let read = conn.read(&mut request).unwrap();
        assert_eq!(&request[..read], ASK_FROM_CLI);
        conn.write_all(&reply).unwrap();
    })
}

const ASK_FROM_CLI: &[u8] = b"{\"op\":\"serving\",\"v\":1}\n";

#[test]
fn g6_cli_prints_the_answer_or_one_error_line() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g6-cli")));
    let gw = env.start();
    wait_ready(&gw);
    let cli = |args: &[&str], sock: &Path| {
        let mut all = vec!["serving"];
        all.extend_from_slice(args);
        all.extend_from_slice(&["--socket", sock.to_str().unwrap()]);
        env.run(&all)
    };
    for host in [None, Some("app.example.com")] {
        let args: Vec<&str> = host.into_iter().collect();
        let out = cli(&args, &sock);
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(
            String::from_utf8(out.stderr).unwrap(),
            format!("{}\n", gw.pid())
        );
        assert_eq!(out.stdout.iter().filter(|byte| **byte == b'\n').count(), 1);
        assert_eq!(out.stdout.last(), Some(&b'\n'));
        let printed: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(printed, ask(&sock, host));
    }

    let failed = |what: &str, out: std::process::Output, reason: &str| {
        let err = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(1), "{what}: {err}");
        assert!(out.stdout.is_empty(), "{what} printed to stdout");
        assert_eq!(err.lines().count(), 1, "{what}: {err}");
        assert!(err.contains(reason), "{what}: {err}");
    };
    failed(
        "bad_request",
        cli(&[&"h".repeat(254)], &sock),
        "bad_request",
    );
    failed("no socket", cli(&[], &dir.join("none")), "No such file");
    let refusing = dir.join("refusing");
    stale_socket(&refusing);
    failed("refusing socket", cli(&[], &refusing), "refused");

    let whole = raw(&sock, ASK);
    let cut = whole[..whole.len() - 1].to_vec();
    let comma = whole.iter().position(|byte| *byte == b',').unwrap();
    let split = [&whole[..=comma], b"\n", &whole[comma + 1..]].concat();
    for (at, (what, reply, reason)) in [
        ("nothing", Vec::new(), "no answer"),
        (
            "a partial line",
            whole[..whole.len() / 2].to_vec(),
            "newline",
        ),
        ("a line without its newline", cut, "newline"),
        ("invalid JSON", b"{\"v\":1,\n".to_vec(), "JSON"),
        (
            "another object",
            b"{\"v\":1}\n".to_vec(),
            "not a version 1 answer",
        ),
        (
            "two lines",
            [whole.clone(), whole.clone()].concat(),
            "newline",
        ),
        ("a newline between two members", split, "newline"),
        (
            "a blank line after it",
            [&whole[..], b"\n"].concat(),
            "newline",
        ),
        (
            "bytes after its newline",
            [&whole[..], b" "].concat(),
            "newline",
        ),
        (
            "too_large",
            b"{\"v\":1,\"error\":\"too_large\"}\n".to_vec(),
            "too_large",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let path = dir.join(at.to_string());
        let peer = replying(&path, reply);
        failed(what, cli(&[], &path), reason);
        peer.join().unwrap();
    }
    // The stand-in itself is not what fails.
    let path = dir.join("good");
    let peer = replying(&path, whole.clone());
    assert_eq!(cli(&[], &path).stdout, whole);
    peer.join().unwrap();
    env.finish();
}

#[test]
fn g3_the_path_is_the_override_or_else_in_the_runtime_directory() {
    let runtime = sock_dir();
    let mut env = Env::new();
    hook(&mut env, "RUNTIME_DIRECTORY", runtime.to_str().unwrap());
    env.write_config(&body_routing(backend("g3-runtime")));
    let gw = env.start();
    wait_ready(&gw);
    assert_eq!(answered_by(&runtime.join("serving.sock")), gw.pid());
    assert!(runtime.join("serving.lock").is_file());
    proxied(&gw, "g3-runtime");
    env.finish();

    let runtime = sock_dir();
    let chosen = sock_dir();
    let (mut env, sock) = env_with_socket(&chosen);
    hook(&mut env, "RUNTIME_DIRECTORY", runtime.to_str().unwrap());
    env.write_config(&body_routing(backend("g3-override")));
    let gw = env.start();
    wait_ready(&gw);
    assert_eq!(answered_by(&sock), gw.pid());
    assert_eq!(runtime.read_dir().unwrap().count(), 0);
    proxied(&gw, "g3-override");
    env.finish();
}

#[test]
fn g7_no_socket_when_the_directory_is_wrong() {
    let env = Env::new();
    env.write_config(&body_routing(backend("g7-none")));
    let gw = env.start();
    no_socket(&gw, "g7-none");
    env.finish();

    for mode in [0o770, 0o702] {
        let dir = sock_dir();
        std::fs::set_permissions(&*dir, std::fs::Permissions::from_mode(mode)).unwrap();
        let (env, _sock) = env_with_socket(&dir);
        env.write_config(&body_routing(backend("g7-group")));
        let gw = env.start();
        no_socket(&gw, "g7-group");
        assert_eq!(dir.read_dir().unwrap().count(), 0);
        env.finish();
    }

    let dir = sock_dir();
    let beside = sock_dir();
    let link = beside.join("link");
    symlink(&*dir, &link).unwrap();
    let (env, _sock) = env_with_socket(&link);
    env.write_config(&body_routing(backend("g7-linkdir")));
    let gw = env.start();
    no_socket(&gw, "g7-linkdir");
    assert_eq!(dir.read_dir().unwrap().count(), 0);
    assert_eq!(std::fs::read_link(&link).unwrap(), *dir);
    env.finish();

    let missing = beside.join("missing");
    let (env, _sock) = env_with_socket(&missing);
    env.write_config(&body_routing(backend("g7-missdir")));
    let gw = env.start();
    no_socket(&gw, "g7-missdir");
    assert!(missing.symlink_metadata().is_err());
    env.finish();
}

#[test]
fn g7_a_stale_socket_is_replaced() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    stale_socket(&sock);
    std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o755)).unwrap();
    env.write_config(&body_routing(backend("g7-stale")));
    let gw = env.start();
    wait_ready(&gw);
    assert_eq!(answered_by(&sock), gw.pid());
    let mode = sock.symlink_metadata().unwrap().permissions().mode() & 0o777;
    if on_linux("macOS cannot set the mode of an unbound socket") {
        assert_eq!(mode, 0o600);
    }
    proxied(&gw, "g7-stale");
    env.finish();
}

#[test]
fn g7_a_live_listener_keeps_its_name() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    let listener = UnixListener::bind(&sock).unwrap();
    let bound = entry(&sock);
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            // The probe has gone by the time this writes.
            if conn.unwrap().write_all(b"not a gateway").is_err() {
                continue;
            }
        }
    });
    env.write_config(&body_routing(backend("g7-live")));
    let gw = env.start();
    no_socket(&gw, "g7-live");
    assert!(gw.log().contains("probing a socket already at the path"));
    let mut stream = UnixStream::connect(&sock).unwrap();
    assert_eq!(until_closed(&mut stream), b"not a gateway");
    assert_eq!(entry(&sock), bound);
    env.finish();
}

#[test]
fn g7_two_copies_on_one_stale_socket() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    stale_socket(&sock);
    let stale = entry(&sock);
    env.gate().hold("serving:unlink");
    env.write_config(&body_routing(backend("g7-first")));
    let gw = env.start();
    env.gate().wait_at("serving:unlink");

    let mut other = Env::new();
    set_socket(&mut other, &sock);
    other.write_config(&body_routing(backend("g7-second")));
    let second = other.start();
    no_socket(&second, "g7-second");
    let log = second.log();
    for touch in [
        "examined the socket path",
        "probing a socket",
        "removed a stale socket",
    ] {
        assert!(!log.contains(touch), "without the lock: {touch}\n{log}");
        assert_eq!(gw.log().contains(touch), touch != "removed a stale socket");
    }
    assert_eq!(entry(&sock), stale);

    env.gate().pass("serving:unlink");
    wait_ready(&gw);
    assert_eq!(answered_by(&sock), gw.pid());
    let answer = ask(&sock, None);
    assert_eq!(answer["applied"]["digest"], check_digest(&gw.config));
    // The second copy ends, and takes nothing with it.
    let mut second = second;
    second.signal("-TERM");
    assert!(second.wait_exit().success());
    assert_eq!(ask(&sock, None)["instance"], answer["instance"]);
    proxied(&gw, "g7-first");
    other.finish();
    env.finish();
}

#[test]
fn g7_shutdown_removes_its_own_socket_and_the_next_copy_binds() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g7-shut")));
    let mut gw = env.start();
    wait_ready(&gw);
    proxied(&gw, "g7-shut");
    let bound = entry(&sock);
    env.gate().hold("serving:shutdown");
    gw.signal("-TERM");
    env.gate().wait_at("serving:shutdown");

    let mut early_env = Env::new();
    set_socket(&mut early_env, &sock);
    early_env.write_config(&body_routing(backend("g7-early")));
    let early = early_env.start();
    no_socket(&early, "g7-early");
    assert_eq!(entry(&sock), bound, "the second copy touched the name");

    env.gate().pass("serving:shutdown");
    assert!(gw.wait_exit().success(), "{}", gw.log());
    assert!(
        sock.symlink_metadata().is_err(),
        "the gateway left its own socket"
    );
    assert!(dir.join("serving.lock").is_file());

    let mut third_env = Env::new();
    set_socket(&mut third_env, &sock);
    third_env.write_config(&body_routing(backend("g7-third")));
    let third = third_env.start();
    wait_ready(&third);
    assert_eq!(answered_by(&sock), third.pid());
    proxied(&third, "g7-third");
    early_env.finish();
    third_env.finish();
    env.finish();
}

#[test]
fn g7_shutdown_leaves_an_entry_that_is_not_its_own() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g7-replaced")));
    let mut gw = env.start();
    wait_ready(&gw);
    // Made beside the old entry and renamed over it, so that the inode
    // number cannot be the old one again.
    let replacement = dir.join("replacement");
    let _listener = UnixListener::bind(&replacement).unwrap();
    let placed = entry(&replacement);
    assert_ne!(placed, entry(&sock));
    std::fs::rename(&replacement, &sock).unwrap();
    proxied(&gw, "g7-replaced");
    gw.signal("-TERM");
    assert!(gw.wait_exit().success(), "{}", gw.log());
    assert_eq!(entry(&sock), placed);
    assert!(UnixStream::connect(&sock).is_ok());
    assert!(dir.join("serving.lock").is_file());
    env.finish();
}

#[test]
fn g7_a_shutdown_during_the_bring_up_touches_nothing() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    stale_socket(&sock);
    let stale = entry(&sock);
    env.gate().hold("serving:unlink");
    env.write_config(&body_routing(backend("g7-halt")));
    let mut gw = env.start();
    env.gate().wait_at("serving:unlink");
    proxied(&gw, "g7-halt");
    gw.signal("-TERM");
    // Said after the close, when the held bring-up has been waited for.
    gw.wait_log("the serving task did not end in time");
    env.gate().pass("serving:unlink");
    assert!(gw.wait_exit().success(), "{}", gw.log());
    assert_eq!(entry(&sock), stale);
    env.finish();
}

/// The shutdown gives up on a bring-up whose `bind` has succeeded and is not
/// recorded yet. The bring-up comes last, so it removes the name.
#[test]
fn g7_a_bind_that_a_shutdown_did_not_wait_for_is_undone() {
    let dir = sock_dir();
    let (mut env, sock) = env_with_socket(&dir);
    // Without it the runtime is gone before the bring-up goes on, and the
    // listener fails for that reason.
    hook(&mut env, "MJOLNIR_TEST_SERVING_OUTLAST_BRING_UP", "1");
    env.gate().hold("serving:bound");
    env.write_config(&body_routing(backend("g7-bound")));
    let mut gw = env.start();
    env.gate().wait_at("serving:bound");
    proxied(&gw, "g7-bound");
    let bound = entry(&sock);
    gw.signal("-TERM");
    gw.wait_log("the serving task did not end in time");
    gw.wait_log("no socket name is recorded");
    assert_eq!(entry(&sock), bound);

    // The lock is still held, so no other copy is at the path meanwhile.
    let mut other = Env::new();
    set_socket(&mut other, &sock);
    other.write_config(&body_routing(backend("g7-bound-other")));
    let second = other.start();
    no_socket(&second, "g7-bound-other");
    assert_eq!(entry(&sock), bound);

    env.gate().pass("serving:bound");
    assert!(gw.wait_exit().success(), "{}", gw.log());
    assert!(
        sock.symlink_metadata().is_err(),
        "the gateway left its own socket"
    );
    let log = gw.log();
    assert!(log.contains("reason=\"shutting down\""), "{log}");
    assert!(dir.join("serving.lock").is_file());
    other.finish();
    env.finish();
}

fn fifo(path: &Path) {
    let path = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
}

/// An entry of the wrong kind, at the socket's path or the lock's: the entry,
/// and what a link points to, stay as they were.
#[test]
fn g7_entries_that_are_not_ours_are_left_alone() {
    for name in ["s.sock", "serving.lock"] {
        for kind in [
            "link to a file",
            "link to nothing",
            "file",
            "directory",
            "fifo",
        ] {
            // A regular file is what the lock is.
            if (name, kind) == ("serving.lock", "file") {
                continue;
            }
            let dir = sock_dir();
            let elsewhere = sock_dir();
            let target = elsewhere.join("target");
            let path = dir.join(name);
            match kind {
                "link to a file" => {
                    std::fs::write(&target, b"outside").unwrap();
                    symlink(&target, &path).unwrap();
                }
                "link to nothing" => symlink(&target, &path).unwrap(),
                "file" => std::fs::write(&path, b"file").unwrap(),
                "directory" => std::fs::create_dir(&path).unwrap(),
                _ => fifo(&path),
            }
            let before = entry(&path);
            let (env, sock) = env_with_socket(&dir);
            env.write_config(&body_routing(backend("g7-foreign")));
            let gw = env.start();
            no_socket(&gw, "g7-foreign");
            assert_eq!(entry(&path), before, "{name}: {kind}");
            let file_type = path.symlink_metadata().unwrap().file_type();
            match kind {
                "link to a file" => {
                    assert_eq!(std::fs::read_link(&path).unwrap(), target);
                    assert_eq!(std::fs::read(&target).unwrap(), b"outside");
                }
                "link to nothing" => {
                    assert_eq!(std::fs::read_link(&path).unwrap(), target);
                    assert_eq!(elsewhere.read_dir().unwrap().count(), 0);
                }
                "file" => assert_eq!(std::fs::read(&path).unwrap(), b"file"),
                "directory" => assert_eq!(path.read_dir().unwrap().count(), 0),
                _ => assert!(file_type.is_fifo()),
            }
            if name == "serving.lock" {
                assert!(sock.symlink_metadata().is_err(), "{kind}");
            }
            env.finish();
        }
    }
}

#[test]
fn g7_the_lock_is_free_after_sigkill() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g7-kill")));
    let mut gw = env.start();
    wait_ready(&gw);
    let lock = std::fs::File::open(dir.join("serving.lock")).unwrap();
    let take = || unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    assert_eq!(take(), -1, "the gateway was not holding serving.lock");
    gw.kill();
    assert_eq!(take(), 0, "serving.lock stayed held after SIGKILL");
    drop(lock);
    // The name it left is stale, and the next copy replaces it.
    assert!(sock.symlink_metadata().is_ok());
    let gw = env.start();
    wait_ready(&gw);
    assert_eq!(answered_by(&sock), gw.pid());
    proxied(&gw, "g7-kill");
    env.finish();
}

// ── Linux ────────────────────────────────────────────────────────────────────

fn on_linux(reason: &str) -> bool {
    if cfg!(target_os = "linux") {
        return true;
    }
    eprintln!("skipped: {reason}");
    false
}

/// `false` prints the reason. With `MJOLNIR_TEST_REQUIRE_LINUX_FIXTURES=1`
/// a Linux run that lacks the prerequisite fails instead.
fn fixture(present: bool, reason: &str) -> bool {
    if present {
        return true;
    }
    let required = std::env::var("MJOLNIR_TEST_REQUIRE_LINUX_FIXTURES").as_deref() == Ok("1");
    assert!(
        !(required && cfg!(target_os = "linux")),
        "missing fixture: {reason}"
    );
    eprintln!("skipped: {reason}");
    false
}

/// The ids of `nobody`, on Linux as root.
pub(super) fn root_and_nobody() -> Option<(u32, u32)> {
    if !on_linux("needs Linux") {
        return None;
    }
    let root = unsafe { libc::geteuid() } == 0;
    if !fixture(root, "needs root") {
        return None;
    }
    let entry = unsafe { libc::getpwnam(c"nobody".as_ptr()) };
    if !fixture(!entry.is_null(), "needs the user nobody") {
        return None;
    }
    let (uid, gid) = unsafe { ((*entry).pw_uid, (*entry).pw_gid) };
    fixture(uid != 0, "needs a user nobody that is not root").then_some((uid, gid))
}

/// Nothing runs as this user, and it is not `nobody`.
pub(super) const THIRD: u32 = 64_321;

#[test]
fn linux_the_name_has_its_mode_from_the_moment_it_exists() {
    if !on_linux("the mode is set on the unbound socket on Linux only") {
        return;
    }
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    env.gate().hold("serving:bound");
    env.write_config(&body_routing(backend("mode-0600")));
    let gw = env.start();
    env.gate().wait_at("serving:bound");
    let mode = || sock.symlink_metadata().unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode(), 0o600, "bound, and nothing after bind has run");
    // Another mode is noticed, and the gateway takes its own socket back.
    std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o666)).unwrap();
    env.gate().pass("serving:bound");
    no_socket(&gw, "mode-0600");
    assert!(sock.symlink_metadata().is_err());
    drop(gw);
    let gw = env.start();
    wait_ready(&gw);
    assert_eq!(mode(), 0o600);
    env.finish();
}

/// The inodes of listening sockets named `path` in `/proc/<pid>/net/unix`.
fn listening_inodes(table: &str, path: &str) -> Vec<String> {
    const ACCEPTING: u32 = 0x10000;
    table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let flags = u32::from_str_radix(fields.get(3)?, 16).ok()?;
            let named = fields.get(7) == Some(&path);
            (named && flags & ACCEPTING != 0).then(|| fields[6].to_owned())
        })
        .collect()
}

/// Whether the octal `flags:` line of an fdinfo has O_CLOEXEC.
fn close_on_exec(fdinfo: &str) -> bool {
    let flags = fdinfo
        .lines()
        .find_map(|line| line.strip_prefix("flags:"))
        .unwrap_or_else(|| panic!("no flags in {fdinfo:?}"));
    let flags = u32::from_str_radix(flags.trim(), 8).unwrap();
    // The value on x86_64 and aarch64 Linux, so that this can be tested
    // where the constant is another one.
    const LINUX_CLOEXEC: u32 = 0o2000000;
    #[cfg(target_os = "linux")]
    assert_eq!(LINUX_CLOEXEC, libc::O_CLOEXEC as u32);
    flags & LINUX_CLOEXEC != 0
}

#[test]
fn g8_the_proc_readers_tell_the_flags_apart() {
    assert!(close_on_exec("pos:\t0\nflags:\t02000002\nmnt_id:\t15\n"));
    // The lock of a gateway as Linux printed it, and the same without the flag.
    assert!(close_on_exec("pos:\t0\nflags:\t02500002\nmnt_id:\t15\n"));
    assert!(!close_on_exec("pos:\t0\nflags:\t0500002\nmnt_id:\t15\n"));
    // Read and write without the flag. The low bits are the access mode.
    assert!(!close_on_exec("pos:\t0\nflags:\t02\nmnt_id:\t15\n"));
    assert!(!close_on_exec("pos:\t0\nflags:\t0100001\nmnt_id:\t15\n"));
    let table = "Num       RefCount Protocol Flags    Type St Inode Path\n\
        0000000000000000: 00000002 00000000 00010000 0001 01 101 /run/g/serving.sock\n\
        0000000000000000: 00000003 00000000 00000000 0001 03 102 /run/g/serving.sock\n\
        0000000000000000: 00000002 00000000 00010000 0001 01 103 /run/other.sock\n\
        0000000000000000: 00000003 00000000 00000000 0001 03 104\n";
    assert_eq!(listening_inodes(table, "/run/g/serving.sock"), ["101"]);
}

/// In process `pid` the listener at `sock` and the lock beside it are each
/// held by one descriptor, and both are close-on-exec (U2).
fn assert_close_on_exec(pid: u32, sock: &Path, lock: &Path) {
    let table = std::fs::read_to_string(format!("/proc/{pid}/net/unix")).unwrap();
    let inodes = listening_inodes(&table, sock.to_str().unwrap());
    assert_eq!(inodes.len(), 1, "one listener at {sock:?}: {inodes:?}");
    for (what, link) in [
        ("listener", PathBuf::from(format!("socket:[{}]", inodes[0]))),
        ("lock", lock.canonicalize().unwrap()),
    ] {
        let held: Vec<_> = std::fs::read_dir(format!("/proc/{pid}/fd"))
            .unwrap()
            .map(|entry| entry.unwrap())
            // A descriptor of a passing connection may be gone again.
            .filter(|entry| std::fs::read_link(entry.path()).is_ok_and(|to| to == link))
            .map(|entry| entry.file_name().into_string().unwrap())
            .collect();
        assert_eq!(held.len(), 1, "the {what} of {pid}: descriptors {held:?}");
        let info = std::fs::read_to_string(format!("/proc/{pid}/fdinfo/{}", held[0])).unwrap();
        assert!(
            close_on_exec(&info),
            "the {what} is not close-on-exec: {info}"
        );
    }
}

/// U2, a regression check: it reads the flags of the running process.
#[test]
fn linux_the_running_gateway_holds_both_descriptors_close_on_exec() {
    if !on_linux("needs /proc") {
        return;
    }
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("cloexec")));
    let gw = env.start();
    wait_ready(&gw);
    assert_eq!(answered_by(&sock), gw.pid());
    assert_close_on_exec(gw.pid(), &sock, &dir.join("serving.lock"));
    proxied(&gw, "cloexec");
    env.finish();
}

#[test]
fn g6_forty_signals_keep_each_answer_one_configuration() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    let app = backend("g6-forty");
    let mut known = std::collections::HashMap::<String, String>::new();
    let mut write_n = |n: u16| {
        let body = format!(
            "{}{}\n[[route]]\napex = \"example.com\"\nsubdomain = \"n\"\nbackend = \"127.0.0.1:{n}\"\n",
            domain("example.com", "none", Some(false)),
            route("example.com", "app", app)
        );
        let path = env.config_path();
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, env.config_text(&body)).unwrap();
        std::fs::rename(&tmp, &path).unwrap();
        let loaded = mjolnir_gateway::config::load_existing(&path).unwrap();
        known.insert(loaded.config.digest, format!("127.0.0.1:{n}"));
    };
    write_n(1);
    let gw = env.start();
    wait_ready(&gw);
    let stop = Arc::new(AtomicBool::new(false));
    let samples = Arc::new(Mutex::new(Vec::<serde_json::Value>::new()));
    let sampler = {
        let stop = stop.clone();
        let samples = samples.clone();
        let sock = sock.clone();
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let buf = raw(&sock, ASK);
                // Late under load: dropped, not answered.
                if !buf.is_empty() {
                    samples
                        .lock()
                        .unwrap()
                        .push(serde_json::from_slice(&buf).unwrap());
                }
            }
        })
    };
    for n in 2..=41 {
        write_n(n);
        gw.hup();
    }
    std::thread::sleep(Duration::from_millis(300));
    stop.store(true, Ordering::Relaxed);
    sampler.join().unwrap();
    assert!(eventually(WAIT, || {
        let value = ask(&sock, None);
        finished(&value) == started(&value)
            && known.get(value["applied"]["digest"].as_str().unwrap())
                == Some(&"127.0.0.1:41".to_owned())
    }));
    let samples = samples.lock().unwrap();
    assert!(
        samples.len() >= 10,
        "the sampler took {} answers",
        samples.len()
    );
    let mut prev_started = 0i64;
    let mut prev_finished = 0i64;
    let mut prev_generation = 0i64;
    for value in samples.iter() {
        let s = started(value);
        let f = finished(value);
        let g = generation(value);
        assert!(s == f || s == f + 1, "started {s} finished {f}");
        assert!(s >= prev_started && f >= prev_finished && g >= prev_generation);
        let rejected_null = value["reload"]["rejected"].is_null();
        assert_eq!(rejected_null, g == f, "{value}");
        let digest = value["applied"]["digest"].as_str().unwrap();
        let backend = known
            .get(digest)
            .unwrap_or_else(|| panic!("digest {digest} is not a file this test wrote"));
        assert_eq!(backend_of(value, "n.example.com"), *backend);
        prev_started = s;
        prev_finished = f;
        prev_generation = g;
    }
    let final_answer = ask(&sock, None);
    assert_eq!(backend_of(&final_answer, "n.example.com"), "127.0.0.1:41");
    assert_eq!(
        http_get(gw.plain, "app.example.com"),
        Some((200, "g6-forty".into()))
    );
    env.finish();
}

/// A file name that is one byte a character on disk and six in JSON. Every
/// declaration of that file carries it as its source.
fn wide_name() -> String {
    format!("{}.toml", "\u{1}".repeat(240))
}

/// `count` declarations of `many.example.com` in a drop-in of that name. The
/// text is small, what the answer says about it is not.
fn write_wide(dropins: &Path, count: usize) {
    std::fs::create_dir_all(dropins).unwrap();
    let one = "[[route]]\napex=\"example.com\"\nsubdomain=\"many\"\nbackend=\"127.0.0.1:9\"\n";
    std::fs::write(dropins.join(wide_name()), one.repeat(count)).unwrap();
}

/// The length of the answer line D1 describes for `app` in the base file,
/// `wide` declarations of `write_wide` and one `padded_route`. The line is
/// written out here.
fn length_by_hand(app: SocketAddr, wide: usize, zeros: usize, host: Option<&str>) -> usize {
    let row = |name: &str, source: &str, backend: &str, serving: bool, port: u16| {
        format!(
            r#"{{"fqdn":"{name}.example.com","kind":"route","source":"{source}","backend":"{backend}","serving":{serving},"tcp":{{"ip":"127.0.0.1","port":{port}}}}}"#
        )
    };
    let source = format!("gateway.d/{}.toml", "\\u0001".repeat(240));
    let mut rows = vec![row(
        "app",
        "gateway.toml",
        &app.to_string(),
        true,
        app.port(),
    )];
    for at in 0..wide {
        rows.push(row("many", &source, "127.0.0.1:9", at == 0, 9));
    }
    let padded = format!("127.0.0.1:{}80", "0".repeat(zeros));
    rows.push(row("pad", "gateway.d/pad.toml", &padded, true, 80));
    let host = host.map_or(String::new(), |name| {
        format!(r#","host":{{"name":"{name}","class":"reject","apex":null,"serving":null}}"#)
    });
    let line = [
        r#"{"v":1,"instance":"0123456789abcdef0123456789abcdef","#,
        r#""reload":{"started":0,"finished":0,"rejected":null},"applied":{"generation":0,"digest":""#,
        &"0".repeat(64),
        r#"","apexes":[{"suffix":"example.com","fallthrough":"none"}],"hosts":["#,
        &rows.join(","),
        "]}",
        &host,
        "}\n",
    ]
    .concat();
    line.len()
}

/// Lines counted here, not by the builder, at 8 MiB and one byte to either
/// side, with and without `host`.
#[test]
fn g6_a_live_configuration_past_eight_mib_is_too_large_and_still_proxies() {
    const EIGHT_MIB: usize = 8_388_608;
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    let app = backend("g6-huge");
    let name = "h".repeat(253);
    env.write_config(&body_routing(app));
    let dropins = env.dir().join("gateway.d");
    let row = length_by_hand(app, 3, 0, None) - length_by_hand(app, 2, 0, None);
    let wide = EIGHT_MIB / row - 2;
    write_wide(&dropins, wide);
    let around = length_by_hand(app, wide, 0, None);
    // The configuration whose line without a host has this length.
    let write = |length: usize| {
        let zeros = length - around;
        assert_eq!(length_by_hand(app, wide, zeros, None), length);
        std::fs::write(dropins.join("pad.toml"), padded_route("pad", zeros)).unwrap();
    };
    let request = |host: Option<&str>| match host {
        None => raw(&sock, ASK),
        Some(host) => {
            let line = format!("{{\"v\":1,\"op\":\"serving\",\"host\":\"{host}\"}}\n");
            raw(&sock, line.as_bytes())
        }
    };
    let too_large = b"{\"v\":1,\"error\":\"too_large\"}\n";

    write(EIGHT_MIB);
    let gw = env.start();
    wait_ready(&gw);
    // Length of the line without the host, then what each request gets.
    let member = length_by_hand(app, 0, 0, Some(&name)) - length_by_hand(app, 0, 0, None);
    let cases = [
        (EIGHT_MIB, true, false),
        (EIGHT_MIB + 1, false, false),
        (EIGHT_MIB - member, true, true),
        (EIGHT_MIB - member + 1, true, false),
        (EIGHT_MIB - 1, true, false),
    ];
    for (at, (length, plain, named)) in cases.into_iter().enumerate() {
        if at > 0 {
            write(length);
            gw.hup();
            assert!(eventually(Duration::from_secs(120), || {
                gw.log().matches("route table swapped").count() == at
            }));
        }
        let declared = config_check(&gw.config).unwrap();
        for (host, fits, whole) in [
            (None, plain, length),
            (Some(name.as_str()), named, length + member),
        ] {
            let got = request(host);
            if !fits {
                assert_eq!(got, too_large, "a line of {whole} bytes");
                continue;
            }
            assert_eq!(got.len(), whole);
            let answer: serde_json::Value = serde_json::from_slice(&got).unwrap();
            assert_eq!(generation(&answer), at as i64);
            let rows = answer["applied"]["hosts"].as_array().unwrap();
            assert_eq!(rows.len(), wide + 2);
            for (row, declared) in rows.iter().zip(declared["hosts"].as_array().unwrap()) {
                for key in ["fqdn", "kind", "source", "backend"] {
                    assert!(row[key] == declared[key], "{key} differs from the check");
                }
            }
        }
        proxied(&gw, "g6-huge");
    }
    env.finish();
}

fn sockaddr(path: &Path) -> (libc::sockaddr_un, libc::socklen_t) {
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    let bytes = path.to_str().unwrap().as_bytes();
    assert!(bytes.len() < addr.sun_path.len());
    for (slot, byte) in addr.sun_path.iter_mut().zip(bytes) {
        *slot = *byte as libc::c_char;
    }
    let length = std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t;
    (addr, length)
}

#[test]
fn linux_a_full_backlog_is_waited_for_while_requests_are_answered() {
    if !on_linux("macOS refuses a connect to a full backlog, Linux makes it wait") {
        return;
    }
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    let listener = UnixListener::bind(&sock).unwrap();
    assert_eq!(unsafe { libc::listen(listener.as_raw_fd(), 1) }, 0);
    let (addr, length) = sockaddr(&sock);
    let connect_now = || {
        let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
        assert!(fd >= 0);
        let fd = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) };
        let set = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) };
        assert_eq!(set, 0);
        let to = &addr as *const _ as *const libc::sockaddr;
        match unsafe { libc::connect(fd.as_raw_fd(), to, length) } {
            0 => Ok(fd),
            _ => Err(std::io::Error::last_os_error().raw_os_error()),
        }
    };
    let mut held = Vec::new();
    let full = loop {
        assert!(held.len() < 64, "the backlog never filled");
        match connect_now() {
            Ok(fd) => held.push(fd),
            Err(code) => break code,
        }
    };
    assert_eq!(full, Some(libc::EAGAIN));

    let before = entry(&sock);
    env.gate().hold("serving:probe");
    env.write_config(&body_routing(backend("g7-backlog")));
    let gw = env.start();
    env.gate().wait_at("serving:probe");
    proxied(&gw, "g7-backlog");
    let probing = Instant::now();
    env.gate().pass("serving:probe");
    // Its limit is 250 ms. A connect that does not wait ends at once, and one
    // that only the limit of the whole bring-up ends takes five seconds.
    let mut answered = 0;
    let waited = loop {
        let ended = gw.log().contains(NO_SOCKET);
        let elapsed = probing.elapsed();
        if ended {
            break elapsed;
        }
        assert!(elapsed < Duration::from_secs(1), "the probe has no limit");
        proxied(&gw, "g7-backlog");
        answered += 1;
    };
    assert!(waited >= Duration::from_millis(200), "it did not wait");
    assert!(answered > 0, "nothing was answered during the probe");
    no_socket(&gw, "g7-backlog");
    assert_eq!(entry(&sock), before);
    assert_eq!(
        connect_now().unwrap_err(),
        Some(libc::EAGAIN),
        "the listener is as it was"
    );
    env.finish();
}

/// What a client running as `uid` and `gid` gets for a request: `c` the
/// connect was refused by a permission, `d` data, `0` an end after the
/// request was read, `u` an end with the request unread.
///
/// The last two differ on Linux: a unix socket closed with bytes it has not
/// read gives its peer a reset, or fails the write if it closed before that.
/// The child uses only libc after `fork`: this process has other threads.
pub(super) fn ask_as(path: &Path, uid: u32, gid: u32) -> char {
    ask_line_as(path, uid, gid, ASK)
}

pub(super) fn ask_line_as(path: &Path, uid: u32, gid: u32, line: &[u8]) -> char {
    let (addr, length) = sockaddr(path);
    let mut pipe = [0i32; 2];
    assert_eq!(unsafe { libc::pipe(pipe.as_mut_ptr()) }, 0);
    let pid = unsafe { libc::fork() };
    assert!(pid >= 0);
    if pid == 0 {
        unsafe {
            let errno = || std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
            let status = if libc::setgroups(0, std::ptr::null()) != 0
                || libc::setgid(gid) != 0
                || libc::setuid(uid) != 0
            {
                b's'
            } else {
                let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0);
                let to = &addr as *const _ as *const libc::sockaddr;
                let mut got = [0u8; 4];
                if libc::connect(fd, to, length) != 0 {
                    if errno() == libc::EACCES {
                        b'c'
                    } else {
                        b'e'
                    }
                } else if libc::write(fd, line.as_ptr().cast(), line.len()) < 0 {
                    if errno() == libc::EPIPE {
                        b'u'
                    } else {
                        b'e'
                    }
                } else {
                    match libc::read(fd, got.as_mut_ptr().cast(), got.len()) {
                        0 => b'0',
                        read if read > 0 => b'd',
                        _ if errno() == libc::ECONNRESET => b'u',
                        _ => b'e',
                    }
                }
            };
            let sent = libc::write(pipe[1], (&status as *const u8).cast(), 1);
            libc::_exit(if sent == 1 { 0 } else { 1 });
        }
    }
    let mut status = [0u8; 1];
    let mut ended = 0;
    unsafe {
        assert_eq!(libc::close(pipe[1]), 0);
        assert_eq!(libc::read(pipe[0], status.as_mut_ptr().cast(), 1), 1);
        assert_eq!(libc::close(pipe[0]), 0);
        assert_eq!(libc::waitpid(pid, &mut ended, 0), pid);
    }
    assert_eq!(ended, 0);
    status[0] as char
}

/// The gateway runs as `nobody`, so root, its own user and a third user are
/// three different peers.
#[test]
fn linux_a_third_user_is_closed_with_nothing_read_or_written() {
    let Some((uid, gid)) = root_and_nobody() else {
        return;
    };
    let dir = sock_dir();
    let (mut env, sock) = env_with_socket(&dir);
    hook(&mut env, "MJOLNIR_TEST_SERVING_LOG_READS", "1");
    env.run_as = Some((uid, gid));
    give_to(&dir, uid, gid);
    env.write_config(&body_routing(backend("g6-peer")));
    let gw = env.start();
    wait_ready(&gw);
    assert_eq!(sock.symlink_metadata().unwrap().uid(), uid);
    let before = ask(&sock, None);

    // A member of the gateway's group enters the 0750 directory, and the
    // mode of the socket keeps it out.
    let mode = |path: &Path, mode| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    mode(&dir, 0o750);
    assert_eq!(
        sock.symlink_metadata().unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(ask_as(&sock, THIRD, gid), 'c');
    // It was the socket's mode and not the directory's: with the socket open
    // the same user connects, and the peer rule closes it.
    mode(&sock, 0o666);
    // Said before every read of a request. A reset alone shows that something
    // was left unread, not that nothing was read.
    let reads = || gw.log().matches("reading a request").count();
    let unread = reads();
    assert!(unread > 0, "the gateway does not say when it reads");
    assert_eq!(ask_as(&sock, THIRD, gid), 'u');

    mode(&dir, 0o755);
    assert_eq!(
        ask_as(&sock, THIRD, THIRD),
        'u',
        "a third user was read or answered"
    );
    assert_eq!(reads(), unread, "a third user's request was read from");
    assert_eq!(ask_as(&sock, uid, gid), 'd', "the gateway's own user");
    let own = reads();
    assert!(own > unread);
    assert_eq!(ask_as(&sock, 0, 0), 'd', "root");
    assert!(reads() > own);
    assert_eq!(ask(&sock, None), before);
    proxied(&gw, "g6-peer");
    env.finish();
}

#[test]
fn linux_what_another_user_owns_is_not_touched() {
    let Some((uid, gid)) = root_and_nobody() else {
        return;
    };
    // A stale socket of another user.
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    stale_socket(&sock);
    give_to(&sock, uid, gid);
    let before = entry(&sock);
    env.write_config(&body_routing(backend("g7-otheruid")));
    let gw = env.start();
    no_socket(&gw, "g7-otheruid");
    assert_eq!(entry(&sock), before);
    assert_eq!(sock.symlink_metadata().unwrap().uid(), uid);
    env.finish();

    // A directory of another user.
    let dir = sock_dir();
    give_to(&dir, uid, gid);
    let (env, _sock) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g7-dirowner")));
    let gw = env.start();
    no_socket(&gw, "g7-dirowner");
    assert_eq!(dir.read_dir().unwrap().count(), 0);
    env.finish();
}

fn systemctl(args: &[&str]) -> String {
    let out = std::process::Command::new("systemctl")
        .args(args)
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "systemctl {args:?}: {err}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// A unit installed for one test under `/run/systemd/system`.
struct Unit(String);

impl Unit {
    fn file(&self) -> PathBuf {
        PathBuf::from(format!("/run/systemd/system/{}.service", self.0))
    }
}

impl Drop for Unit {
    fn drop(&mut self) {
        // Every step is tried, and one that fails is shown.
        let stopped = std::process::Command::new("systemctl")
            .args(["stop", &self.0])
            .status();
        let removed = std::fs::remove_file(self.file());
        let state = std::fs::remove_dir_all(format!("/var/lib/{}", self.0));
        let reloaded = std::process::Command::new("systemctl")
            .arg("daemon-reload")
            .status();
        eprintln!("unit removed: {stopped:?} {removed:?} {state:?} {reloaded:?}");
    }
}

/// U1 and U2 under systemd, a regression check and not a proof. The unit is
/// the repository's file with the names, the user and the environment of this
/// test. `tests/serving-cgroup.sh` drives three reloads, a stored certificate
/// and twenty requests, and samples the control group all the while.
#[test]
fn linux_the_unit_holds_one_process_through_reloads_a_certificate_and_requests() {
    let Some((uid, gid)) = root_and_nobody() else {
        return;
    };
    if !fixture(Path::new("/run/systemd/system").is_dir(), "needs systemd") {
        return;
    }
    // Not under /tmp: the unit has PrivateTmp.
    let mut env = Env::new_in(Path::new("/var/lib"));
    env.world.allow_orders("a.example.com", 1);
    env.world.hold(Stage::Finalize, "a.example.com");
    env.write_config(&format!(
        "{}{}",
        body_routing(backend("g8-unit")),
        env.acme("domains = [\"a.example.com\"]\n")
    ));
    // The stand-in CA holds the order until the script asks for it, after a
    // first reload. The gateway has to wait as long.
    env.timing.http = 240_000;
    env.timing.budget = 240_000;
    let unit = Unit(format!("mjg-test-{}", std::process::id()));
    let name = unit.0.clone();
    let program = env.dir().join("mjolnir-gateway");
    std::fs::copy(bin(), &program).unwrap();
    let variables: String = env
        .command()
        .get_envs()
        .filter(|(key, _)| *key != "STATE_DIRECTORY")
        .map(|(key, value)| {
            format!(
                "{}={}\n",
                key.to_str().unwrap(),
                value.unwrap().to_str().unwrap()
            )
        })
        .collect();
    let env_file = env.dir().join("env");
    std::fs::write(&env_file, variables).unwrap();
    env.run_as = Some((uid, gid));
    give_to(env.dir(), uid, gid);

    let repository =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../systemd/mjolnir-gateway.service");
    let mut text = String::new();
    for line in std::fs::read_to_string(repository).unwrap().lines() {
        let line = match line.split_once('=') {
            Some(("ExecStart", _)) => format!("ExecStart={}", program.display()),
            Some(("User", _)) => "User=nobody".to_owned(),
            Some(("Group", _)) => format!("Group={gid}"),
            Some(("EnvironmentFile", _)) => format!("EnvironmentFile={}", env_file.display()),
            Some((key @ ("StateDirectory" | "RuntimeDirectory"), _)) => format!("{key}={name}"),
            _ => line.to_owned(),
        };
        text.push_str(&line);
        text.push('\n');
    }
    std::fs::write(unit.file(), text).unwrap();
    systemctl(&["daemon-reload"]);
    systemctl(&["start", &name]);
    let sock = PathBuf::from(format!("/run/{name}/serving.sock"));
    let journal = || {
        let out = std::process::Command::new("journalctl")
            .args(["-u", &name, "-o", "cat", "--no-pager"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    assert!(
        eventually(WAIT, || UnixStream::connect(&sock).is_ok()),
        "{}",
        journal()
    );
    env.world.wait_held(Stage::Finalize, "a.example.com");

    // The script asks for the certificate by making this file.
    let wanted = env.dir().join("store-now");
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/serving-cgroup.sh");
    let said = env.dir().join("script.log");
    let output = std::fs::File::create(&said).unwrap();
    let mut run = std::process::Command::new("sh")
        .arg(script)
        .arg(format!("{name}.service"))
        .arg(format!("touch {}", wanted.display()))
        // Run by root, so not the copy that `nobody` owns.
        .env("GATEWAY_BIN", bin())
        .env("SERVING_SOCKET", &sock)
        .stdin(std::process::Stdio::null())
        .stdout(output.try_clone().unwrap())
        .stderr(output)
        .spawn()
        .unwrap();
    let mut released = false;
    let status = wait_for(Duration::from_secs(300), || {
        if !released && wanted.exists() {
            env.world.release(Stage::Finalize, "a.example.com");
            released = true;
        }
        run.try_wait().unwrap()
    })
    .expect("the script did not end");
    let said = std::fs::read_to_string(said).unwrap();
    assert!(
        status.success(),
        "the script: {status}\n{said}\nthe unit:\n{}",
        journal()
    );
    eprintln!("{said}");
    assert!(released);
    assert_eq!(env.world.issued("a.example.com").len(), 1);

    let main: u32 = systemctl(&["show", "-p", "MainPID", "--value", &name])
        .parse()
        .unwrap();
    assert_eq!(answered_by(&sock), main);
    assert!(generation(&ask(&sock, None)) >= 3);
    assert_close_on_exec(main, &sock, &sock.with_file_name("serving.lock"));
    drop(unit);
    assert!(sock.symlink_metadata().is_err());
    env.finish();
}
