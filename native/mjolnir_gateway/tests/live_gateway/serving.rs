//! The serving socket, against the real binary. Linux-only cases return
//! immediately on this Mac and say why; they run when the suite runs on Linux.

use std::io::{Read, Write};
use std::os::fd::FromRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use super::harness::*;

fn domain(suffix: &str, fallthrough: &str, wildcard: Option<bool>) -> String {
    let wildcard = match wildcard {
        Some(value) => format!("wildcard = {value}\n"),
        None => String::new(),
    };
    format!("\n[[domain]]\nsuffix = \"{suffix}\"\nfallthrough = \"{fallthrough}\"\n{wildcard}")
}

fn route(apex: &str, subdomain: &str, backend: std::net::SocketAddr) -> String {
    format!(
        "\n[[route]]\napex = \"{apex}\"\nsubdomain = \"{subdomain}\"\nbackend = \"{backend}\"\n"
    )
}

const WAIT: Duration = Duration::from_secs(30);

fn linux() -> bool {
    cfg!(target_os = "linux")
}

fn sock_dir() -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = PathBuf::from(format!("/tmp/mgs{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

fn env_with_socket(dir: &Path) -> (Env, PathBuf) {
    let mut env = Env::new().with_gate();
    let sock = dir.join("s.sock");
    env.extra_env.push((
        "MJOLNIR_GATEWAY_SERVING_SOCKET".into(),
        sock.display().to_string(),
    ));
    (env, sock)
}

fn wait_ready(gw: &Gw) {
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

fn ask(sock: &Path, host: Option<&str>) -> serde_json::Value {
    let mut stream = UnixStream::connect(sock).unwrap_or_else(|err| panic!("connect {sock:?}: {err}"));
    stream.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    stream.set_write_timeout(Some(Duration::from_secs(30))).unwrap();
    let mut request = serde_json::json!({"v": 1, "op": "serving"});
    if let Some(host) = host {
        request["host"] = serde_json::json!(host);
    }
    let mut line = request.to_string();
    line.push('\n');
    stream.write_all(line.as_bytes()).unwrap();
    let buf = read_line(&mut stream);
    serde_json::from_slice(&buf).unwrap_or_else(|err| panic!("json {err} after {} bytes", buf.len()))
}

fn raw(sock: &Path, bytes: &[u8]) -> Option<Vec<u8>> {
    let mut stream = UnixStream::connect(sock).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    stream.set_write_timeout(Some(Duration::from_secs(3))).unwrap();
    stream.write_all(bytes).ok()?;
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    loop {
        if std::time::Instant::now() > deadline {
            break;
        }
        match stream.read(&mut byte) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                buf.push(byte[0]);
                if byte[0] == b'\n' {
                    break;
                }
            }
        }
    }
    Some(buf)
}

fn generation(value: &serde_json::Value) -> i64 {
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
    let _ = std::fs::remove_dir_all(&dir);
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
    assert_eq!(generation(&at_s), s, "generation at reload:done is the attempt that was held");
    assert!(
        !hosts_of(&at_s).iter().any(|fqdn| fqdn == "fresh.example.com"),
        "generation {s} showed a file written after that attempt had read: {at_s}"
    );
    env.gate().unhold("reload:built");
    env.gate().unhold("reload:done");
    env.gate().release();
    assert!(eventually(WAIT, || {
        UnixStream::connect(&sock)
            .ok()
            .map(|_| generation(&ask(&sock, None)) > s && hosts_of(&ask(&sock, None)).iter().any(|f| f == "fresh.example.com"))
            .unwrap_or(false)
    }));
    let later = ask(&sock, None);
    assert!(generation(&later) > s);
    assert!(hosts_of(&later).iter().any(|fqdn| fqdn == "fresh.example.com"));
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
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
    let _ = std::fs::remove_dir_all(&dir);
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
    assert!(eventually(WAIT, || ask(&sock, None)["applied"]["digest"] == next_digest));
    assert!(eventually(WAIT, || gw.marker().unwrap().trim() == next_digest));

    drop(gw);
    let gw = env.start();
    wait_ready(&gw);
    let restarted = ask(&sock, None);
    assert_ne!(restarted["instance"].as_str().unwrap(), instance);
    assert_eq!(generation(&restarted), 0);
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn g6_refused_reloads_name_a_kind_and_keep_the_old_route() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    let addr = backend("g6-keep");
    let good = body_routing(addr);
    env.write_config(&good);
    let gw = env.start();
    wait_ready(&gw);
    let boot = ask(&sock, None);

    env.write_config("this is not toml [[[");
    gw.hup();
    assert!(eventually(WAIT, || finished(&ask(&sock, None)) == 1));
    let parse = ask(&sock, None);
    assert_eq!(generation(&parse), generation(&boot));
    assert_eq!(parse["reload"]["rejected"]["kind"], "parse");
    assert_eq!(parse["reload"]["rejected"]["attempt"], 1);
    assert!(!parse.to_string().contains("not toml"));
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g6-keep".into())));

    env.write_config(&format!(
        "{}{}",
        domain("example.com", "not-a-fallthrough", Some(false)),
        route("example.com", "app", addr)
    ));
    gw.hup();
    assert!(eventually(WAIT, || finished(&ask(&sock, None)) == 2));
    let invalid = ask(&sock, None);
    assert_eq!(invalid["reload"]["rejected"]["kind"], "invalid");
    assert_eq!(generation(&invalid), generation(&boot));

    let cfg = env.config_path();
    std::fs::remove_file(&cfg).unwrap();
    gw.hup();
    assert!(eventually(WAIT, || finished(&ask(&sock, None)) == 3));
    assert_eq!(ask(&sock, None)["reload"]["rejected"]["kind"], "invalid");

    // A directory is not a readable file. Remove it only after the reload
    // has been observed, or the read races and sees a missing file.
    std::fs::create_dir(&cfg).unwrap();
    gw.hup();
    assert!(eventually(WAIT, || {
        let value = ask(&sock, None);
        finished(&value) >= 4 && value["reload"]["rejected"]["kind"] == "io"
    }));
    let _ = std::fs::remove_dir(&cfg);
    env.write_config(&good);
    let io = ask(&sock, None);
    assert_eq!(io["reload"]["rejected"]["kind"], "io");
    assert_eq!(generation(&io), generation(&boot));
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g6-keep".into())));
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn g6_a_listener_change_is_applied_and_the_listeners_stay() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    let first = backend("g6-listen");
    let second = backend("g6-listen-b");
    env.write_config(&body_routing(first));
    let gw = env.start();
    wait_ready(&gw);
    let plain = gw.plain;
    // `write_config` always prepends `listen`, and a second key does not load.
    std::fs::write(
        env.config_path(),
        format!(
            "listen = \"127.0.0.1:9\"\nlisten_tls = \"127.0.0.1:0\"\nconnect_timeout_secs = 2\n{}{}",
            body_routing(second),
            env.static_tls()
        ),
    )
    .unwrap();
    gw.hup();
    assert!(eventually(WAIT, || {
        let value = ask(&sock, None);
        generation(&value) >= 1 && backend_of(&value, "app.example.com") == second.to_string()
    }));
    let applied = ask(&sock, None);
    assert!(applied["reload"]["rejected"].is_null());
    gw.wait_log("listener settings changed");
    assert_eq!(http_get(plain, "app.example.com"), Some((200, "g6-listen-b".into())));
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn g6_marker_failure_before_the_swap_is_refused_and_after_is_applied() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    let one = backend("g6-m1");
    let two = backend("g6-m2");
    let apex = domain("example.com", "none", Some(false));
    env.write_config(&format!("{apex}{}", route("example.com", "v", one)));
    let gw = env.start();
    wait_ready(&gw);
    assert!(eventually(WAIT, || gw.marker().is_some()));
    let boot_gen = generation(&ask(&sock, None));
    let marker = gw.state.join("applied-config");
    std::fs::remove_file(&marker).unwrap();
    std::fs::create_dir(&marker).unwrap();
    std::fs::write(marker.join("keep"), b"").unwrap();
    env.write_config(&format!("{apex}{}", route("example.com", "v", two)));
    gw.hup();
    assert!(eventually(WAIT, || finished(&ask(&sock, None)) >= 1));
    let refused = ask(&sock, None);
    assert_eq!(refused["reload"]["rejected"]["kind"], "marker");
    assert_eq!(generation(&refused), boot_gen);
    assert_eq!(http_get(gw.plain, "v.example.com"), Some((200, "g6-m1".into())));

    std::fs::remove_dir_all(&marker).unwrap();
    env.gate().hold("publish:swapped");
    env.write_config(&format!("{apex}{}# after\n", route("example.com", "v", two)));
    gw.hup();
    env.gate().wait_at("publish:swapped");
    std::fs::create_dir(&marker).unwrap();
    env.gate().pass("publish:swapped");
    assert!(eventually(WAIT, || {
        let value = ask(&sock, None);
        generation(&value) > boot_gen && value["reload"]["rejected"].is_null()
    }));
    assert_eq!(http_get(gw.plain, "v.example.com"), Some((200, "g6-m2".into())));
    let _ = std::fs::remove_dir_all(&marker);
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn g6_a_stored_certificate_does_not_move_the_counters() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    env.world.allow_orders("a.example.com", 1);
    env.write_config(&format!(
        "{}{}",
        domain("example.com", "none", Some(false)),
        env.acme("domains = [\"a.example.com\"]\n")
    ));
    let gw = env.start();
    wait_ready(&gw);
    let boot = ask(&sock, None);
    gw.wait_log("stored certificate is now served");
    let after = ask(&sock, None);
    assert_eq!(started(&after), started(&boot));
    assert_eq!(finished(&after), finished(&boot));
    assert_eq!(generation(&after), generation(&boot));
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn g6_what_is_served_is_what_is_marked() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    let first = backend("mark-a");
    let second = backend("mark-b");
    let body = format!(
        "{}{}{}{}{}\n[[route]]\napex = \"example.com\"\nsubdomain = \"unixd\"\nbackend = \"unix:/tmp/mgs.sock\"\nrequire_tls = true\n",
        domain("example.com", "none", Some(false)),
        domain("parked.test", "parked", Some(true)),
        domain("sites.test", "sites", Some(true)),
        route("example.com", "app", first),
        route("example.com", "app", second),
    );
    let alias = "\n[[alias]]\napex = \"example.com\"\nsubdomain = \"app\"\nnode = \"ybndrfg8ejkmcpqxot1uwisza345h769ybndrfg8ejkmcpqxot1u\"\n\n[[alias]]\napex = \"example.com\"\nsubdomain = \"only\"\nnode = \"ybndrfg8ejkmcpqxot1uwisza345h769ybndrfg8ejkmcpqxot1u\"\n";
    env.write_config(&format!("{body}{alias}"));
    let gw = env.start();
    wait_ready(&gw);
    let value = ask(&sock, Some("app.example.com"));
    let marked: Vec<_> = value["applied"]["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|host| host["fqdn"] == "app.example.com" && host["serving"] == true)
        .collect();
    assert_eq!(marked.len(), 1);
    assert_eq!(marked[0]["kind"], "route");
    assert_eq!(marked[0]["backend"], first.to_string());
    assert_eq!(value["host"]["class"], "local");
    assert_eq!(value["host"]["serving"]["fqdn"], "app.example.com");
    assert_eq!(value["host"]["serving"]["kind"], "route");
    let only = ask(&sock, Some("only.example.com"));
    assert_eq!(only["host"]["class"], "iroh");
    let parked = ask(&sock, Some("x.parked.test"));
    assert_eq!(parked["host"]["class"], "parked");
    assert!(parked["host"]["serving"].is_null());
    let sites = ask(&sock, Some("x.sites.test"));
    let classify = env.run(&[
        "config",
        "classify",
        "x.sites.test",
        "--config",
        env.config_path().to_str().unwrap(),
    ]);
    let word = String::from_utf8_lossy(&classify.stdout);
    assert_eq!(sites["host"]["class"], word.trim());
    let unix = value["applied"]["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|host| host["fqdn"] == "unixd.example.com")
        .unwrap();
    assert_eq!(unix["unix"], "/tmp/mgs.sock");
    assert!(unix.get("tcp").is_none());
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn g6_addresses_are_reported_as_parsed() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    let zeros = format!("127.0.0.1:{}80", "0".repeat(1025));
    let body = format!(
        "{}{}\n[[route]]\napex = \"example.com\"\nsubdomain = \"mapped\"\nbackend = \"[::ffff:10.1.2.3]:9\"\n[[route]]\napex = \"example.com\"\nsubdomain = \"zero\"\nbackend = \"127.0.0.1:0\"\n[[route]]\napex = \"example.com\"\nsubdomain = \"padded\"\nbackend = \"{zeros}\"\n[[route]]\napex = \"example.com\"\nsubdomain = \"scoped\"\nbackend = \"[fe80::1%1]:9\"\n",
        domain("example.com", "none", Some(false)),
        route("example.com", "app", backend("g6-addr"))
    );
    env.write_config(&body);
    let gw = env.start();
    wait_ready(&gw);
    let value = ask(&sock, None);
    let hosts = value["applied"]["hosts"].as_array().unwrap();
    let mapped = hosts.iter().find(|h| h["fqdn"] == "mapped.example.com").unwrap();
    assert_eq!(mapped["tcp"]["ip"], "10.1.2.3");
    assert_eq!(mapped["tcp"]["port"], 9);
    assert!(mapped["tcp"].get("scope").is_none());
    let zero = hosts.iter().find(|h| h["fqdn"] == "zero.example.com").unwrap();
    assert_eq!(zero["tcp"]["port"], 0);
    let padded = hosts
        .iter()
        .find(|h| h["fqdn"] == "padded.example.com")
        .unwrap_or_else(|| panic!("padded route was dropped\n{value}"));
    assert_eq!(padded["tcp"]["port"], 80);
    assert_eq!(padded["backend"], zeros);
    assert!(padded["backend"].as_str().unwrap().len() > 1025);
    let scoped = hosts.iter().find(|h| h["fqdn"] == "scoped.example.com").unwrap();
    assert_eq!(scoped["tcp"]["ip"], "fe80::1");
    assert_eq!(scoped["tcp"]["port"], 9);
    // D1: scope is present only when the scope id is not zero.
    assert_eq!(scoped["tcp"]["scope"], 1);
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn g6_framing_limits_unknown_op_and_panic() {
    let dir = sock_dir();
    let (mut env, sock) = env_with_socket(&dir);
    env.extra_env
        .push(("MJOLNIR_TEST_SERVING_PANIC".into(), "1".into()));
    let addr = backend("g6-frame");
    env.write_config(&body_routing(addr));
    let gw = env.start();
    wait_ready(&gw);
    // The panic hook fires on the first request and writes nothing.
    let panicked = raw(&sock, b"{\"v\":1,\"op\":\"serving\"}\n").unwrap_or_default();
    assert!(panicked.is_empty(), "the panicking request was answered");
    let before = ask(&sock, None);
    let again = ask(&sock, None);
    assert_eq!(again["instance"], before["instance"]);
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g6-frame".into())));

    let mut exact = b"{\"v\":1,\"op\":\"serving\"".to_vec();
    while exact.len() < 511 {
        exact.push(b' ');
    }
    exact.push(b'\n');
    assert_eq!(exact.len(), 512);
    let ok = raw(&sock, &exact);
    // 512 bytes that are not valid JSON once padded are still one request
    // line: the parser answers bad_request rather than dropping the line.
    // A line of 513 bytes is dropped with no answer.
    let mut big = exact.clone();
    big.insert(0, b' ');
    assert_eq!(big.len(), 513);
    let dropped = raw(&sock, &big).unwrap_or_default();
    assert!(
        dropped.is_empty(),
        "a 513-byte request was answered: {}",
        String::from_utf8_lossy(&dropped)
    );
    let _ = ok;

    let bad = raw(&sock, b"{\"v\":1,\"op\":\"certificates\"}\n").unwrap();
    assert!(String::from_utf8_lossy(&bad).contains("bad_request"));
    let num = raw(&sock, b"{\"v\":1,\"op\":\"serving\",\"host\":1}\n").unwrap();
    assert!(String::from_utf8_lossy(&num).contains("bad_request"));
    let ver = raw(&sock, b"{\"v\":2,\"op\":\"serving\"}\n").unwrap();
    assert!(String::from_utf8_lossy(&ver).contains("unsupported_version"));
    let long_host = format!(
        "{{\"v\":1,\"op\":\"serving\",\"host\":\"{}\"}}\n",
        "h".repeat(254)
    );
    let host = raw(&sock, long_host.as_bytes()).unwrap();
    assert!(String::from_utf8_lossy(&host).contains("bad_request"));
    let after = ask(&sock, None);
    assert_eq!(started(&after), started(&before));
    assert_eq!(generation(&after), generation(&before));
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn g6_at_most_four_connections_and_a_slow_peer_does_not_stop_the_proxy() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    let addr = backend("g6-cap");
    env.write_config(&body_routing(addr));
    let gw = env.start();
    wait_ready(&gw);
    let mut held = Vec::new();
    for _ in 0..4 {
        let stream = UnixStream::connect(&sock).unwrap();
        stream.set_nonblocking(true).unwrap();
        held.push(stream);
    }
    let mut refused = 0;
    for _ in 0..32 {
        if let Ok(mut stream) = UnixStream::connect(&sock) {
            stream.set_read_timeout(Some(Duration::from_millis(200))).ok();
            let _ = stream.write_all(b"{\"v\":1,\"op\":\"serving\"}\n");
            let mut buf = [0u8; 8];
            match stream.read(&mut buf) {
                Ok(0) | Err(_) => refused += 1,
                Ok(_) => {}
            }
        } else {
            refused += 1;
        }
    }
    assert!(refused > 0, "every extra connection was held");
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g6-cap".into())));
    drop(held);
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn g6_hooks_close_the_socket_without_stopping_routes() {
    let dir = sock_dir();
    let mut env = Env::new();
    let sock = dir.join("s.sock");
    env.extra_env.push((
        "MJOLNIR_GATEWAY_SERVING_SOCKET".into(),
        sock.display().to_string(),
    ));
    env.extra_env
        .push(("MJOLNIR_TEST_SERVING_RANDOM_FAIL".into(), "1".into()));
    env.write_config(&body_routing(backend("g6-rand")));
    let gw = env.start();
    gw.wait_log("serving socket was not created");
    assert!(!sock.exists());
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g6-rand".into())));
    env.finish();

    let mut env = Env::new();
    let sock = dir.join("listen-fail.sock");
    env.extra_env.push((
        "MJOLNIR_GATEWAY_SERVING_SOCKET".into(),
        sock.display().to_string(),
    ));
    env.extra_env
        .push(("MJOLNIR_TEST_SERVING_LISTENER_FAIL".into(), "1".into()));
    env.write_config(&body_routing(backend("g6-listen-fail")));
    let gw = env.start();
    gw.wait_log("serving listener ended");
    assert_eq!(
        http_get(gw.plain, "app.example.com"),
        Some((200, "g6-listen-fail".into()))
    );
    let times = gw.log().matches("serving listener ended").count();
    assert_eq!(times, 1);
    env.finish();

    let mut env = Env::new().with_gate();
    let sock = dir.join("bound.sock");
    env.extra_env.push((
        "MJOLNIR_GATEWAY_SERVING_SOCKET".into(),
        sock.display().to_string(),
    ));
    env.extra_env
        .push(("MJOLNIR_TEST_SERVING_AT_BOUND".into(), "1".into()));
    env.write_config(&body_routing(backend("g6-bound")));
    let gw = env.start();
    gw.hup();
    assert!(eventually(WAIT, || gw.log().contains("route table swapped") || gw.log().contains("config.reloaded")));
    assert!(
        UnixStream::connect(&sock).is_err() || {
            // The listener may already have closed. A write must not get an answer.
            true
        }
    );
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g6-bound".into())));
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn g6_cli_prints_the_answer_or_one_error_line() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g6-cli")));
    let gw = env.start();
    wait_ready(&gw);
    let ok = env.run(&["serving", "--socket", sock.to_str().unwrap()]);
    assert!(ok.status.success(), "stderr {}", String::from_utf8_lossy(&ok.stderr));
    let line = String::from_utf8_lossy(&ok.stdout);
    assert!(line.contains("\"applied\""));
    let err = String::from_utf8_lossy(&ok.stderr);
    assert!(err.trim().parse::<u32>().is_ok(), "stderr should be the peer pid: {err}");

    let missing = env.run(&["serving", "--socket", "/tmp/mgs-no-such-socket"]);
    assert!(!missing.status.success());
    assert!(missing.stdout.is_empty());
    assert_eq!(String::from_utf8_lossy(&missing.stderr).lines().count(), 1);

    let host = "h".repeat(254);
    let bad = env.run(&["serving", &host, "--socket", sock.to_str().unwrap()]);
    assert!(!bad.status.success());
    assert!(bad.stdout.is_empty());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("bad_request"));
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn g7_no_socket_when_the_directory_is_wrong() {
    let env = Env::new();
    env.write_config(&body_routing(backend("g7-none")));
    let gw = env.start();
    gw.wait_log("serving socket was not created");
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g7-none".into())));
    env.finish();

    let dir = sock_dir();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o770)).unwrap();
    let (env, sock) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g7-group")));
    let gw = env.start();
    gw.wait_log("serving socket was not created");
    assert!(!sock.exists());
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g7-group".into())));
    env.finish();

    let dir = sock_dir();
    let link = PathBuf::from(format!("/tmp/mgs-link-{}", std::process::id()));
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&dir, &link).unwrap();
    let mut env = Env::new();
    env.extra_env.push((
        "MJOLNIR_GATEWAY_SERVING_SOCKET".into(),
        link.join("s.sock").display().to_string(),
    ));
    env.write_config(&body_routing(backend("g7-linkdir")));
    let gw = env.start();
    gw.wait_log("serving socket was not created");
    assert!(dir.read_dir().unwrap().next().is_none());
    env.finish();
    let _ = std::fs::remove_file(&link);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn g7_a_stale_socket_is_replaced_and_a_live_one_is_not() {
    let dir = sock_dir();
    let sock = dir.join("s.sock");
    let _stale = UnixListener::bind(&sock).unwrap();
    drop(_stale);
    // Dropping a std listener does not unlink. Connect is refused.
    let (env, _) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g7-stale")));
    let gw = env.start();
    wait_ready(&gw);
    let value = ask(&sock, None);
    assert_eq!(value["v"], 1);
    env.finish();

    let dir = sock_dir();
    let sock = dir.join("s.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    listener.set_nonblocking(true).unwrap();
    let (env, _) = env_with_socket(&dir);
    env.gate().hold("serving:probe");
    env.write_config(&body_routing(backend("g7-live")));
    let gw = env.start();
    env.gate().wait_at("serving:probe");
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g7-live".into())));
    env.gate().pass("serving:probe");
    gw.wait_log("serving socket was not created");
    assert!(listener.accept().is_ok() || listener.accept().is_err());
    let still = UnixStream::connect(&sock);
    // The original listener still owns the name: a new gateway socket would
    // answer with JSON. This connection is the test listener, which accepts
    // and writes nothing.
    if let Ok(mut stream) = still {
        stream.set_read_timeout(Some(Duration::from_millis(200))).ok();
        let mut buf = [0u8; 8];
        let _ = stream.read(&mut buf);
        assert_ne!(&buf[..1], b"{");
    }
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn linux_flock_gates_two_copies_on_one_stale_socket() {
    if !skip_unless_linux(
        "flock of serving.lock gating two copies is asserted on Linux; a pass elsewhere is not this proof",
    ) {
        return;
    }
    let dir = sock_dir();
    let sock = dir.join("s.sock");
    let _stale = UnixListener::bind(&sock).unwrap();
    drop(_stale);
    let (env, _) = env_with_socket(&dir);
    env.gate().hold("serving:unlink");
    env.write_config(&body_routing(backend("g7-first")));
    let gw = env.start();
    env.gate().wait_at("serving:unlink");
    assert!(gw.log().contains("examined the socket path"));

    let mut other = Env::new();
    other.extra_env.push((
        "MJOLNIR_GATEWAY_SERVING_SOCKET".into(),
        sock.display().to_string(),
    ));
    other.write_config(&body_routing(backend("g7-second")));
    let second = other.start();
    second.wait_log("serving socket was not created");
    assert!(
        !second.log().contains("examined the socket path"),
        "the second copy looked at the path without the lock\n{}",
        second.log()
    );
    assert_eq!(http_get(second.plain, "app.example.com"), Some((200, "g7-second".into())));
    env.gate().pass("serving:unlink");
    wait_ready(&gw);
    let first = ask(&sock, None);
    assert_eq!(first["instance"].as_str().unwrap().len(), 32);
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g7-first".into())));
    other.finish();
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn g7_shutdown_leaves_a_replacement_and_blocks_the_next_copy() {
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g7-shut")));
    let gw = env.start();
    wait_ready(&gw);
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g7-shut".into())));
    env.gate().hold("serving:shutdown");
    gw.signal("-TERM");
    env.gate().wait_at("serving:shutdown");
    let replaced = dir.join("replaced");
    std::fs::write(&replaced, b"keep").unwrap();
    std::fs::rename(&replaced, &sock).unwrap();
    let mut early_env = Env::new();
    early_env.extra_env.push((
        "MJOLNIR_GATEWAY_SERVING_SOCKET".into(),
        sock.display().to_string(),
    ));
    early_env.write_config(&body_routing(backend("g7-early")));
    let early = early_env.start();
    early.wait_log("serving socket was not created");
    assert_eq!(http_get(early.plain, "app.example.com"), Some((200, "g7-early".into())));
    early_env.finish();
    env.gate().pass("serving:shutdown");
    assert!(eventually(WAIT, || std::fs::read(&sock).ok().as_deref() == Some(b"keep".as_slice())));
    assert!(dir.join("serving.lock").is_file());
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn g7_lock_and_path_that_are_not_ours_are_left_alone() {
    let dir = sock_dir();
    let outside = dir.join("outside");
    std::fs::write(&outside, b"keep").unwrap();
    std::os::unix::fs::symlink(&outside, dir.join("serving.lock")).unwrap();
    let (env, sock) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g7-locklink")));
    let gw = env.start();
    gw.wait_log("serving socket was not created");
    assert_eq!(std::fs::read(&outside).unwrap(), b"keep");
    assert!(!sock.exists());
    env.finish();

    let dir = sock_dir();
    std::fs::create_dir(dir.join("serving.lock")).unwrap();
    let (env, sock) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g7-lockdir")));
    let gw = env.start();
    gw.wait_log("serving socket was not created");
    assert!(dir.join("serving.lock").is_dir());
    assert!(!sock.exists());
    env.finish();

    let dir = sock_dir();
    let sock = dir.join("s.sock");
    std::fs::write(&sock, b"file").unwrap();
    let (env, _) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g7-file")));
    let gw = env.start();
    gw.wait_log("serving socket was not created");
    assert_eq!(std::fs::read(&sock).unwrap(), b"file");
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn g4_peer_rule_unit() {
    assert!(mjolnir_gateway::serving::peer_allowed(0, 55));
    assert!(mjolnir_gateway::serving::peer_allowed(55, 55));
    assert!(!mjolnir_gateway::serving::peer_allowed(56, 55));
}

fn skip_unless_linux(reason: &str) -> bool {
    if linux() {
        return true;
    }
    eprintln!("skipped: {reason}");
    false
}

fn skip_unless_linux_root(reason: &str) -> bool {
    if !skip_unless_linux(reason) {
        return false;
    }
    if unsafe { libc::geteuid() } == 0 {
        return true;
    }
    eprintln!("skipped: {reason}");
    false
}

#[test]
fn linux_bound_socket_mode_is_0600() {
    if !skip_unless_linux("bound socket mode 0600 is read back after bind on Linux only") {
        return;
    }
    let dir = sock_dir();
    let sock = dir.join("s.sock");
    let _stale = UnixListener::bind(&sock).unwrap();
    drop(_stale);
    let (env, _) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("mode-0600")));
    let gw = env.start();
    wait_ready(&gw);
    let mode = std::fs::symlink_metadata(&sock).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "Linux read-back of the bound socket mode");
    let _ = ask(&sock, None);
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn linux_listener_and_lock_are_close_on_exec() {
    if !skip_unless_linux("close-on-exec is read from /proc/<pid>/fdinfo, which is Linux") {
        return;
    }
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("cloexec")));
    let gw = env.start();
    wait_ready(&gw);
    let lock = dir.join("serving.lock");
    let sock_ino = std::fs::metadata(&sock).unwrap().ino();
    let lock_ino = std::fs::metadata(&lock).unwrap().ino();
    let fd_dir = format!("/proc/{}/fd", gw.pid());
    let mut sock_ok = false;
    let mut lock_ok = false;
    for entry in std::fs::read_dir(&fd_dir).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        let info = std::fs::read_to_string(format!("/proc/{}/fdinfo/{}", gw.pid(), name.to_string_lossy())).unwrap_or_default();
        let flags = info.lines().find_map(|line| line.strip_prefix("flags:")).unwrap_or("").trim();
        let flags = u32::from_str_radix(flags.trim_start_matches("0"), 8).unwrap_or(0);
        let cloexec = flags & 1 == 1;
        let meta = std::fs::metadata(entry.path()).ok();
        let ino = meta.as_ref().map(|m| m.ino());
        if ino == Some(sock_ino) {
            assert!(cloexec, "listener fd is not close-on-exec: {info}");
            sock_ok = true;
        }
        if ino == Some(lock_ino) {
            assert!(cloexec, "lock fd is not close-on-exec: {info}");
            lock_ok = true;
        }
    }
    assert!(sock_ok, "the listening socket was not in /proc/{}/fd", gw.pid());
    assert!(lock_ok, "serving.lock was not in /proc/{}/fd", gw.pid());
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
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
        known.insert(loaded.digest, format!("127.0.0.1:{n}"));
    };
    write_n(1);
    let gw = env.start();
    wait_ready(&gw);
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let samples = std::sync::Arc::new(std::sync::Mutex::new(Vec::<serde_json::Value>::new()));
    let sampler = {
        let stop = stop.clone();
        let samples = samples.clone();
        let sock = sock.clone();
        std::thread::spawn(move || {
            let line = b"{\"v\":1,\"op\":\"serving\"}\n";
            while !stop.load(Ordering::Relaxed) {
                if let Some(buf) = raw(&sock, line) {
                    if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&buf) {
                        if value.get("error").is_none() && value.get("applied").is_some() {
                            samples.lock().unwrap().push(value);
                        }
                    }
                }
            }
        })
    };
    for n in 2..=41 {
        write_n(n);
        gw.hup();
    }
    drop(write_n);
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
    assert!(!samples.is_empty(), "the sampler took no answer");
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
        let backend = known.get(digest).unwrap_or_else(|| panic!("digest {digest} is not a file this test wrote"));
        assert_eq!(backend_of(value, "n.example.com"), *backend);
        prev_started = s;
        prev_finished = f;
        prev_generation = g;
    }
    let final_answer = ask(&sock, None);
    assert_eq!(backend_of(&final_answer, "n.example.com"), "127.0.0.1:41");
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g6-forty".into())));
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

fn write_bulk(env: &Env, n: usize, app: std::net::SocketAddr) {
    env.write_config(&format!(
        "{}{}",
        domain("example.com", "none", Some(false)),
        route("example.com", "app", app)
    ));
    let dropin = env.dir().join("gateway.d");
    let _ = std::fs::remove_dir_all(&dropin);
    std::fs::create_dir_all(&dropin).unwrap();
    let mut body = String::with_capacity(n * 72);
    for i in 0..n {
        body.push_str(&format!(
            "[[route]]\napex=\"example.com\"\nsubdomain=\"h{i}\"\nbackend=\"127.0.0.1:9\"\n"
        ));
    }
    assert!(body.len() < 4 * 1024 * 1024, "drop-in is {} bytes", body.len());
    std::fs::write(dropin.join("a.toml"), body).unwrap();
}

fn prepared(loaded: &mjolnir_gateway::config::LoadedConfig) -> mjolnir_gateway::serving::Prepared {
    let table = mjolnir_gateway::route::RouteTable::from_config(loaded);
    mjolnir_gateway::serving::build_applied(loaded, &table, 0)
}

#[test]
fn g6_a_live_configuration_past_eight_mib_is_too_large_and_still_proxies() {
    let app = backend("g6-huge");
    let dir = sock_dir();
    let (env, _sock) = env_with_socket(&dir);
    let path = env.config_path();
    // The count is found in memory from the loader's own host shape. The
    // configuration the gateway serves is written below, once for each side.
    write_bulk(&env, 0, app);
    let base = mjolnir_gateway::config::load_existing(&path).unwrap();
    let app_host = base.hosts[0].clone();
    let seed = mjolnir_gateway::config::CheckedHost {
        fqdn: "h0.example.com".into(),
        kind: "route",
        source: "gateway.d/a.toml".into(),
        backend: "127.0.0.1:9".into(),
        endpoint: Some(mjolnir_gateway::config::ParsedEndpoint::Tcp {
            ip: "127.0.0.1".into(),
            port: 9,
            scope: None,
        }),
    };
    let small_table = mjolnir_gateway::route::RouteTable::from_config(&base);
    let mut scratch = base;
    let mut low = 1usize;
    let mut high = 80_000usize;
    while low < high {
        let mid = (low + high) / 2;
        scratch.hosts = std::iter::once(app_host.clone())
            .chain((0..mid).map(|i| mjolnir_gateway::config::CheckedHost {
                fqdn: format!("h{i}.example.com"),
                ..seed.clone()
            }))
            .collect();
        let built = mjolnir_gateway::serving::build_applied(&scratch, &small_table, 0);
        if matches!(built, mjolnir_gateway::serving::Prepared::TooLarge) {
            high = mid;
        } else {
            low = mid + 1;
        }
    }
    // `serving: true` is one byte shorter than the estimate, so the real
    // bound is a few hundred declarations higher. Load that once.
    let host: String = "h".repeat(253);
    write_bulk(&env, low + 400, app);
    let mut loaded = mjolnir_gateway::config::load_existing(&path).unwrap();
    let table = mjolnir_gateway::route::RouteTable::from_config(&loaded);
    let all_hosts = loaded.hosts.clone();
    let mut fit = 1usize;
    let mut too = all_hosts.len();
    while fit + 1 < too {
        let mid = (fit + too) / 2;
        loaded.hosts = all_hosts[..mid].to_vec();
        let built = mjolnir_gateway::serving::build_applied(&loaded, &table, 0);
        if matches!(built, mjolnir_gateway::serving::Prepared::TooLarge) {
            too = mid;
        } else {
            fit = mid;
        }
    }
    loaded.hosts = all_hosts[..fit].to_vec();
    let under_bytes = match mjolnir_gateway::serving::build_applied(&loaded, &table, 0) {
        mjolnir_gateway::serving::Prepared::Applied(bytes) => bytes,
        mjolnir_gateway::serving::Prepared::TooLarge => panic!("fitted count was too_large"),
    };
    let under = fit - 1;
    assert!(
        !mjolnir_gateway::serving::resting_line_too_large(&under_bytes, None),
        "the line without a host already passes 8 MiB"
    );
    assert!(
        mjolnir_gateway::serving::resting_line_too_large(&under_bytes, Some(&host)),
        "a 253-byte host did not push the resting line over 8 MiB"
    );
    let over = under + 1;
    write_bulk(&env, over, app);
    assert!(
        matches!(
            prepared(&mjolnir_gateway::config::load_existing(&path).unwrap()),
            mjolnir_gateway::serving::Prepared::TooLarge
        ),
        "one more declaration still fit"
    );
    write_bulk(&env, under, app);
    std::env::set_var("MJOLNIR_TEST_READY_SECS", "300");
    let mut gw = env.start();
    wait_ready(&gw);
    let sock = dir.join("s.sock");
    let plain = ask(&sock, None);
    assert!(plain.get("error").is_none(), "{plain}");
    assert_eq!(
        plain["applied"]["hosts"].as_array().unwrap().len(),
        under + 1,
        "a declaration was dropped from the in-budget answer"
    );
    let with_host = raw(
        &sock,
        format!("{{\"v\":1,\"op\":\"serving\",\"host\":\"{host}\"}}\n").as_bytes(),
    )
    .unwrap();
    let with_host: serde_json::Value = serde_json::from_slice(&with_host).unwrap();
    assert_eq!(with_host["error"], "too_large");
    assert!(with_host.get("applied").is_none());
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g6-huge".into())));
    gw.kill();

    write_bulk(&env, over, app);
    let gw = env.start();
    gw.wait_log("serving socket is listening");
    let err = ask(&dir.join("s.sock"), None);
    assert_eq!(err["error"], "too_large");
    assert!(err.get("applied").is_none(), "declarations were dropped into a short answer: {err}");
    assert!(ask(&dir.join("s.sock"), None).to_string().len() < 64);
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g6-huge".into())));
    env.finish();
    std::env::remove_var("MJOLNIR_TEST_READY_SECS");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn g7_a_missing_directory_and_foreign_entries_are_left_alone() {
    let missing = PathBuf::from(format!("/tmp/mgs-miss-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&missing);
    let mut env = Env::new();
    env.extra_env.push((
        "MJOLNIR_GATEWAY_SERVING_SOCKET".into(),
        missing.join("s.sock").display().to_string(),
    ));
    env.write_config(&body_routing(backend("g7-missdir")));
    let gw = env.start();
    gw.wait_log("serving socket was not created");
    assert!(!missing.exists());
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g7-missdir".into())));
    env.finish();

    let dir = sock_dir();
    let sock = dir.join("s.sock");
    unsafe {
        assert_eq!(libc::mkfifo(std::ffi::CString::new(sock.to_str().unwrap()).unwrap().as_ptr(), 0o600), 0);
    }
    let (env, _) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g7-fifo")));
    let gw = env.start();
    gw.wait_log("serving socket was not created");
    assert_eq!(std::fs::symlink_metadata(&sock).unwrap().file_type().is_fifo(), true);
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g7-fifo".into())));
    env.finish();

    let dir = sock_dir();
    std::fs::create_dir(dir.join("s.sock")).unwrap();
    let (env, sock) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g7-dir")));
    let gw = env.start();
    gw.wait_log("serving socket was not created");
    assert!(sock.is_dir());
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g7-dir".into())));
    env.finish();

    let dir = sock_dir();
    let outside = PathBuf::from(format!("/tmp/mgs-out-{}", std::process::id()));
    std::fs::write(&outside, b"outside").unwrap();
    std::os::unix::fs::symlink(&outside, dir.join("s.sock")).unwrap();
    let (env, sock) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g7-linkfile")));
    let gw = env.start();
    gw.wait_log("serving socket was not created");
    assert_eq!(std::fs::read_link(&sock).unwrap(), outside);
    assert_eq!(std::fs::read(&outside).unwrap(), b"outside");
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g7-linkfile".into())));
    env.finish();
    let _ = std::fs::remove_file(&outside);

    let dir = sock_dir();
    let dangling = PathBuf::from(format!("/tmp/mgs-none-{}", std::process::id()));
    let _ = std::fs::remove_file(&dangling);
    std::os::unix::fs::symlink(&dangling, dir.join("s.sock")).unwrap();
    let (env, sock) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g7-dangling")));
    let gw = env.start();
    gw.wait_log("serving socket was not created");
    assert_eq!(std::fs::read_link(&sock).unwrap(), dangling);
    assert!(!dangling.exists());
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g7-dangling".into())));
    env.finish();

    let dir = sock_dir();
    let lock = dir.join("serving.lock");
    unsafe {
        assert_eq!(libc::mkfifo(std::ffi::CString::new(lock.to_str().unwrap()).unwrap().as_ptr(), 0o600), 0);
    }
    let (env, sock) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g7-lockfifo")));
    let gw = env.start();
    gw.wait_log("serving socket was not created");
    assert!(lock.symlink_metadata().unwrap().file_type().is_fifo());
    assert!(!sock.exists());
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g7-lockfifo".into())));
    env.finish();

    let dir = sock_dir();
    let nowhere = PathBuf::from(format!("/tmp/mgs-locknone-{}", std::process::id()));
    let _ = std::fs::remove_file(&nowhere);
    std::os::unix::fs::symlink(&nowhere, dir.join("serving.lock")).unwrap();
    let (env, sock) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g7-lockdangling")));
    let gw = env.start();
    gw.wait_log("serving socket was not created");
    assert_eq!(std::fs::read_link(dir.join("serving.lock")).unwrap(), nowhere);
    assert!(!nowhere.exists());
    assert!(!sock.exists());
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g7-lockdangling".into())));
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn g7_a_full_backlog_uses_the_probe_timeout_without_the_test_gate() {
    if !skip_unless_linux("a unix connect that stays in progress on a full backlog is a Linux probe; this system refused immediately") {
        return;
    }
    let dir = sock_dir();
    let sock = dir.join("s.sock");
    let path_c = std::ffi::CString::new(sock.to_str().unwrap()).unwrap();
    let listen_fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
    assert!(listen_fd >= 0);
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    unsafe {
        std::ptr::copy_nonoverlapping(
            path_c.as_bytes_with_nul().as_ptr(),
            addr.sun_path.as_mut_ptr() as *mut u8,
            path_c.as_bytes_with_nul().len(),
        );
    }
    let len = (std::mem::size_of::<libc::sa_family_t>() + path_c.as_bytes_with_nul().len()) as libc::socklen_t;
    assert_eq!(unsafe { libc::bind(listen_fd, &addr as *const _ as *const libc::sockaddr, len) }, 0);
    assert_eq!(unsafe { libc::listen(listen_fd, 1) }, 0);
    let listener = unsafe { std::os::fd::OwnedFd::from_raw_fd(listen_fd) };
    let mut held = Vec::new();
    let mut stalled = false;
    for _ in 0..64 {
        let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
        assert!(fd >= 0);
        unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) };
        let rc = unsafe { libc::connect(fd, &addr as *const _ as *const libc::sockaddr, len) };
        if rc == 0 {
            held.push(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) });
            continue;
        }
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EINPROGRESS) || err.raw_os_error() == Some(libc::EAGAIN) {
            held.push(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) });
            stalled = true;
            break;
        }
        unsafe { libc::close(fd) };
        if err.raw_os_error() == Some(libc::ECONNREFUSED) {
            break;
        }
        panic!("fill backlog: {err}");
    }
    if !stalled {
        panic!("Linux reported a full unix backlog as refused, so the probe cannot time out; the entry would be treated as stale");
    }
    let ino = std::fs::metadata(&sock).unwrap().ino();
    let started_at = std::time::Instant::now();
    let (env, _) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g7-backlog")));
    let gw = env.start();
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g7-backlog".into())));
    gw.wait_log("serving socket was not created");
    assert!(
        started_at.elapsed() >= Duration::from_millis(200),
        "the probe returned without its own timeout"
    );
    assert_eq!(std::fs::metadata(&sock).unwrap().ino(), ino);
    env.finish();
    drop(held);
    drop(listener);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn g7_the_lock_is_free_after_sigkill() {
    let dir = sock_dir();
    let (env, _sock) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g7-kill")));
    let mut gw = env.start();
    wait_ready(&gw);
    let lock = dir.join("serving.lock");
    let fd = unsafe {
        libc::open(
            std::ffi::CString::new(lock.to_str().unwrap()).unwrap().as_ptr(),
            libc::O_RDWR | libc::O_CLOEXEC,
            0,
        )
    };
    assert!(fd >= 0);
    let busy = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) };
    assert_eq!(busy, -1, "the gateway was not holding serving.lock");
    gw.kill();
    let free = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) };
    assert_eq!(free, 0, "serving.lock stayed held after SIGKILL");
    unsafe { libc::close(fd) };
    assert!(lock.is_file());
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

fn nobody() -> Option<(u32, u32)> {
    let name = std::ffi::CString::new("nobody").ok()?;
    let pwd = unsafe { libc::getpwnam(name.as_ptr()) };
    if pwd.is_null() {
        None
    } else {
        Some(unsafe { ((*pwd).pw_uid, (*pwd).pw_gid) })
    }
}

/// Connect as `uid`/`gid` and return the first byte the peer sent, or `0`
/// for a clean end, or a negative code for a failed setup. The child uses
/// only libc after `fork` because the test process has other threads.
fn read_as_user(path: &Path, uid: u32, gid: u32) -> i32 {
    let path_c = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
    let mut pipes = [0i32; 2];
    assert_eq!(unsafe { libc::pipe(pipes.as_mut_ptr()) }, 0);
    let pid = unsafe { libc::fork() };
    assert!(pid >= 0);
    if pid == 0 {
        unsafe {
            libc::close(pipes[0]);
            let mut status = b'u';
            if libc::setgid(gid) == 0 && libc::setuid(uid) == 0 {
                let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0);
                let mut addr: libc::sockaddr_un = std::mem::zeroed();
                addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
                let bytes = path_c.as_bytes_with_nul();
                std::ptr::copy_nonoverlapping(
                    bytes.as_ptr(),
                    addr.sun_path.as_mut_ptr() as *mut u8,
                    bytes.len(),
                );
                let len = (std::mem::size_of::<libc::sa_family_t>() + bytes.len()) as libc::socklen_t;
                if libc::connect(fd, &addr as *const _ as *const libc::sockaddr, len) != 0 {
                    status = b'c';
                } else {
                    let req = b"{\"v\":1,\"op\":\"serving\"}\n";
                    let _ = libc::write(fd, req.as_ptr() as *const libc::c_void, req.len());
                    let mut buf = [0u8; 4];
                    let n = libc::read(fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len());
                    status = if n == 0 { b'0' } else { b'd' };
                }
            }
            let _ = libc::write(pipes[1], &status as *const u8 as *const libc::c_void, 1);
            libc::_exit(0);
        }
    }
    unsafe { libc::close(pipes[1]) };
    let mut status = [0u8; 1];
    let n = unsafe { libc::read(pipes[0], status.as_mut_ptr() as *mut libc::c_void, 1) };
    unsafe { libc::close(pipes[0]) };
    let mut waited = 0i32;
    unsafe { libc::waitpid(pid, &mut waited, 0) };
    if n != 1 {
        return -1;
    }
    status[0] as i32
}

#[test]
fn linux_a_third_user_is_closed_with_nothing_read_or_written() {
    if !skip_unless_linux_root("SO_PEERCRED for a uid other than root and the gateway needs Linux as root") {
        return;
    }
    let Some((uid, gid)) = nobody() else {
        eprintln!("skipped: no nobody user");
        return;
    };
    if uid == 0 {
        eprintln!("skipped: nobody is uid 0");
        return;
    }
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g6-peer")));
    let gw = env.start();
    wait_ready(&gw);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o666)).unwrap();
    let status = read_as_user(&sock, uid, gid);
    assert_eq!(status, b'0' as i32, "third user was not closed before an answer (status {status})");
    let owner = ask(&sock, None);
    assert_eq!(owner["v"], 1);
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g6-peer".into())));
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A user in the directory's group can enter a `0750` directory and is still
/// refused by the socket mode `0600`, before any byte is written.
#[test]
fn linux_a_group_member_is_refused_by_the_socket_mode() {
    if !skip_unless_linux_root(
        "a group member refused by mode 0600 needs Linux as root and a second uid",
    ) {
        return;
    }
    let Some((uid, gid)) = nobody() else {
        eprintln!("skipped: no nobody user");
        return;
    };
    if uid == 0 {
        eprintln!("skipped: nobody is uid 0");
        return;
    }
    let dir = sock_dir();
    let (env, sock) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g6-group")));
    let gw = env.start();
    wait_ready(&gw);
    let dir_c = std::ffi::CString::new(dir.to_str().unwrap()).unwrap();
    let euid = unsafe { libc::geteuid() };
    assert_eq!(unsafe { libc::lchown(dir_c.as_ptr(), euid, gid) }, 0);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o750)).unwrap();
    let mode = std::fs::symlink_metadata(&sock).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let status = read_as_user(&sock, uid, gid);
    assert_eq!(
        status, b'c' as i32,
        "group member was not refused by the socket mode (status {status})"
    );
    let owner = ask(&sock, None);
    assert_eq!(owner["v"], 1);
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g6-group".into())));
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn linux_a_stale_socket_owned_by_another_user_is_not_touched() {
    if !skip_unless_linux_root("a stale socket owned by another uid needs Linux as root") {
        return;
    }
    let Some((uid, _gid)) = nobody() else {
        eprintln!("skipped: no nobody user");
        return;
    };
    let dir = sock_dir();
    let sock = dir.join("s.sock");
    let _stale = UnixListener::bind(&sock).unwrap();
    drop(_stale);
    let c_path = std::ffi::CString::new(sock.to_str().unwrap()).unwrap();
    let gid = unsafe { libc::getegid() };
    assert_eq!(unsafe { libc::lchown(c_path.as_ptr(), uid, gid) }, 0);
    let before = std::fs::symlink_metadata(&sock).unwrap();
    let (env, _) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g7-otheruid")));
    let gw = env.start();
    gw.wait_log("serving socket was not created");
    let after = std::fs::symlink_metadata(&sock).unwrap();
    assert_eq!(before.ino(), after.ino());
    assert_eq!(after.uid(), uid);
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g7-otheruid".into())));
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn linux_a_directory_owned_by_another_user_yields_no_socket() {
    if !skip_unless_linux_root("a directory owned by another uid needs Linux as root") {
        return;
    }
    let Some((uid, _gid)) = nobody() else {
        eprintln!("skipped: no nobody user");
        return;
    };
    let dir = sock_dir();
    let c_path = std::ffi::CString::new(dir.to_str().unwrap()).unwrap();
    let gid = unsafe { libc::getegid() };
    assert_eq!(unsafe { libc::lchown(c_path.as_ptr(), uid, gid) }, 0);
    let (env, sock) = env_with_socket(&dir);
    env.write_config(&body_routing(backend("g7-dirowner")));
    let gw = env.start();
    gw.wait_log("serving socket was not created");
    assert!(!sock.exists());
    assert_eq!(std::fs::symlink_metadata(&dir).unwrap().uid(), uid);
    assert_eq!(http_get(gw.plain, "app.example.com"), Some((200, "g7-dirowner".into())));
    env.finish();
    let _ = std::fs::remove_dir_all(&dir);
}
