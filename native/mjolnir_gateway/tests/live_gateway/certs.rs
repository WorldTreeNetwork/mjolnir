//! Requested names, the store's records, the issuer policy of the base
//! configuration, and the `certificates` answer (`add-one-certificate-store`).

use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use mjolnir_gateway::store::StoreLock;
use serde_json::{json, Value};

use super::more::{
    attempt, attempt_path, cert_entry, node_id, now_unix, reload, wall, write_dropin,
};
use super::serving::{
    ask, ask_line_as, error_of, give_socket, proxied, raw, root_and_nobody, sock_dir, until_closed,
    wait_ready, Dir, THIRD,
};
use super::*;

const S1: &str = "s1.example.com";
const S2: &str = "s2.example.com";
const S3: &str = "s3.example.com";

/// An environment whose gateway has a serving socket.
fn shop() -> (Env, PathBuf, Dir) {
    let dir = sock_dir();
    let mut env = Env::new();
    env.timing.pass = ONE_PASS;
    std::fs::create_dir(webroot(&env)).unwrap();
    env.extra_env.push((
        "MJOLNIR_HTTP01_DIR".into(),
        webroot(&env).display().to_string(),
    ));
    let sock = give_socket(&mut env, &dir);
    (env, sock, dir)
}

/// Where the old path puts its challenge files.
fn webroot(env: &Env) -> PathBuf {
    env.dir().join("http-01")
}

/// A gateway that answers on its serving socket.
fn start(env: &Env) -> Gw {
    let gw = env.start();
    wait_ready(&gw);
    gw
}

/// `example.com` with this `certificates` value, `inner` and ACME.
fn site(env: &Env, certificates: &str, inner: &str, acme: &str) -> String {
    format!(
        "{}certificates = \"{certificates}\"\n{inner}{}",
        domain("example.com", "none", Some(false)),
        env.acme(acme)
    )
}

/// The base configuration orders nothing by itself.
fn only_requests(env: &Env) -> String {
    site(env, "none", "", "")
}

fn report(sock: &Path, host: Option<&str>) -> Value {
    let mut request = json!({"v": 1, "op": "certificates"});
    if let Some(host) = host {
        request["host"] = json!(host);
    }
    let line = raw(sock, format!("{request}\n").as_bytes());
    let answer: Value = serde_json::from_slice(&line).unwrap();
    assert!(answer.get("error").is_none(), "{answer}");
    answer
}

/// The `wanted` entry of a name, null without one.
fn wanted(sock: &Path, name: &str) -> Value {
    report(sock, Some(name))["wanted"][0].clone()
}

fn wait_state(gw: &Gw, sock: &Path, name: &str, state: &str) -> Value {
    let mut last = Value::Null;
    let ok = eventually(WAIT, || {
        last = wanted(sock, name);
        last["state"] == state
    });
    assert!(ok, "{name} is not {state}: {last}\n{}", gw.log());
    last
}

/// Wait until the name's last attempt is over, and return it.
fn wait_attempt(gw: &Gw, sock: &Path, name: &str, state: &str) -> Value {
    let mut last = Value::Null;
    let ok = eventually(WAIT, || {
        last = wanted(sock, name)["last_attempt"].clone();
        last["state"] == state
    });
    assert!(ok, "{name} has no {state} attempt: {last}\n{}", gw.log());
    last
}

fn handovers(gw: &Gw) -> Vec<String> {
    gw.log()
        .lines()
        .filter(|line| line.contains("requests.in_force"))
        .map(str::to_owned)
        .collect()
}

/// A reload that has reached the issuer.
fn reload_all(gw: &Gw) {
    let before = handovers(gw).len();
    gw.hup();
    assert!(
        eventually(WAIT, || handovers(gw).len() > before),
        "nothing was handed over\n{}",
        gw.log()
    );
}

fn authority(env: &Env, name: &str) -> Option<String> {
    std::fs::read_to_string(name_dir(&env.state(), name).join("authority")).ok()
}

fn own(env: &Env, name: &str, word: &str) {
    let dir = name_dir(&env.state(), name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("authority"), format!("{word}\n")).unwrap();
}

/// A certificate in its renewal lead.
fn seed_due(env: &Env, name: &str, word: &str) -> Made {
    let made = seed_bundle(&env.state(), name, days(-80), days(10));
    own(env, name, word);
    made
}

fn bundle(env: &Env, name: &str) -> Vec<u8> {
    std::fs::read(bundle_path(&env.state(), name)).unwrap()
}

fn provenance(env: &Env, name: &str) -> Value {
    let path = name_dir(&env.state(), name).join("provenance.json");
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// End the wait of a name, as time would.
fn end_wait(env: &Env, name: &str) {
    std::fs::remove_file(attempt_path(env, name)).unwrap();
}

fn orders(env: &Env) -> Vec<String> {
    env.world
        .events()
        .into_iter()
        .filter_map(|ev| match ev {
            Ev::NewOrder(name) => Some(name),
            _ => None,
        })
        .collect()
}

fn cloudflare_calls(env: &Env) -> usize {
    env.world.count(|ev| {
        matches!(
            ev,
            Ev::Zone { .. } | Ev::TxtCreate { .. } | Ev::TxtDelete { .. }
        )
    })
}

/// Every file below `root` with its bytes. Something that is not a file or a
/// directory has none.
fn tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut left = vec![root.to_path_buf()];
    while let Some(dir) = left.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let kind = path.symlink_metadata().unwrap().file_type();
            if kind.is_dir() {
                out.insert(path.clone(), b"directory".to_vec());
                left.push(path);
            } else if kind.is_file() {
                out.insert(path.clone(), std::fs::read(&path).unwrap());
            } else {
                out.insert(path, Vec::new());
            }
        }
    }
    out
}

/// The files the operator and the controller own.
fn configuration(env: &Env) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = tree(env.dir());
    files.retain(|path, _| {
        let rest = path.strip_prefix(env.dir()).unwrap();
        rest.starts_with("gateway.d")
            || rest == Path::new("gateway.toml")
            || rest == Path::new("cert-requests.json")
    });
    files
}

fn lock(env: &Env) -> StoreLock {
    let root = env.state().join("acme");
    wait_for(WAIT, || StoreLock::try_take(&root).unwrap()).expect("the store lock")
}

fn authority_set(env: &Env, name: &str, word: &str) -> std::process::Output {
    env.run(&["cert", "authority", "set", name, word])
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Rows of `config check --json`, by name.
fn rows(check: &Value) -> BTreeMap<String, Value> {
    check["certificates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["name"].as_str().unwrap().to_owned(), row.clone()))
        .collect()
}

// ── One requested name ───────────────────────────────────────────────────────

#[test]
fn tg01_a_requested_name_is_issued_stored_and_served() {
    let (env, sock, _dir) = shop();
    env.world.allow_orders(S1, 1);
    write_dropin(&env, "a.toml", "# nothing\n");
    env.write_config(&only_requests(&env));
    env.request(&[S1]);
    let before = configuration(&env);
    let gw = start(&env);
    let leaf = issued(&env, S1, 1);
    served(&gw, S1, &leaf);
    assert_eq!(authority(&env, S1).as_deref(), Some("request\n"));
    let kept = provenance(&env, S1);
    assert_eq!(kept["leaves"].as_array().unwrap().len(), 1);
    assert_eq!(kept["leaves"][0]["sha256"], fingerprint(&leaf));
    assert_eq!(kept["leaves"][0]["by"], "request");
    let own = mjolnir_gateway::catalog::material_from_pem(&bundle(&env, S1), None).unwrap();
    assert_eq!(own.sha256, fingerprint(&leaf), "the bundle on disk");
    assert_eq!(configuration(&env), before);
    // It was the HTTP-01 answer that the CA accepted.
    let fetched = env
        .world
        .count(|ev| matches!(ev, Ev::Fetched { name, status: 200, .. } if name == S1));
    assert_eq!(fetched, 1);
    let entry = wait_state(&gw, &sock, S1, "ok");
    assert_eq!(entry["declared_by"], "request");
    assert!(!attempt_path(&env, S1).exists());
    env.finish();
}

#[test]
fn tg02_a_renewal_writes_in_its_own_directory_only() {
    let (env, _sock, _dir) = shop();
    env.world.allow_orders(S1, 2);
    seed_bundle(&env.state(), S2, days(-1), days(80));
    write_dropin(&env, "a.toml", "# nothing\n");
    env.write_config(&only_requests(&env));
    env.request(&[S1]);
    let gw = start(&env);
    let first = issued(&env, S1, 1);
    served(&gw, S1, &first);
    gw.wait_log("certificate stored");
    let config = configuration(&env);
    let state = tree(&env.state());
    // The stored one is in its lead now, as after two months.
    seed_bundle(&env.state(), S1, days(-85), days(5));
    reload_all(&gw);
    let leaf = issued(&env, S1, 2);
    served(&gw, S1, &leaf);
    assert_eq!(configuration(&env), config);
    let after = tree(&env.state());
    let own = name_dir(&env.state(), S1);
    let account = env.state().join("acme/account.json");
    let mut changed = Vec::new();
    for path in state.keys().chain(after.keys()) {
        if state.get(path) != after.get(path) && !path.starts_with(&own) && *path != account {
            changed.push(path.clone());
        }
    }
    assert!(changed.is_empty(), "{changed:?}");
    assert!(after.contains_key(&env.state().join("acme/store.lock")));
    assert_ne!(
        state[&own.join("bundle.pem")],
        after[&own.join("bundle.pem")]
    );
    env.finish();
}

#[test]
fn tg03_a_refused_renewal_leaves_the_certificate_in_place() {
    let (env, sock, _dir) = shop();
    env.world.allow_orders(S1, 1);
    env.world.refuse_validation(S1, "unauthorized");
    let old = seed_due(&env, S1, "request");
    let bytes = bundle(&env, S1);
    env.write_config(&only_requests(&env));
    env.request(&[S1]);
    let gw = start(&env);
    let last = wait_attempt(&gw, &sock, S1, "failed");
    assert_eq!(last["kind"], "validation");
    assert_eq!(tls_fp(gw.tls, S1), Ok(fingerprint(&old.der)));
    assert_eq!(bundle(&env, S1), bytes);
    let (next, backoff) = attempt(&env, S1).expect("an attempt record");
    assert!(backoff >= 3600 && next >= now_unix() + 3_500, "{next}");
    let entry = wait_state(&gw, &sock, S1, "waiting");
    assert_eq!(entry["next_permitted_unix"], next);
    env.finish();
}

#[test]
fn tg04_one_refused_name_does_not_stop_the_next_two() {
    let (env, sock, _dir) = shop();
    for (name, left) in [(S1, 5), (S2, 6), (S3, 7)] {
        env.world.allow_orders(name, 1);
        seed_bundle(&env.state(), name, days(-80), days(left));
        own(&env, name, "request");
    }
    env.world.set_order_error(S1, 400, None);
    env.write_config(&only_requests(&env));
    env.request(&[S1, S2, S3]);
    let gw = start(&env);
    for name in [S2, S3] {
        let leaf = issued(&env, name, 1);
        served(&gw, name, &leaf);
    }
    assert_eq!(orders(&env), [S1, S2, S3]);
    // A reload starts another pass, and the first still waits.
    reload_all(&gw);
    settle(&env);
    assert_eq!(orders(&env).len(), 3);
    assert_eq!(wanted(&sock, S1)["state"], "waiting");
    env.finish();
}

// ── Which names a request may take ───────────────────────────────────────────

#[test]
fn tg05_a_request_takes_no_name_the_base_configuration_has() {
    // With the pin, and without it.
    for pinned_run in [true, false] {
        let (env, sock, _dir) = shop();
        env.world.allow_accounts(0);
        let app = backend("site");
        let made = self_signed(&["c.example.com"], days(-1), days(80));
        for name in ["example.com", "p.example.com", "r.example.com"] {
            seed_bundle(&env.state(), name, days(-1), days(80));
        }
        let inner = format!(
            "{}{}{}{}",
            route("example.com", "p", app),
            route("example.com", "r", app),
            // Its certificate is the [[cert]] below, although the apex says
            // dns-01.
            route("example.com", "c", app),
            cert_entry(&env, "c.example.com", &made.cert_pem, &made.key_pem),
        );
        let pin = if pinned_run {
            pinned(&["p.example.com"])
        } else {
            String::new()
        };
        env.write_config(&site(&env, "dns-01", &inner, &pin));
        env.request(&["p.example.com", "r.example.com", "c.example.com"]);
        let names = tree(&env.state().join("acme/names"));
        let gw = start(&env);
        wait_ready(&gw);
        reload_all(&gw);
        settle(&env);
        assert_eq!(orders(&env), Vec::<String>::new());
        assert_eq!(cloudflare_calls(&env), 0);
        assert_eq!(tree(&env.state().join("acme/names")), names);
        assert_eq!(wanted(&sock, "c.example.com")["state"], "manual");
        let r = wanted(&sock, "r.example.com");
        if pinned_run {
            assert_eq!(r["state"], "reserved");
        } else {
            assert_eq!(r["issuer"], "dns-01");
        }
        assert_eq!(wanted(&sock, "p.example.com")["issuer"], "dns-01");
        env.finish();
    }
}

#[test]
fn tg06_a_row_that_is_no_hostname_is_skipped_and_makes_no_path() {
    let (env, sock, _dir) = shop();
    env.world.allow_orders(S1, 1);
    env.write_config(&only_requests(&env));
    let long = format!("{}.example.com", "a".repeat(288));
    assert_eq!(long.len(), 300);
    let bad = [
        "../x",
        "a/b",
        "UPPER.example.com",
        "*.example.com",
        "a.example.com.",
        &long,
        "a..example.com",
    ];
    let mut all = bad.to_vec();
    all.insert(3, S1);
    env.request(&all);
    let gw = start(&env);
    let leaf = issued(&env, S1, 1);
    served(&gw, S1, &leaf);
    let in_force = report(&sock, None)["requests"]["in_force"].clone();
    assert_eq!(in_force["count"], 1);
    assert_eq!(in_force["skipped"], bad.len());
    let made: Vec<_> = std::fs::read_dir(env.state().join("acme/names"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(made, [S1]);
    assert!(!env.state().join("acme/x").exists());
    env.finish();
}

#[test]
fn tg07_a_file_that_is_refused_keeps_the_list_before_it() {
    let (env, sock, _dir) = shop();
    env.world.allow_accounts(0);
    seed_bundle(&env.state(), S1, days(-1), days(80));
    own(&env, S1, "request");
    env.write_config(&only_requests(&env));
    let digest = env.request(&[S1]);
    let gw = start(&env);
    let path = env.requests_path();
    let clear = || {
        if path.is_dir() {
            std::fs::remove_dir(&path).unwrap();
        } else {
            std::fs::remove_file(&path).unwrap();
        }
    };
    let expect = |kind: &str, sha256: Value| {
        reload_all(&gw);
        let answer = report(&sock, Some(S1));
        assert_eq!(
            answer["requests"]["last_read"],
            json!({"result": "refused", "kind": kind, "sha256": sha256})
        );
        assert_eq!(answer["requests"]["in_force"]["sha256"], digest);
        assert_eq!(answer["requests"]["in_force"]["count"], 1);
        assert_eq!(answer["wanted"][0]["declared_by"], "request", "{kind}");
    };
    let sha = env.write_requests(br#"{"version":2,"names":[]}"#);
    expect("version", json!(sha));
    let sha = env.write_requests(b"{");
    expect("parse", json!(sha));
    env.write_requests(&vec![b' '; 1_048_577]);
    expect("too_large", Value::Null);
    clear();
    std::fs::create_dir(&path).unwrap();
    expect("not_regular", Value::Null);
    clear();
    let fifo = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    expect("not_regular", Value::Null);
    clear();
    // Somebody else could have written it.
    let doc = br#"{"version":1,"names":[]}"#;
    env.write_requests(doc);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o666)).unwrap();
    expect("io", Value::Null);
    clear();
    // A link that leads nowhere is not a file that is missing.
    let elsewhere = env.dir().join("elsewhere.json");
    std::os::unix::fs::symlink(&elsewhere, &path).unwrap();
    expect("not_regular", Value::Null);
    std::fs::write(&elsewhere, doc).unwrap();
    expect("not_regular", Value::Null);
    clear();
    env.finish();
}

/// The file on disk is spoiled while the certificate that was in it is served,
/// and the CA answers with one that ends sooner.
#[test]
fn tg03_a_served_certificate_outlives_its_file_and_a_worse_answer() {
    for pin in [true, false] {
        let (env, sock, _dir) = shop();
        let leaf = |left| Leaf {
            not_before: days(-1),
            not_after: days(left),
            ..Leaf::default()
        };
        env.world.allow_orders(S1, 3);
        env.world.set_leaf(S1, leaf(5));
        env.world.hold(Stage::CertFetch, S1);
        let old = seed_due(&env, S1, if pin { "dns-01" } else { "request" });
        env.write_config(&if pin {
            site(&env, "none", "", &pinned(&[S1]))
        } else {
            only_requests(&env)
        });
        env.request(if pin { &[] } else { &[S1] });
        let gw = start(&env);
        env.world.wait_held(Stage::CertFetch, S1);
        // Larger than is read: at a reload, and at the commit.
        let spoiled = vec![b'\n'; 1024 * 1024 + 1];
        std::fs::write(bundle_path(&env.state(), S1), &spoiled).unwrap();
        reload_all(&gw);
        assert_eq!(tls_fp(gw.tls, S1), Ok(fingerprint(&old.der)));
        env.world.release(Stage::CertFetch, S1);
        let last = wait_attempt(&gw, &sock, S1, "failed");
        assert_eq!(last["kind"], "store");
        assert_eq!(bundle(&env, S1), spoiled);
        assert_eq!(tls_fp(gw.tls, S1), Ok(fingerprint(&old.der)));
        // It is due still, so the name is ordered when its wait is over.
        env.world.set_leaf(S1, leaf(80));
        end_wait(&env, S1);
        reload_all(&gw);
        let new = issued(&env, S1, 2);
        served(&gw, S1, &new);
        wait_state(&gw, &sock, S1, "ok");
        env.finish();
    }
}

/// The record of what produced it cannot be written, and the bundle could be.
#[test]
fn tg19_what_is_said_about_a_certificate_is_what_a_restart_says() {
    let (env, sock, _dir) = shop();
    env.world.allow_orders(S1, 2);
    env.world.hold(Stage::CertFetch, S1);
    let old = seed_due(&env, S1, "request");
    env.write_config(&only_requests(&env));
    env.request(&[S1]);
    let mut gw = start(&env);
    env.world.wait_held(Stage::CertFetch, S1);
    let record = name_dir(&env.state(), S1).join("provenance.json");
    std::fs::create_dir(&record).unwrap();
    env.world.release(Stage::CertFetch, S1);
    let last = wait_attempt(&gw, &sock, S1, "failed");
    assert_eq!(last["kind"], "store");
    let said = |sock: &Path| {
        let one = report(sock, Some(S1))["certificates"][0].clone();
        (one["sha256"].clone(), one["produced_by"].clone())
    };
    let before = said(&sock);
    assert_eq!(before, (json!(fingerprint(&old.der)), json!("unknown")));
    gw.kill();
    let mut gw = start(&env);
    assert_eq!(said(&sock), before);
    std::fs::remove_dir(&record).unwrap();
    end_wait(&env, S1);
    reload_all(&gw);
    let new = issued(&env, S1, 2);
    served(&gw, S1, &new);
    let now = said(&sock);
    assert_eq!(now, (json!(fingerprint(&new)), json!("request")));
    gw.kill();
    let _gw = start(&env);
    assert_eq!(said(&sock), now);
    env.finish();
}

/// The CA's headers arrive and the rest of its answer does not, until the turn
/// is over.
#[test]
fn tg59_a_retry_after_is_kept_when_its_answer_never_ends() {
    let (mut env, sock, _dir) = shop();
    env.timing.budget = 3_000;
    env.timing.http = 60_000;
    env.world.allow_orders(S1, 1);
    env.world.set_order_error(S1, 429, Some("10800"));
    env.world.stall_errors(true);
    env.write_config(&only_requests(&env));
    env.request(&[S1]);
    let gw = start(&env);
    let last = wait_attempt(&gw, &sock, S1, "failed");
    assert_eq!(last["kind"], "timeout");
    let near = |until: u64| {
        let now = now_unix();
        (now + 10_700..=now + 10_801).contains(&until)
    };
    let (until, _) = attempt(&env, S1).unwrap();
    assert!(near(until), "{until}, now {}", now_unix());
    drop(gw);

    // The headers come late, and the wait counts from there.
    env.world.stall_errors(false);
    env.world.allow_orders(S3, 1);
    env.world.set_order_error(S3, 429, Some("10800"));
    env.world.hold(Stage::NewOrder, S3);
    env.request(&[S3]);
    let gw = start(&env);
    env.world.wait_held(Stage::NewOrder, S3);
    std::thread::sleep(Duration::from_millis(1_500));
    let sent = wall();
    env.world.release(Stage::NewOrder, S3);
    wait_attempt(&gw, &sock, S3, "failed");
    let seen = wall();
    let (until, _) = attempt(&env, S3).unwrap();
    assert!(until as f64 >= sent + 10_800.0, "{until}, sent at {sent}");
    assert!((until as f64) < seen + 10_801.0, "{until}, seen at {seen}");
    drop(gw);
    env.world.stall_errors(true);

    env.world.set_account_error(Some((429, Some("10800"))));
    env.world.allow_accounts(2);
    std::fs::remove_file(env.state().join("acme/account.json")).unwrap();
    env.request(&[S2]);
    let _gw = start(&env);
    let mut account = Value::Null;
    assert!(eventually(WAIT, || {
        account = report(&sock, None)["issuer"]["account"].clone();
        account["state"] == "waiting"
    }));
    assert_eq!(account["kind"], "timeout");
    assert!(near(account["until_unix"].as_u64().unwrap()), "{account}");
    env.world.stall_errors(false);
    env.finish();
}

/// A turn is prepared for the base configuration, and the order is made for
/// the request that is left when the base stops declaring the name.
#[test]
fn tg72_an_order_is_seen_as_the_request_it_was_made_for() {
    let (env, sock, _dir) = shop();
    let name = "example.com";
    env.world.allow_orders(name, 1);
    env.world.hold(Stage::Account, "");
    env.world.hold(Stage::CertFetch, name);
    seed_due(&env, name, "request");
    let kept = bundle(&env, name);
    env.write_config(&site(&env, "http-01", "", ""));
    env.request(&[name]);
    let gw = start(&env);
    env.world.wait_held(Stage::Account, "");
    assert_eq!(wanted(&sock, name)["declared_by"], "domain");
    let without = format!(
        "{}certificates = \"none\"\n{}",
        domain("other.example", "none", Some(false)),
        env.acme("")
    );
    env.write_config(&without);
    reload_all(&gw);
    env.world.release(Stage::Account, "");
    env.world.wait_held(Stage::CertFetch, name);
    let open = |when: &str| {
        let row = wanted(&sock, name);
        assert_eq!(row["state"], "running", "{when}: {row}");
        assert_eq!(row["declared_by"], "request", "{when}: {row}");
    };
    open("the order is open");
    let digest = env.request(&[]);
    reload_all(&gw);
    let requests = report(&sock, None)["requests"]["in_force"].clone();
    assert_eq!(requests["sha256"], digest);
    open("the request is withdrawn");
    env.world.release(Stage::CertFetch, name);
    gw.wait_log("superseded");
    assert!(eventually(WAIT, || wanted(&sock, name) == Value::Null));
    assert_eq!(bundle(&env, name), kept);
    env.finish();
}

/// The other way round: the turn was begun for the request, and the base
/// configuration declares the name while the account is opened. The order is
/// the base configuration's, in a turn of its own, and it shows as running
/// after both declarations are gone, until it ends.
#[test]
fn tg72_a_turn_for_a_request_ends_when_the_configuration_takes_the_name() {
    let (mut env, sock, _dir) = shop();
    env = env.with_issue_gate();
    let name = "example.com";
    env.world.allow_orders(name, 1);
    env.world.hold(Stage::Account, "");
    env.world.hold(Stage::CertFetch, name);
    seed_due(&env, name, "request");
    let kept = bundle(&env, name);
    let without = format!(
        "{}certificates = \"none\"\n{}",
        domain("other.example", "none", Some(false)),
        env.acme("")
    );
    env.write_config(&without);
    env.request(&[name]);
    let gw = start(&env);
    env.world.wait_held(Stage::Account, "");
    env.issue_gate().hold("turn:began");
    env.write_config(&site(&env, "http-01", "", ""));
    reload_all(&gw);
    let row = wanted(&sock, name);
    assert_eq!(row["state"], "running", "{row}");
    assert_eq!(row["declared_by"], "request", "{row}");
    env.world.release(Stage::Account, "");
    // The request's turn is over, and it ordered and claimed nothing. The next
    // one is the base configuration's from its beginning.
    env.issue_gate().wait_at("turn:began");
    let row = wanted(&sock, name);
    assert_eq!(row["state"], "running", "{row}");
    assert_eq!(row["declared_by"], "domain", "{row}");
    assert_eq!(orders(&env).len(), 0);
    assert_eq!(attempt(&env, name), None);
    assert_eq!(authority(&env, name).as_deref(), Some("request\n"));
    env.issue_gate().pass("turn:began");
    env.world.wait_held(Stage::CertFetch, name);
    let open = |when: &str| {
        let row = wanted(&sock, name);
        assert_eq!(row["state"], "running", "{when}: {row}");
        assert_eq!(row["declared_by"], "domain", "{when}: {row}");
    };
    open("the order is open");
    env.write_config(&without);
    let digest = env.request(&[]);
    reload_all(&gw);
    let requests = report(&sock, None)["requests"]["in_force"].clone();
    assert_eq!(requests["sha256"], digest);
    open("nothing declares the name");
    env.world.release(Stage::CertFetch, name);
    gw.wait_log("superseded");
    assert!(eventually(WAIT, || wanted(&sock, name) == Value::Null));
    assert_eq!(bundle(&env, name), kept);

    // The configuration declares it again, and no turn is going on.
    let made = seed_due(&env, name, "request");
    drop(made);
    seed_bundle(&env.state(), name, days(-1), days(80));
    env.write_config(&site(&env, "http-01", "", ""));
    reload_all(&gw);
    let row = wait_state(&gw, &sock, name, "transfer_pending");
    assert_eq!(row["declared_by"], "domain", "{row}");
    env.finish();
}

/// The issuer is held between its choice of a name and the begin of the turn,
/// and another configuration is handed over.
#[test]
fn tg78_a_choice_made_before_a_hand_over_begins_nothing() {
    let name = "example.com";
    let chosen = |env: &Env| {
        let seen = env.issue_gate().seen();
        seen.iter().filter(|step| *step == "turn:chosen").count()
    };
    let untouched = |env: &Env, sock: &Path| {
        assert_eq!(env.world.events(), Vec::<Ev>::new());
        assert_eq!(attempt(env, name), None);
        assert_eq!(report(sock, None)["issuer"]["attempt_seq"], 0);
        let began = |step: &String| step == "turn:began";
        assert!(!env.issue_gate().seen().iter().any(began));
    };
    for next in ["requested", "withdrawn", "gone"] {
        let (mut env, sock, _dir) = shop();
        env = env.with_issue_gate();
        env.world.allow_orders(name, u32::from(next != "gone"));
        env.world.hold(Stage::CertFetch, name);
        env.write_config(&site(&env, "http-01", "", ""));
        env.request(&[name]);
        env.issue_gate().hold("turn:chosen");
        let gw = start(&env);
        env.issue_gate().wait_at("turn:chosen");
        if next == "gone" {
            env.write_config(&only_requests(&env).replace("example.com", "other.example"));
        }
        let digest = match next {
            "requested" => env.request(&[name]),
            _ => env.request(&[]),
        };
        reload_all(&gw);
        let force = report(&sock, None)["requests"]["in_force"].clone();
        assert_eq!(force["sha256"], digest);
        if next == "gone" {
            assert_eq!(wanted(&sock, name), Value::Null);
            env.issue_gate().pass("turn:chosen");
            settle(&env);
            assert_eq!(wanted(&sock, name), Value::Null);
            untouched(&env, &sock);
            env.finish();
            continue;
        }
        // The old choice goes on, and comes to nothing. The next one is held.
        env.issue_gate().release();
        assert!(eventually(WAIT, || chosen(&env) == 2), "{next}");
        untouched(&env, &sock);
        let row = wanted(&sock, name);
        assert_eq!(row["state"], "due", "{next}: {row}");
        assert_eq!(row["declared_by"], "domain", "{next}: {row}");
        assert_eq!(row["issuer"], "http-01", "{next}: {row}");
        env.issue_gate().pass("turn:chosen");
        env.world.wait_held(Stage::CertFetch, name);
        assert_eq!(wanted(&sock, name)["state"], "running", "{next}");
        env.world.release(Stage::CertFetch, name);
        issued(&env, name, 1);
        env.finish();
    }
}

/// The gateway starts on the files of a withdrawal, with the attempt record of
/// an order that an earlier process left behind.
#[test]
fn tg78_a_leftover_record_starts_nothing_after_a_restart() {
    let (mut env, sock, _dir) = shop();
    env.timing.pass = 200;
    let name = "example.com";
    env.write_config(&only_requests(&env).replace("example.com", "other.example"));
    let doc = json!({"version": 1, "write": "7".repeat(32), "names": [], "withdrawing": [name]});
    std::fs::write(env.requests_path(), doc.to_string()).unwrap();
    own(&env, name, "http-01");
    let until = now_unix() + 3;
    let record = json!({"next_permitted_unix": until, "backoff_secs": 3600});
    std::fs::write(attempt_path(&env, name), record.to_string()).unwrap();
    let gw = start(&env);
    assert_eq!(report(&sock, None)["requests"]["in_force"]["count"], 0);
    // Past the end of the wait, over several passes and a reload.
    while now_unix() <= until + 1 {
        assert_eq!(wanted(&sock, name), Value::Null);
        std::thread::sleep(Duration::from_millis(50));
    }
    reload_all(&gw);
    settle(&env);
    assert_eq!(wanted(&sock, name), Value::Null);
    assert_eq!(env.world.events(), Vec::<Ev>::new());
    assert_eq!(attempt(&env, name), Some((until, 3600)));
    env.finish();
}

/// The gate between the two reads of a load, for the split read of TR12: a
/// load that has the old base files hands over the new requests file.
#[test]
fn tg78_a_load_can_be_held_between_its_two_reads() {
    let (mut env, sock, _dir) = shop();
    env = env.with_gate();
    let name = "example.com";
    env.world.allow_orders(name, 1);
    env.write_config(&only_requests(&env));
    env.request(&[name]);
    let gw = start(&env);
    assert_eq!(wanted(&sock, name)["state"], "reserved");
    env.gate().hold("reload:base_read");
    let before = handovers(&gw).len();
    gw.hup();
    env.gate().wait_at("reload:base_read");
    env.write_config(&site(&env, "http-01", "", ""));
    let digest = env.request(&[]);
    env.gate().pass("reload:base_read");
    assert!(eventually(WAIT, || handovers(&gw).len() > before));
    let force = report(&sock, None)["requests"]["in_force"].clone();
    assert_eq!(force["sha256"], digest);
    assert_eq!(wanted(&sock, name)["state"], "reserved");
    settle(&env);
    assert_eq!(orders(&env).len(), 0);
    // The next load has the owner.
    reload_all(&gw);
    issued(&env, name, 1);
    env.finish();
}

/// A turn that sent nothing leaves `backoff_secs: 0`. A gateway that starts on
/// that record keeps its wait, and then orders with an hour to back off.
/// `MJOLNIR_TEST_SAVED_GATEWAY` names the binary a rollback restores; without
/// it the binary under test starts on its own record.
#[test]
fn tg54_a_gateway_starts_on_the_record_of_a_turn_that_sent_nothing() {
    let (mut env, sock, _dir) = shop();
    env = env.with_issue_gate();
    env.world.allow_any_order();
    env.write_config(&site(&env, "none", "", &pinned(&[S1])));
    env.issue_gate().hold("start:written");
    let mut gw = start(&env);
    // Each pause is longer than the record has allowed for since the last.
    for (nth, pause) in [1_300, 3_000, 5_000].into_iter().enumerate() {
        let came = || {
            let seen = env.issue_gate().seen();
            seen.iter().filter(|step| *step == "start:written").count() > nth
        };
        assert!(eventually(WAIT, came), "write {nth}");
        std::thread::sleep(Duration::from_millis(pause));
        env.issue_gate().release();
    }
    let last = wait_attempt(&gw, &sock, S1, "failed");
    assert_eq!(
        (&last["kind"], &last["seq"]),
        (&json!("store"), &Value::Null)
    );
    assert_eq!(orders(&env).len(), 0);
    gw.kill();
    let (until, backoff) = attempt(&env, S1).unwrap();
    assert_eq!(backoff, 0);
    let left = until - now_unix();
    assert!((3_500..=3_605).contains(&left), "{left}");

    let saved = std::env::var_os("MJOLNIR_TEST_SAVED_GATEWAY").map(PathBuf::from);
    println!("second gateway: {saved:?}");
    env.program = saved;
    env.issue_gate = None;
    env.world.set_order_error(S1, 400, None);
    let mut gw = env.start();
    settle(&env);
    assert_eq!(orders(&env).len(), 0, "the wait was not kept");
    assert_eq!(attempt(&env, S1), Some((until, 0)));
    gw.kill();
    // The wait is over, as time would have it.
    let over = json!({"next_permitted_unix": now_unix() - 1, "backoff_secs": 0});
    std::fs::write(attempt_path(&env, S1), over.to_string()).unwrap();
    let _gw = env.start();
    assert!(eventually(WAIT, || orders(&env).len() == 1));
    settle(&env);
    let (until, backoff) = attempt(&env, S1).unwrap();
    assert_eq!(backoff, 3_600);
    let left = until - now_unix();
    assert!((3_500..=3_605).contains(&left), "{left}");
    assert_eq!(orders(&env).len(), 1);
    env.finish();
}

#[test]
fn tg08_a_file_that_is_not_json_stops_neither_a_start_nor_a_reload() {
    let (env, sock, _dir) = shop();
    env.world.allow_accounts(0);
    for name in [S1, S2] {
        seed_bundle(&env.state(), name, days(-1), days(80));
        own(&env, name, "request");
    }
    let app = backend("tg08");
    env.write_config(&site(&env, "none", &route("example.com", "app", app), ""));
    let bad = env.write_requests(b"not json");
    let gw = start(&env);
    proxied(&gw, "tg08");
    let requests = |host| report(&sock, host)["requests"].clone();
    assert_eq!(
        requests(None),
        json!({
            "in_force": {"source": "none", "sha256": null, "count": 0, "skipped": 0, "over_limit": 0},
            "last_read": {"result": "refused", "kind": "parse", "sha256": bad},
        })
    );
    let good = env.request(&[S1]);
    // It is written a moment after the first route is live.
    assert!(eventually(WAIT, || gw.marker().is_some()));
    let marker = gw.marker();
    reload_all(&gw);
    assert_eq!(requests(None)["in_force"]["sha256"], good);
    assert_eq!(gw.marker(), marker, "the digest of the configuration");
    assert_eq!(gw.marker(), Some(gw.disk_marker()));

    // Bad again, with a new route in the same reload.
    env.write_requests(b"[");
    let more = format!(
        "{}{}",
        route("example.com", "app", app),
        route("example.com", "new", app)
    );
    env.write_config(&site(&env, "none", &more, ""));
    // The operator's certificate for it is not the subject here.
    reload_all(&gw);
    assert_eq!(requests(None)["in_force"]["sha256"], good);
    assert_eq!(
        http_get(gw.plain, "new.example.com"),
        Some((200, "tg08".into()))
    );
    assert_ne!(gw.marker(), marker);
    assert_eq!(gw.marker(), Some(gw.disk_marker()));

    // Rows of wrong types are skipped one by one.
    let mixed =
        json!({"version": 1, "names": [{"name": S1}, 7, {"name": 7}, {}, null, {"name": S2}]});
    let sha = env.write_requests(mixed.to_string().as_bytes());
    reload_all(&gw);
    assert_eq!(
        requests(None)["in_force"],
        json!({"source": "file", "sha256": sha, "count": 2, "skipped": 4, "over_limit": 0})
    );
    env.finish();
}

#[test]
fn tg09_an_http01_order_has_nothing_to_do_with_cloudflare() {
    let (env, sock, _dir) = shop();
    env.world.allow_orders(S1, 1);
    env.world.allow_orders(S2, 1);
    // A journal another run left behind would be replayed with a token.
    env.write_config(&only_requests(&env));
    env.request(&[S1]);
    let gw = start(&env);
    let leaf = issued(&env, S1, 1);
    served(&gw, S1, &leaf);
    assert_eq!(cloudflare_calls(&env), 0, "with a token present");
    drop(gw);

    let left = super::more::seed_journal(&env, "d.example.com", 1);
    std::fs::remove_file(env.dir().join("token")).unwrap();
    env.write_config(&site(&env, "none", "", &pinned(&["d.example.com"])));
    env.request(&[S1, S2]);
    let gw = start(&env);
    let leaf = issued(&env, S2, 1);
    served(&gw, S2, &leaf);
    wait_state(&gw, &sock, "d.example.com", "no_token");
    assert_eq!(cloudflare_calls(&env), 0, "with no token");
    assert_eq!(env.world.live_records(), left);

    // The token is back: the journal is replayed and the name looked up.
    env.world.allow_orders("d.example.com", 1);
    env.set_token("tok");
    reload_all(&gw);
    issued(&env, "d.example.com", 1);
    env.finish();
}

#[test]
fn tg10_a_block_or_a_held_record_stops_a_renewal_until_it_is_gone() {
    let (env, sock, _dir) = shop();
    env.world.allow_orders(S1, 1);
    env.world.allow_orders(S2, 1);
    seed_due(&env, S1, "request");
    seed_due(&env, S2, "http-01");
    let made = self_signed(&[S1], days(-1), days(80));
    let block = cert_entry(&env, S1, &made.cert_pem, &made.key_pem);
    env.write_config(&site(&env, "none", &block, ""));
    env.request(&[S1, S2]);
    let gw = start(&env);
    wait_state(&gw, &sock, S1, "manual");
    wait_state(&gw, &sock, S2, "held");
    reload_all(&gw);
    settle(&env);
    assert_eq!(orders(&env), Vec::<String>::new());
    assert_eq!(tls_fp(gw.tls, S1), Ok(fingerprint(&made.der)));

    env.write_config(&only_requests(&env));
    reload_all(&gw);
    let leaf = issued(&env, S1, 1);
    served(&gw, S1, &leaf);
    assert_eq!(orders(&env), [S1]);

    let set = authority_set(&env, S2, "request");
    assert!(set.status.success(), "{}", text(&set.stderr));
    reload_all(&gw);
    let leaf = issued(&env, S2, 1);
    served(&gw, S2, &leaf);
    env.finish();
}

#[test]
fn tg11_the_longer_apex_decides_for_a_name_both_yield() {
    let env = Env::new();
    let app = backend("tg11");
    let parent = |value: &str| {
        format!(
            "{}certificates = \"{value}\"\n",
            domain("example.com", "none", Some(false))
        )
    };
    let child = |value: &str| {
        format!(
            "{}certificates = \"{value}\"\n",
            domain("shop.example.com", "none", Some(false))
        )
    };
    let tie = route("example.com", "shop", app);
    for (blocks, issuer) in [
        (parent("dns-01") + &child("http-01"), json!("http-01")),
        (child("http-01") + &parent("dns-01"), json!("http-01")),
        (parent("http-01") + &child("dns-01"), json!("dns-01")),
        (child("none") + &parent("http-01"), Value::Null),
    ] {
        env.write_config(&format!("{blocks}{tie}{}", env.acme("")));
        let config = env.config_path();
        let out = env.run(&[
            "config",
            "check",
            "--json",
            "--config",
            config.to_str().unwrap(),
        ]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        let check: Value = serde_json::from_slice(&out.stdout).unwrap();
        let row = &rows(&check)["shop.example.com"];
        assert_eq!(row["issuer"], issuer, "{blocks}");
        assert_eq!(row["apex"], "shop.example.com");
        let warned = text(&out.stderr);
        assert!(
            warned.contains("WARN") && warned.contains("shop.example.com"),
            "no warning: {warned}"
        );
    }
    // The same value twice is no conflict.
    env.write_config(&format!(
        "{}{}{tie}{}",
        parent("http-01"),
        child("http-01"),
        env.acme("")
    ));
    let config = env.config_path();
    let out = env.run(&[
        "config",
        "check",
        "--json",
        "--config",
        config.to_str().unwrap(),
    ]);
    assert!(!text(&out.stderr).contains("WARN"), "{}", text(&out.stderr));
    env.finish();
}

#[test]
fn tg12_a_reserved_name_is_not_ordered_for_a_request() {
    let (env, sock, _dir) = shop();
    env.world.allow_orders(S3, 1);
    seed_bundle(&env.state(), "p.example.com", days(-1), days(80));
    let app = backend("tg12");
    let none = format!(
        "{}certificates = \"none\"\n",
        domain("other.example", "none", Some(false))
    );
    let inner = format!(
        "{}{none}{}",
        route("example.com", "left-out", app),
        route("other.example", "x", app)
    );
    env.write_config(&site(&env, "dns-01", &inner, &pinned(&["p.example.com"])));
    env.request(&["left-out.example.com", "x.other.example", S3]);
    let gw = start(&env);
    let leaf = issued(&env, S3, 1);
    served(&gw, S3, &leaf);
    settle(&env);
    assert_eq!(orders(&env), [S3]);
    let check = config_check(&env.config_path()).unwrap();
    for (name, reason) in [
        ("left-out.example.com", "not_in_pin"),
        ("x.other.example", "certificates_none"),
    ] {
        let entry = wanted(&sock, name);
        assert_eq!(entry["state"], "reserved", "{name}");
        assert_eq!(entry["issuer"], Value::Null);
        let row = &rows(&check)[name];
        assert_eq!(row["reason"], reason);
        assert_eq!(row["requested"], true);
        assert!(!name_dir(&env.state(), name).exists());
    }
    env.finish();
}

/// Twelve blocks, seven base routes, and the pin of six: production's shape.
fn production(env: &Env, pin: bool) -> String {
    let app: SocketAddr = "127.0.0.1:9".parse().unwrap();
    let mut body = String::new();
    body += &domain("w.example", "none", Some(true));
    body += &domain("vm.w.example", "iroh", None);
    body += &domain("sites.w.example", "sites", None);
    for i in 1..=8 {
        body += &domain(&format!("t{i}.example"), "none", Some(false));
        body += "certificates = \"http-01\"\n";
    }
    body += &domain("n.example", "none", Some(false));
    body += "certificates = \"none\"\n";
    for name in ["git", "api", "call", "media", "park"] {
        body += &route("w.example", name, app);
    }
    body += &route("t1.example", "www", app);
    body += &route("t2.example", "www", app);
    let six = if pin { pinned(&SIX) } else { String::new() };
    body + &env.acme(&six)
}

const SIX: [&str; 6] = [
    "w.example",
    "*.w.example",
    "vm.w.example",
    "*.vm.w.example",
    "sites.w.example",
    "*.sites.w.example",
];

#[test]
fn tg13_the_shape_of_production_with_and_without_its_pin() {
    let env = Env::new();
    let names = |check: &Value| -> Vec<String> {
        let mut names: Vec<String> = serde_json::from_value(check["names"].clone()).unwrap();
        names.sort();
        names
    };
    let mut want: Vec<String> = SIX.iter().map(|name| (*name).to_owned()).collect();
    want.sort();
    env.write_config(&production(&env, true));
    let check = config_check(&env.config_path()).unwrap();
    assert_eq!(names(&check), want);
    let with_pin = rows(&check);
    assert_eq!(with_pin.len(), 22);
    assert_eq!(with_pin["git.w.example"]["reason"], "not_in_pin");
    assert_eq!(with_pin["t1.example"]["issuer"], "http-01");
    assert_eq!(with_pin["t1.example"]["declared_by"], "domain");
    assert_eq!(with_pin["n.example"]["reason"], "certificates_none");
    assert!(SIX
        .iter()
        .all(|name| with_pin[*name]["declared_by"] == "pin"));

    env.write_config(&production(&env, false));
    let check = config_check(&env.config_path()).unwrap();
    for name in ["git", "api", "call", "media", "park"] {
        want.push(format!("{name}.w.example"));
    }
    want.sort();
    assert_eq!(names(&check), want);
    assert_eq!(rows(&check).len(), 22);

    // The value has no part in routing, and a wildcard needs DNS-01.
    env.write_config(&format!(
        "{}certificates = \"http-01\"\n{}",
        domain("example.com", "iroh", None),
        env.acme("")
    ));
    let check = config_check(&env.config_path()).unwrap();
    assert_eq!(names(&check), Vec::<String>::new());
    assert_eq!(
        rows(&check)["*.example.com"]["reason"],
        "wildcard_needs_dns01"
    );
    let config = env.config_path();
    let host = format!("{}.example.com", node_id());
    let out = env.run(&[
        "config",
        "classify",
        &host,
        "--config",
        config.to_str().unwrap(),
    ]);
    assert_eq!(text(&out.stdout), "iroh\n");
    env.finish();
}

#[test]
fn tg43_the_pin_is_the_whole_dns01_list() {
    let (env, sock, _dir) = shop();
    env.world.grant("tok", &["w.example"]);
    for name in SIX {
        env.world.allow_orders(name, 1);
    }
    // Not ordered here: they have what they need, or nothing may.
    let mut others = vec!["www.t1.example".to_owned(), "www.t2.example".to_owned()];
    others.extend((1..=8).map(|i| format!("t{i}.example")));
    for name in &others {
        seed_bundle(&env.state(), name, days(-1), days(80));
        own(&env, name, "http-01");
    }
    let made = self_signed(&["vm.w.example"], days(-1), days(80));
    let block = cert_entry(&env, "vm.w.example", &made.cert_pem, &made.key_pem);
    env.write_config(&(production(&env, true) + &block));
    let check = config_check(&env.config_path()).unwrap();
    assert_eq!(check["names"], json!(SIX), "a block takes no pinned name");
    let gw = start(&env);
    for name in SIX {
        issued(&env, name, 1);
        wait_state(&gw, &sock, name, "ok");
    }
    settle(&env);
    let mut ordered = orders(&env);
    ordered.sort();
    let mut want: Vec<&str> = SIX.to_vec();
    want.sort_unstable();
    assert_eq!(ordered, want);
    env.finish();
}

// ── The issuer of a name changes ─────────────────────────────────────────────

/// `example.com` itself is ordered under `from`, its value becomes `to` while
/// that order is open, the next order is `to`'s and is refused, and the value
/// goes back.
fn issuer_changes_during_an_order(from: &str, to: &str) {
    let name = "example.com";
    let (mut env, sock, _dir) = shop();
    env = env.with_issue_gate();
    env.world.allow_orders(name, 3);
    env.world.hold(Stage::CertFetch, name);
    let old = seed_due(&env, name, from);
    let bytes = bundle(&env, name);
    env.write_config(&site(&env, from, "", ""));
    let mut gw = start(&env);
    env.world.wait_held(Stage::CertFetch, name);
    let zones = |env: &Env| env.world.count(|ev| matches!(ev, Ev::Zone { .. }));
    let first = zones(&env);
    assert_eq!(first > 0, from == "dns-01");

    env.write_config(&site(&env, to, "", ""));
    reload_all(&gw);
    env.world.release(Stage::CertFetch, name);
    let last = wait_attempt(&gw, &sock, name, "superseded");
    assert_eq!(last["kind"], Value::Null);
    assert_eq!(bundle(&env, name), bytes, "it was not stored");
    let want = format!("{from}\n");
    assert_eq!(authority(&env, name), Some(want));
    // Its wait counts. The turn itself ends once its TXT record is gone.
    wait_state(&gw, &sock, name, "waiting");

    env.world.set_order_error(name, 400, None);
    end_wait(&env, name);
    reload_all(&gw);
    wait_attempt(&gw, &sock, name, "failed");
    assert_eq!(zones(&env) > first, to == "dns-01");
    gw.kill();
    gw = start(&env);
    assert_eq!(authority(&env, name), Some(format!("{to}\n")));
    assert_eq!(bundle(&env, name), bytes);
    assert_eq!(tls_fp(gw.tls, name), Ok(fingerprint(&old.der)));

    env.world.clear_order_error(name);
    env.write_config(&site(&env, from, "", ""));
    reload_all(&gw);
    settle(&env);
    assert_eq!(orders(&env).len(), 2, "it waits");
    end_wait(&env, name);
    reload_all(&gw);
    let leaf = issued(&env, name, 2);
    served(&gw, name, &leaf);
    assert_eq!(authority(&env, name), Some(format!("{from}\n")));
    env.finish();
}

#[test]
fn tg14_an_apex_goes_from_http01_to_dns01_during_an_order() {
    issuer_changes_during_an_order("http-01", "dns-01");
}

#[test]
fn tg15_an_apex_goes_from_dns01_to_http01_during_an_order() {
    issuer_changes_during_an_order("dns-01", "http-01");
}

#[test]
fn tg16_a_request_does_not_take_what_the_configuration_owned() {
    let (env, sock, _dir) = shop();
    env.write_config(&only_requests(&env));
    let made: Vec<Made> = [S1, S2, S3]
        .iter()
        .map(|name| {
            env.world.allow_orders(name, 1);
            env.world.set_order_error(name, 400, None);
            seed_bundle(&env.state(), name, days(-80), days(10))
        })
        .collect();
    own(&env, S1, "dns-01");
    own(&env, S2, "http-01");
    env.request(&[S1, S2, S3]);
    let before = tree(&env.state().join("acme/names"));
    let gw = start(&env);
    for name in [S1, S2, S3] {
        wait_state(&gw, &sock, name, "held");
    }
    reload_all(&gw);
    settle(&env);
    assert_eq!(orders(&env), Vec::<String>::new());
    assert_eq!(tree(&env.state().join("acme/names")), before);
    assert_eq!(wanted(&sock, S3)["authority"], "dns-01", "no record");

    for (name, was) in [(S1, "dns-01"), (S2, "http-01"), (S3, "dns-01")] {
        let set = authority_set(&env, name, "request");
        assert!(set.status.success(), "{}", text(&set.stderr));
        let said = text(&set.stdout);
        assert!(said.contains(&format!("{was} -> request")), "{said}");
        assert!(said.contains("systemctl reload mjolnir-gateway"), "{said}");
    }
    settle(&env);
    assert_eq!(orders(&env), Vec::<String>::new(), "`set` wakes nobody");
    reload_all(&gw);
    for (name, made) in [S1, S2, S3].iter().zip(&made) {
        let last = wait_attempt(&gw, &sock, name, "failed");
        assert_eq!(last["kind"], "rate_limited");
        assert_eq!(tls_fp(gw.tls, name), Ok(fingerprint(&made.der)));
    }
    env.finish();
}

#[test]
fn tg17_what_a_directory_says_about_its_owner() {
    let (env, sock, _dir) = shop();
    env.write_config(&only_requests(&env));
    // Unclaimed: an empty directory, and one with only an attempt record.
    for name in ["empty.example.com", "tried.example.com"] {
        std::fs::create_dir_all(name_dir(&env.state(), name)).unwrap();
        env.world.allow_orders(name, 1);
    }
    std::fs::write(
        attempt_path(&env, "tried.example.com"),
        r#"{"next_permitted_unix":1000,"backoff_secs":3600}"#,
    )
    .unwrap();
    // Blocked, each with a certificate that is due.
    let blocked = ["dir.example.com", "word.example.com", "long.example.com"];
    let made: Vec<Made> = blocked
        .iter()
        .map(|name| seed_bundle(&env.state(), name, days(-80), days(10)))
        .collect();
    let record = |name: &str| name_dir(&env.state(), name).join("authority");
    std::fs::create_dir(record(blocked[0])).unwrap();
    std::fs::write(record(blocked[1]), "adopted\n").unwrap();
    std::fs::write(record(blocked[2]), format!("request{}", " ".repeat(58))).unwrap();
    assert_eq!(std::fs::metadata(record(blocked[2])).unwrap().len(), 65);
    let mut requested = vec!["empty.example.com", "tried.example.com"];
    requested.extend(blocked);
    env.request(&requested);
    let gw = start(&env);
    for name in &requested[..2] {
        issued(&env, name, 1);
        wait_state(&gw, &sock, name, "ok");
        assert_eq!(authority(&env, name).as_deref(), Some("request\n"));
    }
    for (name, made) in blocked.iter().zip(&made) {
        let entry = wait_state(&gw, &sock, name, "blocked");
        assert_eq!(entry["authority"], Value::Null);
        assert_eq!(tls_fp(gw.tls, name), Ok(fingerprint(&made.der)));
    }
    settle(&env);
    assert_eq!(orders(&env).len(), 2);
    env.finish();
}

#[test]
fn tg17_a_kill_after_the_claim_leaves_the_owner_and_the_wait() {
    let (mut env, sock, _dir) = shop();
    env = env.with_issue_gate();
    env.world.allow_orders(S1, 2);
    env.world.hold(Stage::NewOrder, S1);
    env.write_config(&only_requests(&env));
    env.request(&[S1]);
    let began = wall();
    let mut gw = start(&env);
    env.world.wait_held(Stage::NewOrder, S1);
    let sent = wall();
    gw.kill();
    env.world.release(Stage::NewOrder, S1);
    assert_eq!(authority(&env, S1).as_deref(), Some("request\n"));
    assert!(!bundle_path(&env.state(), S1).exists());
    let (until, _) = attempt(&env, S1).unwrap();
    assert!(until as f64 >= began + 3_600.0, "{until}, began at {began}");
    assert!((until as f64) < sent + 3_610.0, "{until}, sent at {sent}");
    let gw = start(&env);
    wait_state(&gw, &sock, S1, "waiting");
    settle(&env);
    assert_eq!(orders(&env).len(), 1);
    end_wait(&env, S1);
    reload_all(&gw);
    issued(&env, S1, 1);
    wait_state(&gw, &sock, S1, "ok");
    env.finish();
}

/// Three seconds pass while the attempt record is written, or after that and
/// before the start is noted. The order is sent then, and the gateway is
/// killed with the order open: what a restart finds covers an hour from the
/// order, not from before the pause.
#[test]
fn tg17_a_kill_after_a_slow_record_leaves_an_hour_from_the_order() {
    // A request, and a name of the configuration under DNS-01.
    let cases = [true, false]
        .map(|requested| ["attempt:renamed", "start:written"].map(|step| (requested, step)));
    for (requested, step) in cases.into_iter().flatten() {
        let (mut env, _sock, _dir) = shop();
        env = env.with_issue_gate();
        env.world.allow_orders(S1, 1);
        env.world.hold(Stage::NewOrder, S1);
        env.issue_gate().hold(step);
        if requested {
            env.write_config(&only_requests(&env));
            env.request(&[S1]);
        } else {
            env.write_config(&site(&env, "none", "", &pinned(&[S1])));
        }
        let mut gw = start(&env);
        env.issue_gate().wait_at(step);
        std::thread::sleep(Duration::from_secs(3));
        env.issue_gate().pass(step);
        // The gateway is on its way again. The record has the three seconds on
        // top, so a test that is slow to read the clock here still passes.
        let start_at = wall();
        env.world.wait_held(Stage::NewOrder, S1);
        gw.kill();
        env.world.release(Stage::NewOrder, S1);
        let (until, backoff) = attempt(&env, S1).unwrap();
        assert!(
            until as f64 >= start_at + 3_600.0,
            "{step}: {until}, sent after {start_at}"
        );
        assert_eq!(backoff, 3_600);
        env.finish();
    }
}

#[test]
fn tg17_a_kill_between_the_directory_and_the_claim_leaves_it_unclaimed() {
    let (mut env, sock, _dir) = shop();
    env = env.with_issue_gate();
    env.world.allow_orders(S1, 1);
    env.issue_gate().hold("authority:directory");
    env.write_config(&only_requests(&env));
    env.request(&[S1]);
    let mut gw = start(&env);
    env.issue_gate().wait_at("authority:directory");
    gw.kill();
    env.issue_gate().pass("authority:directory");
    assert_eq!(tree(&name_dir(&env.state(), S1)).len(), 0);
    let gw = start(&env);
    issued(&env, S1, 1);
    wait_state(&gw, &sock, S1, "ok");
    assert_eq!(authority(&env, S1).as_deref(), Some("request\n"));
    env.finish();
}

// ── What produced a certificate ──────────────────────────────────────────────

/// The one catalog entry of a stored name.
fn stored(sock: &Path, name: &str) -> Value {
    let entries = report(sock, Some(name))["certificates"].clone();
    let found: Vec<&Value> = entries
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["source"] == "stored")
        .collect();
    assert_eq!(found.len(), 1, "{entries}");
    found[0].clone()
}

#[test]
fn tg19_provenance_belongs_to_the_leaf_and_survives_a_kill() {
    let (mut env, sock, _dir) = shop();
    env = env.with_issue_gate();
    let old = seed_due(&env, S1, "request");
    let record = json!({"v": 1, "leaves": [
        {"sha256": fingerprint(&old.der), "by": "http-01", "stored_unix": 1},
        {"sha256": "0".repeat(64), "by": "dns-01", "stored_unix": 2},
    ]});
    let path = name_dir(&env.state(), S1).join("provenance.json");
    std::fs::write(&path, record.to_string()).unwrap();
    // Two more that are only looked at.
    let adopted = seed_bundle(&env.state(), S2, days(-1), days(80));
    own(&env, S2, "request");
    std::fs::write(
        name_dir(&env.state(), S2).join("provenance.json"),
        json!({"v": 1, "leaves": [
            {"sha256": fingerprint(&adopted.der), "by": "adopted", "stored_unix": 1}
        ]})
        .to_string(),
    )
    .unwrap();
    seed_bundle(&env.state(), S3, days(-1), days(80));

    env.world.allow_orders(S1, 2);
    env.issue_gate().hold("commit:recorded");
    env.write_config(&only_requests(&env));
    env.request(&[S1, S2, S3]);
    let mut gw = start(&env);
    env.issue_gate().wait_at("commit:recorded");
    // The entry of the new leaf is on disk, and its bundle is not.
    let made = env.world.issued(S1)[0].clone();
    let both = provenance(&env, S1)["leaves"].clone();
    assert_eq!(both.as_array().unwrap().len(), 2);
    assert_eq!(both[0]["sha256"], fingerprint(&old.der));
    assert_eq!(both[1]["sha256"], fingerprint(&made));
    gw.kill();
    env.issue_gate().pass("commit:recorded");
    let gw = start(&env);
    assert_eq!(tls_fp(gw.tls, S1), Ok(fingerprint(&old.der)));
    assert_eq!(stored(&sock, S1)["produced_by"], "http-01");
    assert_eq!(stored(&sock, S2)["produced_by"], "adopted");
    assert_eq!(stored(&sock, S3)["produced_by"], "unknown");

    // The authority is another record.
    assert!(authority_set(&env, S2, "dns-01").status.success());
    reload_all(&gw);
    wait_state(&gw, &sock, S2, "held");
    let entry = stored(&sock, S2);
    assert_eq!(entry["authority"], "dns-01");
    assert_eq!(entry["produced_by"], "adopted");

    end_wait(&env, S1);
    reload_all(&gw);
    let leaf = issued(&env, S1, 2);
    served(&gw, S1, &leaf);
    let entry = stored(&sock, S1);
    assert_eq!(entry["produced_by"], "request");
    assert_eq!(entry["sha256"], fingerprint(&leaf));
    let kept = provenance(&env, S1)["leaves"].clone();
    assert_eq!(kept.as_array().unwrap().len(), 2, "{kept}");
    env.finish();
}

// ── The answer ───────────────────────────────────────────────────────────────

#[test]
fn tg34_an_entry_says_what_it_is_and_shows_no_key_and_no_path() {
    let (env, sock, _dir) = shop();
    env.world.allow_orders(S1, 1);
    let wild = self_signed(&["*.shop.example"], days(-1), days(80));
    let block = cert_entry(&env, "a.shop.example", &wild.cert_pem, &wild.key_pem);
    let combined = seed_combined(&env.state(), &["old.example.com"], days(60));
    env.write_config(&site(&env, "none", &block, ""));
    env.request(&[S1]);
    let gw = start(&env);
    let leaf = issued(&env, S1, 1);
    served(&gw, S1, &leaf);
    let answer = report(&sock, None);
    let entries = answer["certificates"].as_array().unwrap();
    assert_eq!(entries.len(), 3);
    let of = |source: &str| entries.iter().find(|e| e["source"] == source).unwrap();
    let own = mjolnir_gateway::catalog::material_from_pem(
        wild.cert_pem.as_bytes(),
        Some(wild.key_pem.as_bytes()),
    )
    .unwrap();
    assert_eq!(
        *of("cert"),
        json!({
            "host": "a.shop.example", "names": ["*.shop.example"], "more_names": false,
            "source": "cert", "selected": true, "authority": null, "produced_by": null,
            "not_before": mjolnir_gateway::store::unix_secs(own.not_before),
            "not_after": mjolnir_gateway::store::unix_secs(own.not_after),
            "sha256": fingerprint(&wild.der), "issuer_dn": "CN=rcgen self signed cert",
        })
    );
    let entry = of("stored");
    assert_eq!(entry["host"], S1);
    assert_eq!(entry["names"], json!([S1]));
    assert_eq!(entry["authority"], "request");
    assert_eq!(entry["produced_by"], "request");
    assert_eq!(entry["sha256"], fingerprint(&leaf));
    assert!(entry["issuer_dn"].as_str().unwrap().contains("Stand-in CA"));
    let entry = of("combined");
    assert_eq!(entry["host"], Value::Null);
    assert_eq!(entry["selected"], Value::Null);
    assert_eq!(entry["authority"], Value::Null);
    assert_eq!(entry["sha256"], fingerprint(&combined.der));
    let whole = answer.to_string();
    for word in [
        env.dir().to_str().unwrap(),
        "PRIVATE",
        ".pem",
        ".key",
        "key",
    ] {
        assert!(!whole.contains(word), "{word} in {whole}");
    }
    env.finish();
}

/// `host.served` for `name` against a handshake.
fn agrees(gw: &Gw, sock: &Path, name: &str, covered: bool, exact: bool) {
    let host = report(sock, Some(name))["host"].clone();
    assert_eq!(host["name"], name);
    assert_eq!(
        host["served"]["sha256"],
        tls_fp(gw.tls, name).unwrap(),
        "{name}"
    );
    assert_eq!(
        (&host["covered"], &host["exact"]),
        (&json!(covered), &json!(exact)),
        "{name}"
    );
}

#[test]
fn tg35_what_is_served_is_what_a_handshake_gets() {
    let (env, sock, _dir) = shop();
    let block = self_signed(&["b.example.com"], days(-1), days(80));
    let cert = cert_entry(&env, "b.example.com", &block.cert_pem, &block.key_pem);
    seed_bundle(&env.state(), S1, days(-1), days(80));
    seed_bundle(&env.state(), "*.shop.example", days(-1), days(80));
    seed_combined(&env.state(), &["old.example.com"], days(60));
    env.world.allow_accounts(0);
    let on = site(&env, "none", &cert, "");
    env.write_config(&on);
    let gw = start(&env);
    agrees(&gw, &sock, "b.example.com", true, true);
    agrees(&gw, &sock, S1, true, true);
    agrees(&gw, &sock, "x.shop.example", true, false);
    agrees(&gw, &sock, "nobody.test", false, false);
    drop(gw);

    // ACME off: the stored certificates are not in the catalog.
    let off = format!("{}{cert}", domain("example.com", "none", Some(false)));
    env.write_config(&off);
    let gw = start(&env);
    agrees(&gw, &sock, S1, false, false);
    let answer = report(&sock, None);
    for entry in answer["certificates"].as_array().unwrap() {
        assert_ne!(entry["source"], "stored");
    }
    assert_eq!(report(&sock, Some(S1))["certificates"], json!([]));
    drop(gw);

    let nothing = |sock: &Path, name: &str| {
        let host = report(sock, Some(name))["host"].clone();
        assert_eq!(host["served"], Value::Null, "{name}");
        assert_eq!(
            (&host["covered"], &host["exact"]),
            (&json!(false), &json!(false))
        );
    };
    // No TLS listener: the catalog has entries, and nobody is handed one.
    let text = env
        .config_text(&on)
        .replace("listen_tls = \"127.0.0.1:0\"\n", "");
    std::fs::write(env.config_path(), text).unwrap();
    let gw = start(&env);
    let answer = report(&sock, None);
    assert_eq!(answer["listeners"], json!({"tls": false, "quic": false}));
    assert!(!answer["certificates"].as_array().unwrap().is_empty());
    nothing(&sock, "b.example.com");
    nothing(&sock, S1);
    drop(gw);

    // A TLS listener, and no certificate at all.
    std::fs::remove_dir_all(env.state().join("acme")).unwrap();
    env.write_config(&only_requests(&env));
    let gw = start(&env);
    assert_eq!(report(&sock, None)["listeners"]["tls"], true);
    nothing(&sock, S1);
    assert!(tls_fp(gw.tls, S1).is_err());
    env.finish();
}

#[test]
fn tg36_the_operation_keeps_the_rules_of_the_socket() {
    let (env, sock, _dir) = shop();
    env.world.set_account_error(Some((500, None)));
    // More than a socket buffer holds: a client that never reads is noticed.
    let label = "x".repeat(60);
    let requested: Vec<String> = (0..1000)
        .map(|i| format!("a{i:0>4}.{label}.{label}.{label}.example.com"))
        .collect();
    let requested: Vec<&str> = requested.iter().map(String::as_str).collect();
    env.request(&requested);
    seed_bundle(&env.state(), S1, days(-1), days(80));
    let app = backend("tg36");
    env.write_config(&site(&env, "none", &route("example.com", "app", app), ""));
    let gw = start(&env);
    let line = b"{\"v\":1,\"op\":\"certificates\"}\n";
    let whole = raw(&sock, line).len();
    let mut blocked = UnixStream::connect(&sock).unwrap();
    blocked.write_all(line).unwrap();
    let begun = std::time::Instant::now();
    proxied(&gw, "tg36");
    reload(&gw);
    proxied(&gw, "tg36");
    // A write fails once the gateway has closed its end.
    while blocked.write_all(b" ").is_ok() {
        assert!(begun.elapsed() < WAIT, "it is still held");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        begun.elapsed() < Duration::from_secs(4),
        "{:?}",
        begun.elapsed()
    );
    let got = until_closed(&mut blocked).len();
    assert!(got < whole, "{got} of {whole} bytes went into the buffer");

    // One host is that host's entries.
    let one = report(&sock, Some(S1));
    assert_eq!(one["certificates"].as_array().unwrap().len(), 1);
    assert_eq!(one["wanted"], json!([]));
    let one = report(&sock, Some(requested[7]));
    assert_eq!(one["certificates"], json!([]));
    assert_eq!(one["wanted"].as_array().unwrap().len(), 1);
    assert_eq!(one["wanted"][0]["name"], requested[7]);

    // The frame: 512 bytes with the newline, and nothing for one more.
    let padded = |length: usize| {
        let line = format!("{{\"v\":1,\"op\":\"certificates\",\"host\":\"{S1}\"}}\n");
        let line = line.replace('}', &format!("{}}}", " ".repeat(length - line.len())));
        assert_eq!(line.len(), length);
        line
    };
    assert!(!raw(&sock, padded(512).as_bytes()).is_empty());
    assert!(raw(&sock, padded(513).as_bytes()).is_empty());
    let long = format!(
        "{{\"v\":1,\"op\":\"certificates\",\"host\":\"{}\"}}\n",
        "h".repeat(254)
    );
    assert_eq!(error_of(&sock, &long), "bad_request");
    env.finish();
}

/// The limit is lowered to 64 KiB here, and the unit test
/// `tg36_the_certificates_have_the_limit_of_the_socket` has the real one.
#[test]
fn tg36_an_answer_that_would_be_too_long_is_refused_as_the_socket_does_it() {
    let (mut env, sock, _dir) = shop();
    env.extra_env
        .push(("MJOLNIR_TEST_ANSWER_LIMIT".into(), "65536".into()));
    env.world.allow_accounts(0);
    let names: Vec<String> = (0..1000).map(|i| format!("n{i:04}.example.com")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let config = |names: &[&str]| {
        let config = site(&env, "none", "", &pinned(names));
        config.replace("enabled = true", "enabled = false") + &env.static_tls()
    };
    env.write_config(&config(&names));
    let gw = start(&env);
    let line = "{\"v\":1,\"op\":\"certificates\"}\n";
    assert_eq!(error_of(&sock, line), "too_large");
    // One host of them fits, and the socket goes on.
    let one = report(&sock, Some(names[0]));
    assert_eq!(one["wanted"].as_array().unwrap().len(), 1);
    ask(&sock, None);
    // A shorter list is answered whole, with the domain itself at the end.
    env.write_config(&config(&names[..50]));
    reload(&gw);
    // The issuer publishes its new list a little after the reload.
    let fits = || !raw(&sock, line.as_bytes()).starts_with(b"{\"v\":1,\"error\"");
    assert!(eventually(WAIT, fits), "{}", gw.log());
    let all = report(&sock, None);
    let all: Vec<_> = all["wanted"].as_array().unwrap().iter().collect();
    let all: Vec<_> = all
        .iter()
        .map(|row| row["name"].as_str().unwrap())
        .collect();
    assert_eq!(all[..50], names[..50]);
    assert_eq!(all[50..], ["example.com"]);
    env.finish();
}

#[test]
fn linux_tg36_a_third_user_gets_nothing_from_the_operation() {
    let Some((uid, gid)) = root_and_nobody() else {
        return;
    };
    let (mut env, sock, dir) = shop();
    env.run_as = Some((uid, gid));
    give_to(&dir, uid, gid);
    env.world.allow_accounts(0);
    env.write_config(&only_requests(&env));
    let _gw = start(&env);
    let open = |path: &Path, mode| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    open(&dir, 0o755);
    open(&sock, 0o666);
    let line = b"{\"v\":1,\"op\":\"certificates\"}\n";
    assert_eq!(ask_line_as(&sock, THIRD, THIRD, line), 'u');
    assert_eq!(ask_line_as(&sock, uid, gid, line), 'd');
    assert_eq!(ask_line_as(&sock, 0, 0, line), 'd');
    env.finish();
}

#[test]
fn tg37_a_stored_certificate_shows_with_the_catalog_and_moves_no_counter() {
    let (mut env, sock, _dir) = shop();
    env = env.with_gate();
    env.world.allow_orders(S1, 1);
    let old = seed_due(&env, S1, "request");
    env.gate().hold("cert:start");
    env.gate().hold("cert:served");
    env.write_config(&only_requests(&env));
    env.request(&[S1]);
    let gw = start(&env);
    let counters = ask(&sock, None);
    env.gate().wait_at("cert:start");
    let new = fingerprint(&issued(&env, S1, 1));
    // The issuer has stored it, and the publisher has it and has not swapped.
    let held = report(&sock, Some(S1));
    assert_eq!(held["host"]["served"]["sha256"], fingerprint(&old.der));
    assert_eq!(held["certificates"][0]["sha256"], fingerprint(&old.der));
    assert_eq!(held["certificates"].as_array().unwrap().len(), 1);
    assert_eq!(tls_fp(gw.tls, S1), Ok(fingerprint(&old.der)));
    env.gate().pass("cert:start");
    env.gate().wait_at("cert:served");
    let after = report(&sock, Some(S1));
    assert_eq!(after["host"]["served"]["sha256"], new);
    assert_eq!(after["certificates"][0]["sha256"], new);
    assert_eq!(after["certificates"].as_array().unwrap().len(), 1);
    env.gate().pass("cert:served");
    assert_eq!(ask(&sock, None), counters);
    env.finish();
}

#[test]
fn tg37_attempts_are_numbered_and_forgotten_with_the_process() {
    let (env, sock, _dir) = shop();
    for name in [S1, S2] {
        env.world.allow_orders(name, 1);
        env.world.set_order_error(name, 400, None);
    }
    env.write_config(&only_requests(&env));
    env.request(&[S1, S2]);
    let mut gw = start(&env);
    let one = wait_attempt(&gw, &sock, S1, "failed");
    let two = wait_attempt(&gw, &sock, S2, "failed");
    assert_eq!((&one["seq"], &two["seq"]), (&json!(1), &json!(2)));
    // The attempt is over before its turn is, and the state says `running`
    // until then.
    wait_state(&gw, &sock, S2, "waiting");
    let before = report(&sock, None);
    assert_eq!(before["issuer"]["attempt_seq"], 2);
    {
        // Another process has the store.
        let _held = lock(&env);
        let asked = std::time::Instant::now();
        assert_eq!(report(&sock, None), before);
        assert!(asked.elapsed() < Duration::from_secs(1));
    }
    gw.kill();
    let gw = start(&env);
    wait_state(&gw, &sock, S1, "waiting");
    let after = report(&sock, None);
    assert_ne!(after["instance"], before["instance"]);
    assert_eq!(after["issuer"]["attempt_seq"], 0);
    for entry in after["wanted"].as_array().unwrap() {
        assert_eq!(entry["last_attempt"], Value::Null, "{entry}");
    }
    env.finish();
}

#[test]
fn tg37_the_account_wait_and_the_used_allowance_are_reported() {
    let (env, sock, _dir) = shop();
    env.world.set_account_error(Some((429, Some("7200"))));
    let all: Vec<String> = (0..12).map(|i| format!("n{i:0>2}.example.com")).collect();
    env.request(&all.iter().map(String::as_str).collect::<Vec<_>>());
    env.write_config(&only_requests(&env));
    let gw = start(&env);
    let issuer = |want: &str| {
        let mut last = Value::Null;
        let ok = eventually(WAIT, || {
            last = report(&sock, None)["issuer"].clone();
            last["account"]["state"] == want
        });
        assert!(ok, "{last}");
        last
    };
    let waiting = issuer("waiting");
    assert_eq!(waiting["account"]["kind"], "rate_limited");
    let until = waiting["account"]["until_unix"].as_u64().unwrap();
    let now = now_unix();
    assert!(
        (now + 7_100..=now + 7_201).contains(&until),
        "{until}, now {now}"
    );
    assert_eq!(
        waiting["first_issue"],
        json!({"used": 0, "limit": 10, "next_place_unix": null})
    );

    env.world.set_account_error(None);
    env.world.allow_accounts(2);
    env.world.allow_any_order();
    let text = std::fs::read_to_string(env.config_path()).unwrap();
    let text = text.replace("certs@example.com", "other@example.com");
    std::fs::write(env.config_path(), text).unwrap();
    reload_all(&gw);
    wait_state(&gw, &sock, "n11.example.com", "deferred");
    let done = issuer("ok");
    assert_eq!(
        done["account"],
        json!({"state": "ok", "until_unix": null, "kind": null})
    );
    assert_eq!(done["first_issue"]["used"], 10);
    let next = done["first_issue"]["next_place_unix"].as_u64().unwrap();
    let now = now_unix();
    assert!(
        (now + 3_400..=now + 3_601).contains(&next),
        "{next}, now {now}"
    );
    assert_eq!(wanted(&sock, "n10.example.com")["state"], "deferred");
    env.finish();
}

// ── The challenge ────────────────────────────────────────────────────────────

fn answer_at(gw: &Gw, method: &str, token: &str) -> (u16, String, String) {
    let path = format!("/.well-known/acme-challenge/{token}");
    http_path(gw.plain, method, "whatever.test", &path).unwrap()
}

/// The status for a challenge, asked with any `Host` line or with none.
fn challenge_status(port: u16, host: Option<&str>, token: &str) -> u16 {
    use std::io::Read;
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let host = host.map_or(String::new(), |host| format!("Host: {host}\r\n"));
    let path = format!("/.well-known/acme-challenge/{token}");
    write!(
        stream,
        "GET {path} HTTP/1.1\r\n{host}Connection: close\r\n\r\n"
    )
    .unwrap();
    let mut answer = [0u8; 12];
    stream.read_exact(&mut answer).unwrap();
    String::from_utf8_lossy(&answer[9..]).parse().unwrap()
}

#[test]
fn tg38_the_answer_is_there_while_its_attempt_runs_and_not_after() {
    let (mut env, sock, _dir) = shop();
    env.timing.budget = 4_000;
    env.world.allow_any_order();
    let ends = ["ok", "refused", "late", "dropped", "panic", "cancelled"];
    let name = |end: &str| format!("{end}.example.com");
    env.extra_env
        .push(("MJOLNIR_TEST_PANIC_ORDER".into(), name("panic")));
    // Two seconds into this one the whole order is dropped, before its budget
    // ends and while the CA has not answered.
    env.extra_env
        .push(("MJOLNIR_TEST_CANCEL_ORDER".into(), name("cancelled")));
    env.write_config(&only_requests(&env));
    env.request(&[]);
    let gw = start(&env);
    for end in ends {
        let name = name(end);
        let token = format!("tok_{end}-A9");
        env.world.set_http_token(&name, &token);
        env.world.hold(Stage::ChallengeReady, &name);
        if end == "refused" {
            env.world.refuse_validation(&name, "unauthorized");
        }
        env.request(&[&name]);
        reload_all(&gw);
        env.world.wait_held(Stage::ChallengeReady, &name);
        assert_eq!(
            std::fs::read_dir(webroot(&env)).unwrap().count(),
            0,
            "{end}"
        );
        let (status, head, body) = answer_at(&gw, "GET", &token);
        assert_eq!(status, 200);
        let (left, right) = body.split_once('.').expect("a key authorization");
        assert_eq!(left, token);
        assert_eq!(right.len(), 43, "the thumbprint of the account key");
        let (status, same, none) = answer_at(&gw, "HEAD", &token);
        assert_eq!((status, none.as_str()), (200, ""));
        assert_eq!(same.to_lowercase(), head.to_lowercase());
        assert_eq!(answer_at(&gw, "GET", "tok_other").0, 404);
        assert_eq!(answer_at(&gw, "GET", &token.to_lowercase()).0, 404);
        if end == "dropped" {
            env.request(&[]);
            reload_all(&gw);
        }
        if !["late", "cancelled"].contains(&end) {
            env.world.release(Stage::ChallengeReady, &name);
        }
        let gone = eventually(WAIT, || answer_at(&gw, "GET", &token).0 == 404);
        assert!(gone, "{end}: the answer stayed");
        // Nor for the ordered name, another one, or a request without a host.
        for host in [Some(name.as_str()), Some("other.example.com"), None] {
            let status = challenge_status(gw.plain, host, &token);
            assert_eq!(status, 404, "{end}: {host:?}");
        }
        assert_eq!(
            std::fs::read_dir(webroot(&env)).unwrap().count(),
            0,
            "{end}"
        );
        match end {
            "ok" => drop(wait_state(&gw, &sock, &name, "ok")),
            "refused" => assert_eq!(
                wait_attempt(&gw, &sock, &name, "failed")["kind"],
                "validation"
            ),
            "late" => assert_eq!(wait_attempt(&gw, &sock, &name, "failed")["kind"], "timeout"),
            "panic" | "cancelled" => {
                assert_eq!(
                    wait_attempt(&gw, &sock, &name, "failed")["kind"],
                    "internal"
                )
            }
            _ => gw.wait_log("superseded"),
        }
        env.world.release(Stage::ChallengeReady, &name);
    }
    // With the full authorization the CA accepted the first one.
    assert!(!env.world.issued(&name("ok")).is_empty());
    env.finish();
}

#[test]
fn tg39_a_file_in_the_webroot_is_served_during_an_order() {
    let (env, _sock, _dir) = shop();
    env.world.allow_accounts(2);
    env.world.allow_orders(S1, 1);
    env.world.allow_orders("h.example.com", 1);
    env.world.hold(Stage::ChallengeReady, S1);
    env.world.set_http_token(S1, "ours");
    env.world.set_http_token("h.example.com", "theirs");
    env.write_config(&only_requests(&env));
    env.request(&[S1]);
    let gw = start(&env);
    env.world.wait_held(Stage::ChallengeReady, S1);
    let webroot = webroot(&env);
    std::fs::write(webroot.join("relay"), "relay.answer").unwrap();
    assert_eq!(answer_at(&gw, "GET", "relay").2, "relay.answer");
    // The old path, the whole way: its CA asks this gateway.
    let out = env.dir().join("issued");
    let run = env.run(&[
        "cert",
        "issue",
        "--domain",
        "h.example.com",
        "--email",
        "ops@example.com",
        "--out",
        out.to_str().unwrap(),
        "--http01-dir",
        webroot.to_str().unwrap(),
    ]);
    assert!(run.status.success(), "{}", text(&run.stderr));
    assert!(
        env.world.count(
            |ev| matches!(ev, Ev::Fetched { name, status: 200, .. } if name == "h.example.com")
        ) == 1
    );
    // A token both have is the running order's while that lasts, and the
    // file stays with its owner.
    std::fs::write(webroot.join("ours"), "a file").unwrap();
    assert!(answer_at(&gw, "GET", "ours").2.starts_with("ours."));
    env.world.release(Stage::ChallengeReady, S1);
    let leaf = issued(&env, S1, 1);
    served(&gw, S1, &leaf);
    assert_eq!(answer_at(&gw, "GET", "ours").2, "a file");
    assert_eq!(
        std::fs::read_to_string(webroot.join("ours")).unwrap(),
        "a file"
    );
    env.finish();
}

// ── The offline commands ─────────────────────────────────────────────────────

#[test]
fn tg40_check_and_classify_say_the_issuer() {
    let env = Env::new();
    let made = self_signed(&["c.example.com"], days(-1), days(80));
    let app = backend("tg40");
    let inner = cert_entry(&env, "c.example.com", &made.cert_pem, &made.key_pem)
        + &route("example.com", "www", app);
    env.write_config(&site(&env, "http-01", &inner, ""));
    let config = env.config_path();
    let config = config.to_str().unwrap();
    let file = env.dir().join("candidate.json");
    let write = |text: &str| std::fs::write(&file, text).unwrap();
    write(r#"{"version":1,"names":[{"name":"c.example.com"},{"name":"s1.example.com"}]}"#);
    let check = |requests: bool| {
        let mut args = vec!["config", "check", "--json", "--config", config];
        if requests {
            args.extend(["--requests", file.to_str().unwrap()]);
        }
        env.run(&args)
    };
    let out = check(true);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let all: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(all["http01"], true);
    let list = all["certificates"].as_array().unwrap();
    let of =
        |name: &str| -> Vec<&Value> { list.iter().filter(|row| row["name"] == name).collect() };
    assert_eq!(
        of("c.example.com"),
        [
            &json!({"name": "c.example.com", "issuer": "manual", "declared_by": "cert",
                 "apex": "example.com", "reason": null, "requested": true})
        ]
    );
    assert_eq!(of(S1).len(), 1);
    assert_eq!(of(S1)[0]["declared_by"], "request");
    assert_eq!(of("www.example.com")[0]["issuer"], "http-01");
    assert_eq!(of("www.example.com")[0]["requested"], false);
    write("{");
    assert!(!check(true).status.success(), "a candidate that is refused");
    // Without the option the file beside the configuration counts.
    env.request(&[S2]);
    let beside: Value = serde_json::from_slice(&check(false).stdout).unwrap();
    assert!(rows(&beside).contains_key(S2) && !rows(&beside).contains_key(S1));
    // It counts when a gateway would take it, and a candidate always does.
    let live = env.requests_path();
    let mode = |mode| {
        std::fs::set_permissions(&live, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let implicit = |kind: &str| {
        let out = check(false);
        assert!(out.status.success(), "{}", text(&out.stderr));
        let said = text(&out.stderr);
        assert!(said.contains(&format!("refused: {kind};")), "{said}");
        let all: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(!rows(&all).contains_key(S2), "{kind}: {all}");
        let live = live.to_str().unwrap();
        let args = ["config", "check", "--json", "--config", config];
        let named = env.run(&[&args[..], &["--requests", live]].concat());
        let all: Value = serde_json::from_slice(&named.stdout).unwrap();
        assert!(rows(&all).contains_key(S2), "{kind}: {all}");
        let args = ["config", "classify", S2, "--config", config, "--json"];
        let said: Value = serde_json::from_slice(&env.run(&args).stdout).unwrap();
        assert_eq!(said["declared"], Value::Null, "{said}");
    };
    mode(0o666);
    implicit("io");
    mode(0o640);
    let moved = env.dir().join("moved.json");
    std::fs::rename(&live, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &live).unwrap();
    implicit("not_regular");
    std::fs::remove_file(&live).unwrap();
    std::fs::rename(&moved, &live).unwrap();

    let good = std::fs::read_to_string(config).unwrap();
    std::fs::write(config, good.replace("\"http-01\"", "\"tls-alpn\"")).unwrap();
    let bad = check(false);
    assert!(!bad.status.success());
    assert!(
        text(&bad.stderr).contains("tls-alpn"),
        "{}",
        text(&bad.stderr)
    );

    std::fs::write(config, &good).unwrap();
    let classify = |config: &str, host: &str, json: bool| {
        let mut args = vec!["config", "classify", host, "--config", config];
        if json {
            args.push("--json");
        }
        let out = env.run(&args);
        assert!(out.status.success(), "{}", text(&out.stderr));
        text(&out.stdout)
    };
    write_dropin(&env, "broken.toml", "[[route");
    let said: Value = serde_json::from_str(&classify(config, "WWW.example.com:443", true)).unwrap();
    assert_eq!(
        said,
        json!({"version": 1, "host": "www.example.com", "class": "local", "http01": true,
               "declared": {"issuer": "http-01", "declared_by": "domain",
                            "apex": "example.com", "reason": null}})
    );
    let said: Value = serde_json::from_str(&classify(config, S2, true)).unwrap();
    assert_eq!(said["declared"]["declared_by"], "request");
    // A candidate file takes the place of the one beside the configuration.
    write(r#"{"version":1,"names":[{"name":"c1.example.com"}]}"#);
    for (host, by) in [("c1.example.com", json!("request")), (S2, Value::Null)] {
        let candidate = file.to_str().unwrap();
        let out = env.run(&[
            "config",
            "classify",
            host,
            "--config",
            config,
            "--json",
            "--requests",
            candidate,
        ]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        let said: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(said["declared"]["declared_by"], by, "{host}: {said}");
    }
    let said: Value = serde_json::from_str(&classify(config, "x.elsewhere.test", true)).unwrap();
    assert_eq!(said["declared"], Value::Null);
    assert_eq!(classify(config, "www.example.com", false), "local\n");
    let gone = env.dir().join("gone.toml");
    let said: Value =
        serde_json::from_str(&classify(gone.to_str().unwrap(), "www.example.com", true)).unwrap();
    assert_eq!(
        said,
        json!({"version": 1, "host": "www.example.com", "class": "reject", "http01": false, "declared": null})
    );
    assert_eq!(
        classify(gone.to_str().unwrap(), "www.example.com", false),
        "reject\n"
    );
    env.finish();
}

/// Root asks for a gateway that runs as somebody else. The file has to be
/// root's or that user's, not root's or the asker's.
#[test]
fn linux_tg40_root_sees_the_requests_as_the_gateway_would() {
    let Some((uid, gid)) = root_and_nobody() else {
        return;
    };
    let env = Env::new();
    env.write_config(&only_requests(&env));
    env.request(&[S1]);
    std::fs::create_dir_all(env.state()).unwrap();
    std::os::unix::fs::chown(env.state(), Some(uid), Some(gid)).unwrap();
    let config = env.config_path();
    for (owner, counts) in [(0, true), (uid, true), (THIRD, false)] {
        std::os::unix::fs::chown(env.requests_path(), Some(owner), None).unwrap();
        let out = env.run(&[
            "config",
            "check",
            "--json",
            "--config",
            config.to_str().unwrap(),
        ]);
        let all: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(rows(&all).contains_key(S1), counts, "{owner}: {all}");
    }
    env.finish();
}

#[test]
fn tg41_a_site_alias_that_goes_away_does_not_stop_the_order() {
    let (env, sock, _dir) = shop();
    env.world.allow_orders(S1, 1);
    env.world.hold(Stage::Finalize, S1);
    let app = backend("tg41");
    write_dropin(&env, "sites.toml", &route("example.com", "s1", app));
    env.write_config(&only_requests(&env));
    env.request(&[S1]);
    let gw = start(&env);
    env.world.wait_held(Stage::Finalize, S1);
    std::fs::remove_file(env.dir().join("gateway.d/sites.toml")).unwrap();
    reload_all(&gw);
    env.world.release(Stage::Finalize, S1);
    let leaf = issued(&env, S1, 1);
    served(&gw, S1, &leaf);
    wait_state(&gw, &sock, S1, "ok");
    env.finish();
}

// ── The closed words ─────────────────────────────────────────────────────────

#[test]
fn tg45_no_text_of_anybody_else_is_in_the_answer() {
    let (env, sock, _dir) = shop();
    const MARK: &str = "MARKER-8c1f";
    env.world.allow_orders(S1, 1);
    env.world.allow_accounts(2);
    // The name's own server answers, and the CA quotes it.
    env.world.set_own_answer(S1, MARK);
    env.write_config(&only_requests(&env));
    env.request(&[S1]);
    let gw = start(&env);
    assert_eq!(wait_attempt(&gw, &sock, S1, "failed")["kind"], "validation");
    gw.wait_log(MARK);
    env.write_requests(format!("{{\"{MARK}").as_bytes());
    env.world.set_account_error(Some((400, None)));
    env.world.set_account_problem("rejectedIdentifier", MARK);
    let text = std::fs::read_to_string(env.config_path()).unwrap();
    let text = text.replace("certs@example.com", "other@example.com");
    std::fs::write(env.config_path(), text).unwrap();
    // Without its account the gateway has to register again.
    std::fs::remove_file(env.state().join("acme/account.json")).unwrap();
    end_wait(&env, S1);
    reload_all(&gw);
    let mut answer = Value::Null;
    assert!(eventually(WAIT, || {
        answer = report(&sock, None);
        answer["issuer"]["account"]["state"] == "waiting"
    }));
    assert_eq!(answer["issuer"]["account"]["kind"], "ca_error");
    assert_eq!(answer["requests"]["last_read"]["kind"], "parse");
    assert_eq!(answer["wanted"][1]["last_attempt"]["kind"], "validation");
    let whole = answer.to_string();
    for word in [MARK, "stand-in", "EOF", "column", "http://", "urn:"] {
        assert!(!whole.contains(word), "{word} in {whole}");
    }
    env.finish();
}

#[test]
fn tg45_each_refusal_has_its_word() {
    let (mut env, sock, _dir) = shop();
    env.timing.http = 1_000;
    env.write_config(&only_requests(&env));
    let cases = [
        ("a", "validation"),
        ("b", "rate_limited"),
        ("c", "rejected_name"),
        ("d", "ca_error"),
        ("e", "store"),
        ("f", "timeout"),
    ];
    let name = |label: &str| format!("{label}.example.com");
    for (label, _) in cases {
        env.world.allow_orders(&name(label), 1);
    }
    env.timing.budget = 6_000;
    env.world.refuse_validation(&name("a"), "connection");
    env.world.set_order_error(&name("b"), 429, None);
    env.world.refuse_validation(&name("c"), "caa");
    env.world.set_order_error(&name("d"), 500, None);
    env.world.set_leaf(
        &name("e"),
        Leaf {
            name: Some("wrong.example.com".into()),
            ..Leaf::default()
        },
    );
    env.world.set_never_ready(&name("f"));
    let all: Vec<String> = cases.iter().map(|(label, _)| name(label)).collect();
    env.request(&all.iter().map(String::as_str).collect::<Vec<_>>());
    let gw = start(&env);
    for (label, kind) in cases {
        let last = wait_attempt(&gw, &sock, &name(label), "failed");
        assert_eq!(last["kind"], kind, "{label}");
    }
    env.finish();
}

// ── The two sections ─────────────────────────────────────────────────────────

#[test]
fn tg46_a_reload_waits_for_the_commit_section() {
    let (mut env, sock, _dir) = shop();
    env = env.with_issue_gate();
    env.world.allow_orders("example.com", 2);
    env.issue_gate().hold("commit:recorded");
    env.write_config(&site(&env, "http-01", "", ""));
    let gw = start(&env);
    env.issue_gate().wait_at("commit:recorded");
    let before = handovers(&gw).len();
    env.write_config(&site(&env, "dns-01", "", ""));
    // The routes of the reload go live, and its hand-over does not come.
    reload(&gw);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(handovers(&gw).len(), before);
    assert!(!bundle_path(&env.state(), "example.com").exists());
    assert_eq!(wanted(&sock, "example.com")["issuer"], "http-01");
    env.issue_gate().pass("commit:recorded");
    assert!(eventually(WAIT, || handovers(&gw).len() > before));
    // Its certificate was in place first.
    assert!(bundle_path(&env.state(), "example.com").exists());
    let leaf = issued(&env, "example.com", 1);
    served(&gw, "example.com", &leaf);
    assert_eq!(authority(&env, "example.com").as_deref(), Some("http-01\n"));
    wait_state(&gw, &sock, "example.com", "transfer_pending");

    // The next start section works under the new one.
    seed_bundle(&env.state(), "example.com", days(-80), days(10));
    reload_all(&gw);
    issued(&env, "example.com", 2);
    wait_state(&gw, &sock, "example.com", "ok");
    assert_eq!(authority(&env, "example.com").as_deref(), Some("dns-01\n"));
    env.finish();
}

/// Everything between a rename and the sync of its directory is still inside
/// the section: neither a hand-over nor a `set` comes in between.
#[test]
fn tg46_a_section_ends_with_its_last_sync() {
    let (mut env, sock, _dir) = shop();
    env = env.with_issue_gate();
    env.world.allow_orders(S1, 1);
    let steps = ["authority:renamed", "attempt:renamed", "commit:renamed"];
    for step in steps {
        env.issue_gate().hold(step);
    }
    // The second section comes when the first one's waiters are through.
    env.world.hold(Stage::CertFetch, S1);
    env.write_config(&only_requests(&env));
    env.request(&[S1]);
    let gw = start(&env);
    let mut children = Vec::new();
    for (at, step) in steps.into_iter().enumerate() {
        env.issue_gate().wait_at(step);
        let before = handovers(&gw).len();
        // The same word, so that the order goes on after it.
        let (mut child, ended) = set_beside(&env, S1, "request");
        env.request(&[S1, "*.not.a.name"]);
        gw.hup();
        std::thread::sleep(Duration::from_millis(500));
        assert!(!ended(&mut child), "{step}: a set came in between");
        assert_eq!(handovers(&gw).len(), before, "{step}: a hand-over did");
        children.push(child);
        env.issue_gate().pass(step);
        // The first two are of one section.
        if at > 0 {
            for mut child in children.drain(..) {
                assert!(child.wait().unwrap().success(), "{step}");
            }
            assert!(eventually(WAIT, || handovers(&gw).len() > before));
            env.world.release(Stage::CertFetch, S1);
        }
    }
    let leaf = issued(&env, S1, 1);
    served(&gw, S1, &leaf);
    wait_state(&gw, &sock, S1, "ok");
    env.finish();
}

/// `cert authority set` on its own thread. True once it has ended.
fn set_beside(
    env: &Env,
    name: &str,
    word: &str,
) -> (
    std::process::Child,
    impl Fn(&mut std::process::Child) -> bool,
) {
    let mut command = env.command();
    command
        .env_remove("MJOLNIR_TEST_ISSUE_GATE")
        .args(["cert", "authority", "set", name, word])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let child = command.spawn().unwrap();
    (child, |child| child.try_wait().unwrap().is_some())
}

#[test]
fn tg47_a_set_waits_for_the_commit_section_and_wins_after_it() {
    let (mut env, _sock, _dir) = shop();
    env = env.with_issue_gate();
    env.world.allow_orders(S1, 1);
    env.issue_gate().hold("commit:recorded");
    env.write_config(&only_requests(&env));
    env.request(&[S1]);
    let gw = start(&env);
    env.issue_gate().wait_at("commit:recorded");
    let (mut child, ended) = set_beside(&env, S1, "dns-01");
    std::thread::sleep(Duration::from_millis(700));
    assert!(!ended(&mut child), "it returned inside the section");
    assert_eq!(authority(&env, S1).as_deref(), Some("request\n"));
    env.issue_gate().pass("commit:recorded");
    assert!(child.wait().unwrap().success());
    assert!(bundle_path(&env.state(), S1).exists(), "stored before it");
    assert_eq!(authority(&env, S1).as_deref(), Some("dns-01\n"));
    let leaf = issued(&env, S1, 1);
    served(&gw, S1, &leaf);
    env.finish();
}

#[test]
fn tg47_a_set_that_came_first_drops_the_certificate() {
    let (env, sock, _dir) = shop();
    env.world.allow_orders(S1, 1);
    env.world.hold(Stage::CertFetch, S1);
    env.write_config(&only_requests(&env));
    env.request(&[S1]);
    let gw = start(&env);
    env.world.wait_held(Stage::CertFetch, S1);
    assert!(authority_set(&env, S1, "http-01").status.success());
    env.world.release(Stage::CertFetch, S1);
    wait_attempt(&gw, &sock, S1, "superseded");
    assert!(!bundle_path(&env.state(), S1).exists());
    assert_eq!(authority(&env, S1).as_deref(), Some("http-01\n"));
    env.finish();
}

#[test]
fn tg47_a_claim_never_overwrites_a_word_it_did_not_read() {
    // The set comes second: the claim holds the lock from its look to its
    // write, so the word of the set is the last.
    let (mut env, sock, _dir) = shop();
    env = env.with_issue_gate();
    env.world.allow_orders(S1, 1);
    std::fs::create_dir_all(name_dir(&env.state(), S1)).unwrap();
    env.world.hold(Stage::CertFetch, S1);
    env.issue_gate().hold("start:decided");
    env.write_config(&only_requests(&env));
    env.request(&[S1]);
    let gw = start(&env);
    env.issue_gate().wait_at("start:decided");
    let (mut child, ended) = set_beside(&env, S1, "dns-01");
    std::thread::sleep(Duration::from_millis(700));
    assert!(!ended(&mut child));
    env.issue_gate().pass("start:decided");
    assert!(child.wait().unwrap().success());
    assert_eq!(authority(&env, S1).as_deref(), Some("dns-01\n"));
    env.world.release(Stage::CertFetch, S1);
    wait_attempt(&gw, &sock, S1, "superseded");
    assert_eq!(authority(&env, S1).as_deref(), Some("dns-01\n"));
    drop(gw);

    // It comes first: the section waits, reads its word, and claims nothing.
    std::fs::create_dir_all(name_dir(&env.state(), S2)).unwrap();
    let held = lock(&env);
    env.request(&[S2]);
    let gw = start(&env);
    let write = mjolnir_gateway::store::write_authority;
    let word = mjolnir_gateway::store::Authority::Dns01;
    write(&held, &env.state().join("acme"), S2, word).unwrap();
    drop(held);
    wait_state(&gw, &sock, S2, "held");
    assert_eq!(authority(&env, S2).as_deref(), Some("dns-01\n"));
    assert_eq!(orders(&env), [S1]);
    env.finish();
}

#[test]
fn tg47_a_lock_that_is_never_free_stops_one_turn_at_a_time() {
    let (mut env, sock, _dir) = shop();
    env.timing.budget = 9_000;
    env.timing.local_retry = 600_000;
    env.world.allow_orders(S1, 1);
    env.world.hold(Stage::CertFetch, S1);
    env.write_config(&only_requests(&env));
    env.request(&[S1]);
    let gw = start(&env);
    env.world.wait_held(Stage::CertFetch, S1);
    let ordered = std::time::Instant::now();
    let held = lock(&env);
    // Neither the reload nor the question waits for the holder.
    env.request(&[S1, S2]);
    reload_all(&gw);
    assert!(ordered.elapsed() < Duration::from_secs(3));
    env.world.release(Stage::CertFetch, S1);
    let last = wait_attempt(&gw, &sock, S1, "failed");
    assert_eq!(last["kind"], "store");
    assert!(
        ordered.elapsed() <= Duration::from_secs(11),
        "{:?}",
        ordered.elapsed()
    );
    assert!(!bundle_path(&env.state(), S1).exists());
    // The next name's start section gives up after five seconds.
    let turn = std::time::Instant::now();
    let entry = wait_state(&gw, &sock, S2, "local_retry");
    let took = turn.elapsed();
    assert!(
        took >= Duration::from_millis(4_500) && took < Duration::from_secs(8),
        "{took:?}"
    );
    assert_eq!(entry["last_attempt"]["kind"], "store");
    assert_eq!(entry["last_attempt"]["seq"], Value::Null);
    assert_eq!(orders(&env), [S1]);
    assert!(!name_dir(&env.state(), S2).exists());
    drop(held);
    env.finish();
}

#[test]
fn tg47_show_and_set_refuse_a_name_without_a_directory() {
    let env = Env::new();
    env.write_config(&only_requests(&env));
    env.request(&[S1, S2]);
    std::fs::create_dir_all(env.state().join("acme/names")).unwrap();
    let config = env.config_path();
    let show = |name: &str| {
        env.run(&[
            "cert",
            "authority",
            "show",
            name,
            "--config",
            config.to_str().unwrap(),
        ])
    };
    for out in [show(S1), authority_set(&env, S1, "request")] {
        assert!(!out.status.success());
        assert!(
            text(&out.stderr).contains("no directory"),
            "{}",
            text(&out.stderr)
        );
    }
    assert!(!name_dir(&env.state(), S1).exists());
    for bad in ["../names", "a/b", "UPPER.example.com"] {
        assert!(!show(bad).status.success(), "{bad}");
        assert!(
            !authority_set(&env, bad, "request").status.success(),
            "{bad}"
        );
    }
    own(&env, S2, "http-01");
    assert!(!authority_set(&env, S2, "adopted").status.success());
    assert_eq!(authority(&env, S2).as_deref(), Some("http-01\n"));

    let said = text(&show(S2).stdout);
    for line in [
        "record:      http-01",
        "declaration: http-01 (declared by request)",
        "held",
    ] {
        assert!(said.contains(line), "{line} in {said}");
    }
    let set = authority_set(&env, S2, "request");
    assert_eq!(
        text(&set.stdout).lines().next(),
        Some("s2.example.com: http-01 -> request")
    );
    assert!(text(&show(S2).stdout).contains("order as owner when due"));
    env.finish();
}

#[test]
fn tg48_a_queued_name_that_is_withdrawn_is_never_ordered() {
    let (env, sock, _dir) = shop();
    let all = [
        "q1.example.com",
        "q2.example.com",
        "q3.example.com",
        "q4.example.com",
    ];
    for name in &all[..3] {
        env.world.allow_orders(name, 1);
    }
    env.world.hold(Stage::Finalize, all[0]);
    env.write_config(&only_requests(&env));
    env.request(&all);
    let gw = start(&env);
    env.world.wait_held(Stage::Finalize, all[0]);
    env.request(&all[..3]);
    reload_all(&gw);
    assert_eq!(wanted(&sock, all[3]), Value::Null);
    env.world.release(Stage::Finalize, all[0]);
    for name in &all[..3] {
        issued(&env, name, 1);
        wait_state(&gw, &sock, name, "ok");
    }
    settle(&env);
    assert_eq!(orders(&env), all[..3]);
    assert!(!name_dir(&env.state(), all[3]).exists());
    env.finish();
}

#[test]
fn tg49_a_name_withdrawn_during_its_preparation_is_not_ordered() {
    // While the account is being opened.
    let (env, sock, _dir) = shop();
    env.world.hold(Stage::Account, "");
    env.write_config(&only_requests(&env));
    env.request(&[S1]);
    let gw = start(&env);
    env.world.wait_held(Stage::Account, "");
    assert_eq!(wanted(&sock, S1)["state"], "running");
    env.request(&[]);
    reload_all(&gw);
    env.world.release(Stage::Account, "");
    assert!(eventually(WAIT, || wanted(&sock, S1) == Value::Null));
    settle(&env);
    assert_eq!(orders(&env), Vec::<String>::new());
    assert!(!name_dir(&env.state(), S1).exists());
    env.finish();

    // While its zone is being looked up: a pinned name leaves the pin.
    let (env, sock, _dir) = shop();
    env.world.allow_accounts(1);
    env.world.hold(Stage::Zone, "example.com");
    env.write_config(&site(&env, "none", "", &pinned(&["example.com"])));
    let gw = start(&env);
    env.world.wait_held(Stage::Zone, "example.com");
    env.write_config(&only_requests(&env));
    reload_all(&gw);
    env.world.release(Stage::Zone, "example.com");
    assert!(eventually(WAIT, || wanted(&sock, "example.com")["state"] == "reserved"));
    settle(&env);
    assert_eq!(orders(&env), Vec::<String>::new());
    assert!(!name_dir(&env.state(), "example.com").exists());
    env.finish();
}

#[test]
fn tg50_a_base_name_for_a_while_is_a_request_again_unless_it_was_transferred() {
    let (env, sock, _dir) = shop();
    env.world.allow_orders("example.com", 2);
    seed_bundle(&env.state(), "example.com", days(-1), days(80));
    own(&env, "example.com", "request");
    let base = site(&env, "http-01", "", "");
    // Under `none` the apex would be reserved. Without a block of its own it
    // is a requested name.
    let without = format!(
        "{}certificates = \"none\"\n{}",
        domain("other.example", "none", Some(false)),
        env.acme("")
    );
    env.write_config(&base);
    env.request(&["example.com"]);
    let gw = start(&env);
    let entry = wait_state(&gw, &sock, "example.com", "transfer_pending");
    assert_eq!(entry["authority"], "request");
    assert_eq!(
        (&entry["issuer"], &entry["declared_by"]),
        (&json!("http-01"), &json!("domain"))
    );
    env.write_config(&without);
    seed_bundle(&env.state(), "example.com", days(-80), days(10));
    reload_all(&gw);
    let leaf = issued(&env, "example.com", 1);
    served(&gw, "example.com", &leaf);
    assert_eq!(authority(&env, "example.com").as_deref(), Some("request\n"));

    // Due while the base declares it: transferred, and then held.
    env.write_config(&base);
    seed_bundle(&env.state(), "example.com", days(-80), days(10));
    reload_all(&gw);
    issued(&env, "example.com", 2);
    wait_state(&gw, &sock, "example.com", "ok");
    assert_eq!(authority(&env, "example.com").as_deref(), Some("http-01\n"));
    env.write_config(&without);
    seed_bundle(&env.state(), "example.com", days(-80), days(10));
    reload_all(&gw);
    wait_state(&gw, &sock, "example.com", "held");
    settle(&env);
    assert_eq!(orders(&env).len(), 2);
    env.world.allow_orders("example.com", 3);
    assert!(authority_set(&env, "example.com", "request")
        .status
        .success());
    reload_all(&gw);
    issued(&env, "example.com", 3);
    env.finish();
}

#[test]
fn tg58_an_order_whose_answer_is_lost_used_a_place() {
    let (mut env, sock, _dir) = shop();
    env.timing.http = 800;
    env.world.allow_orders(S1, 1);
    env.world.hang(Stage::NewOrder, S1);
    env.write_config(&only_requests(&env));
    env.request(&[S1]);
    let gw = start(&env);
    let last = wait_attempt(&gw, &sock, S1, "failed");
    assert!(
        last["kind"] == "ca_unreachable" || last["kind"] == "timeout",
        "{last}"
    );
    assert_eq!(report(&sock, None)["issuer"]["first_issue"]["used"], 1);
    assert!(attempt(&env, S1).unwrap().0 >= now_unix() + 3_500);
    assert_eq!(orders(&env).len(), 1);
    env.finish();
}

// ── The requests report ──────────────────────────────────────────────────────

#[test]
fn tg60_the_report_goes_through_its_states() {
    let (mut env, sock, _dir) = shop();
    env = env.with_gate();
    env.world.allow_accounts(0);
    for name in [S1, S2] {
        seed_bundle(&env.state(), name, days(-1), days(80));
        own(&env, name, "request");
    }
    env.write_config(&only_requests(&env));
    let gw = start(&env);
    let part = || report(&sock, None)["requests"].clone();
    let empty = |source: &str| json!({"source": source, "sha256": null, "count": 0, "skipped": 0, "over_limit": 0});
    let missing = json!({"result": "missing", "kind": null, "sha256": null});
    let accepted = json!({"result": "accepted", "kind": null, "sha256": null});
    assert_eq!(
        part(),
        json!({"in_force": empty("missing"), "last_read": missing})
    );
    let first = env.request(&[S1]);
    reload_all(&gw);
    let file = |sha: &str, count: u32| json!({"source": "file", "sha256": sha, "count": count, "skipped": 0, "over_limit": 0});
    assert_eq!(
        part(),
        json!({"in_force": file(&first, 1), "last_read": accepted})
    );

    // Read, and not yet handed over.
    let second = env.request(&[S1, S2]);
    env.gate().hold("reload:built");
    gw.hup();
    env.gate().wait_at("reload:built");
    assert_eq!(part()["in_force"], file(&first, 1));
    assert_eq!(wanted(&sock, S2), Value::Null);
    env.gate().pass("reload:built");
    assert!(eventually(WAIT, || part()["in_force"] == file(&second, 2)));

    std::fs::remove_file(env.requests_path()).unwrap();
    reload_all(&gw);
    assert_eq!(
        part(),
        json!({"in_force": empty("missing"), "last_read": missing})
    );
    assert_eq!(wanted(&sock, S1), Value::Null);
    env.finish();
}

#[test]
fn tg61_one_entry_of_a_host_is_selected_and_it_is_the_one_served() {
    let (env, sock, _dir) = shop();
    env.world.set_account_error(Some((500, None)));
    env.request(&[]);
    let cases = [
        // (block's end in hours, stored end in hours, which is selected)
        (24 * 80, 24 * 80, Some("cert")),
        (2, 24 * 80, Some("stored")),
        (2, 3, None),
    ];
    for (block, kept, want) in cases {
        let made = self_signed(&[S1], days(-1), hours(block));
        let cert = cert_entry(&env, S1, &made.cert_pem, &made.key_pem);
        let _ = std::fs::remove_dir_all(env.state().join("acme/names"));
        let other = seed_bundle(&env.state(), S1, days(-1), hours(kept));
        env.write_config(&site(&env, "none", &cert, ""));
        let gw = start(&env);
        let answer = report(&sock, Some(S1));
        let entries = answer["certificates"].as_array().unwrap();
        assert_eq!(entries.len(), 2, "{answer}");
        let selected: Vec<&Value> = entries.iter().filter(|e| e["selected"] == true).collect();
        match want {
            None => {
                assert!(selected.is_empty(), "{answer}");
                assert_eq!(answer["host"]["served"], Value::Null);
                assert!(tls_fp(gw.tls, S1).is_err());
            }
            Some(source) => {
                assert_eq!(selected.len(), 1, "{answer}");
                assert_eq!(selected[0]["source"], source);
                let der = if source == "cert" {
                    &made.der
                } else {
                    &other.der
                };
                assert_eq!(selected[0]["sha256"], fingerprint(der));
                assert_eq!(tls_fp(gw.tls, S1), Ok(fingerprint(der)));
            }
        }
    }
    env.finish();
}

#[test]
fn tg62_a_block_of_the_old_path_outranks_a_request() {
    let (env, sock, _dir) = shop();
    env.world.allow_orders(S1, 1);
    env.write_config(&only_requests(&env));
    env.request(&[S1]);
    let gw = start(&env);
    let leaf = issued(&env, S1, 1);
    served(&gw, S1, &leaf);
    // Due, so that only the block keeps it from being ordered.
    seed_bundle(&env.state(), S1, days(-80), days(10));
    let kept = tree(&name_dir(&env.state(), S1));
    let made = self_signed(&[S1], days(-1), days(80));
    let block = cert_entry(&env, S1, &made.cert_pem, &made.key_pem);
    env.write_config(&site(&env, "none", &block, ""));
    reload_all(&gw);
    let entry = wait_state(&gw, &sock, S1, "manual");
    assert_eq!(
        (&entry["issuer"], &entry["declared_by"]),
        (&json!("manual"), &json!("cert"))
    );
    settle(&env);
    assert_eq!(orders(&env).len(), 1);
    assert_eq!(tls_fp(gw.tls, S1), Ok(fingerprint(&made.der)));
    assert_eq!(tree(&name_dir(&env.state(), S1)), kept);
    env.finish();
}

#[test]
fn tg71_one_load_at_a_time_from_its_read_to_its_hand_over() {
    let (mut env, sock, _dir) = shop();
    env = env.with_gate();
    env.world.allow_accounts(0);
    for name in [S1, S2] {
        seed_bundle(&env.state(), name, days(-1), days(80));
        own(&env, name, "request");
    }
    env.write_config(&only_requests(&env));
    let mut digests = vec!["-".to_owned()];
    let gw = start(&env);
    let in_force = || report(&sock, None)["requests"]["in_force"]["sha256"].clone();
    let first = env.request(&[S1]);
    env.gate().hold("reload:built");
    gw.hup();
    env.gate().wait_at("reload:built");
    // Replaced after the read of the first load, and signalled again.
    let second = env.request(&[S1, S2]);
    gw.hup();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(handovers(&gw).len(), 1, "the start");
    assert_eq!(in_force(), Value::Null);
    env.gate().release();
    // The second load is at the gate: it has read, after the first was over.
    let mut seen = Vec::new();
    assert!(eventually(WAIT, || {
        seen.push(in_force());
        handovers(&gw).len() == 2
    }));
    env.gate().wait_at("reload:built");
    assert_eq!(in_force(), json!(first));
    env.gate().pass("reload:built");
    assert!(eventually(WAIT, || in_force() == json!(second)));
    digests.extend([first, second]);
    let lines = handovers(&gw);
    assert_eq!(lines.len(), 3);
    for ((line, digest), (source, count)) in
        lines
            .iter()
            .zip(&digests)
            .zip([("missing", 0), ("file", 1), ("file", 2)])
    {
        for part in [
            format!("source=\"{source}\""),
            format!("sha256=\"{digest}\""),
            format!("count={count}"),
        ] {
            assert!(line.contains(&part), "{part} in {line}");
        }
    }

    // A load that is refused hands nothing over.
    let good = std::fs::read_to_string(env.config_path()).unwrap();
    std::fs::write(env.config_path(), "listen = [").unwrap();
    env.request(&[]);
    gw.hup();
    gw.wait_log("config reload failed, keeping previous");
    // Nor does one that cannot be published.
    std::fs::write(env.config_path(), format!("{good}# new\n")).unwrap();
    let marker = env.state().join("applied-config");
    std::fs::remove_file(&marker).unwrap();
    std::fs::create_dir(&marker).unwrap();
    gw.hup();
    gw.wait_log("reload was not published");
    assert_eq!(handovers(&gw).len(), 3);
    assert_eq!(in_force(), json!(digests[2]));
    std::fs::remove_dir(&marker).unwrap();

    // Members this version does not know change nothing.
    let doc =
        json!({"version": 1, "write": "w", "withdrawing": [{"name": S2}], "names": [{"name": S1}]});
    env.write_requests(doc.to_string().as_bytes());
    reload_all(&gw);
    let part = report(&sock, None)["requests"]["in_force"].clone();
    assert_eq!((&part["count"], &part["skipped"]), (&json!(1), &json!(0)));
    assert_eq!(wanted(&sock, S2), Value::Null);
    env.finish();
}

#[test]
fn tg72_a_running_turn_keeps_its_entry_until_it_ends() {
    let (mut env, sock, _dir) = shop();
    env.timing.local_retry = 600_000;
    env.world.allow_orders(S1, 1);
    env.world.hold(Stage::Finalize, S1);
    env.write_config(&only_requests(&env));
    env.request(&[S1]);
    let gw = start(&env);
    env.world.wait_held(Stage::Finalize, S1);
    // The name leaves the list, and later a block takes it.
    let made = self_signed(&[S1], days(-1), days(80));
    let block = cert_entry(&env, S1, &made.cert_pem, &made.key_pem);
    for config in [only_requests(&env), site(&env, "none", &block, "")] {
        env.write_config(&config);
        env.request(&[]);
        reload_all(&gw);
        let answer = report(&sock, Some(S1));
        let entries = answer["wanted"].as_array().unwrap();
        assert_eq!(entries.len(), 1, "{answer}");
        assert_eq!(entries[0]["state"], "running");
        assert_eq!(entries[0]["declared_by"], "request");
        assert_eq!(entries[0]["issuer"], "http-01");
        assert_eq!(answer["requests"]["in_force"]["count"], 0);
    }
    env.write_config(&only_requests(&env));
    reload_all(&gw);
    env.world.release(Stage::Finalize, S1);
    assert!(eventually(WAIT, || wanted(&sock, S1) == Value::Null));
    gw.wait_log("superseded");
    assert!(!bundle_path(&env.state(), S1).exists());
    assert_eq!(report(&sock, None)["issuer"]["attempt_seq"], 1);

    // A turn that ends in its preparation.
    env.world.set_zone_error("example.com", true);
    env.write_config(&site(&env, "none", "", &pinned(&["example.com"])));
    reload_all(&gw);
    let entry = wait_state(&gw, &sock, "example.com", "local_retry");
    let last = &entry["last_attempt"];
    assert_eq!(
        (&last["state"], &last["kind"], &last["seq"]),
        (&json!("failed"), &json!("dns"), &Value::Null)
    );
    assert!(last["ended_unix"].as_u64().unwrap() >= now_unix() - 60);
    assert_eq!(report(&sock, None)["issuer"]["attempt_seq"], 1);
    env.finish();
}

#[test]
fn tg73_the_directory_of_a_host_is_looked_up_at_the_answer() {
    let (env, sock, _dir) = shop();
    env.world.allow_accounts(0);
    seed_bundle(&env.state(), S1, days(-1), days(80));
    let tried = name_dir(&env.state(), S2);
    std::fs::create_dir_all(&tried).unwrap();
    std::fs::write(tried.join("attempt.json"), "{}").unwrap();
    env.write_config(&only_requests(&env));
    let _gw = start(&env);
    let directory = |host: &str| report(&sock, Some(host))["host"]["directory"].clone();
    assert_eq!(directory(S1), true);
    assert_eq!(directory(S2), true);
    assert_eq!(directory(S3), false);
    std::fs::remove_dir_all(&tried).unwrap();
    assert_eq!(directory(S2), false, "with no reload");
    std::fs::create_dir(&tried).unwrap();
    assert_eq!(directory(S2), true, "an empty one");
    {
        let _held = lock(&env);
        let asked = std::time::Instant::now();
        assert_eq!(directory(S1), true);
        assert!(asked.elapsed() < Duration::from_secs(1));
    }
    assert!(report(&sock, None).get("host").is_none());
    // Each of these would be a directory that is there, taken as a path.
    for text in [
        "..",
        ".",
        "../names",
        "S1.EXAMPLE.COM",
        "s1.example.com/",
        "_wildcard.x",
    ] {
        assert_eq!(directory(text), false, "{text}");
    }
    // Something that is not a directory, and a store that cannot be asked:
    // no answer, and not "no".
    std::fs::remove_dir(&tried).unwrap();
    std::fs::write(&tried, "a file").unwrap();
    let ask = |host: &str| format!("{{\"v\":1,\"op\":\"certificates\",\"host\":\"{host}\"}}\n");
    assert_eq!(error_of(&sock, &ask(S2)), "unavailable");
    let names = env.state().join("acme/names");
    let aside = env.state().join("aside");
    std::fs::rename(&names, &aside).unwrap();
    std::fs::write(&names, "a file").unwrap();
    assert_eq!(error_of(&sock, &ask(S3)), "unavailable");
    std::fs::remove_file(&names).unwrap();
    std::fs::rename(&aside, &names).unwrap();
    assert_eq!(directory(S1), true);
    env.finish();
}

// ── What the review asked for beside the cases above ─────────────────────────

/// The example file is valid as it is, and so are the blocks in its comments.
#[test]
fn g11_the_example_configuration_is_valid_with_its_optional_blocks() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../systemd/gateway.toml.example");
    let text = std::fs::read_to_string(path).unwrap();
    let env = Env::new();
    let check = |text: &str| {
        std::fs::write(env.config_path(), text).unwrap();
        rows(&config_check(&env.config_path()).unwrap())
    };
    let plain = check(&text);
    assert_eq!(plain["vm.worldtree.network"]["issuer"], "dns-01");
    assert!(text.contains("\ncertificates = \"dns-01\""));

    // Take the comment sign from two blocks.
    let mut full = String::new();
    let mut inside = false;
    let mut block = String::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("# ") {
            if rest == "[[domain]]" || rest == "[[cert]]" {
                inside = true;
            }
            if inside {
                block += &format!("{rest}\n");
                continue;
            }
        } else {
            inside = false;
        }
        full += &format!("{line}\n");
    }
    let full = check(&(full + &block));
    assert_eq!(full["client.example"]["issuer"], "http-01");
    assert_eq!(full["zine.identikey.io"]["issuer"], "manual");
    assert_eq!(full.len(), plain.len() + 2);
    env.finish();
}

#[test]
fn tg01_a_name_that_is_already_authorized_needs_no_answer() {
    let (env, _sock, _dir) = shop();
    env.world.allow_orders(S1, 1);
    env.world.set_authorized(S1);
    env.write_config(&only_requests(&env));
    env.request(&[S1]);
    let gw = start(&env);
    let leaf = issued(&env, S1, 1);
    served(&gw, S1, &leaf);
    assert_eq!(env.world.count(|ev| matches!(ev, Ev::Fetched { .. })), 0);
    env.finish();
}

/// The CA answers an order for one exact name with an authorization of the
/// names below it. It proves nothing, already valid or not.
#[test]
fn tg38_a_wildcard_authorization_proves_no_order_for_the_exact_name() {
    for valid in [true, false] {
        let (env, sock, _dir) = shop();
        env.world.allow_orders(S1, 1);
        env.world.allow_orders(S2, 1);
        env.world.answer_with_wildcard(S1);
        if valid {
            env.world.set_authorized(S1);
            env.world.set_authorized(S2);
        }
        env.write_config(&only_requests(&env));
        env.request(&[S1, S2]);
        let gw = start(&env);
        let last = wait_attempt(&gw, &sock, S1, "failed");
        assert_eq!(last["kind"], "ca_error", "valid: {valid}");
        assert!(!bundle_path(&env.state(), S1).exists());
        // The other name's authorization is its own, and it is issued.
        let leaf = issued(&env, S2, 1);
        served(&gw, S2, &leaf);
        settle(&env);
        let of_s1 =
            |ev: &Ev| matches!(ev, Ev::ChallengeReady(name) | Ev::Finalize(name) if name == S1);
        assert_eq!(env.world.count(of_s1), 0, "valid: {valid}");
        assert_eq!(orders(&env).len(), 2);
        env.finish();
    }
}

/// Under DNS-01 the same member is what a wildcard's authorization has to say.
#[test]
fn tg38_a_wildcard_under_dns01_is_issued_from_either_authorization() {
    for valid in [true, false] {
        let (env, _sock, _dir) = shop();
        let wild = "*.example.com";
        env.world.allow_orders(wild, 1);
        if valid {
            env.world.set_authorized(wild);
        }
        env.write_config(&site(&env, "none", "", &pinned(&[wild])));
        let gw = start(&env);
        let leaf = issued(&env, wild, 1);
        served(&gw, "x.example.com", &leaf);
        env.finish();
    }
}

#[test]
fn tg05_an_http01_apex_orders_its_alias_and_not_its_wildcard() {
    let (env, sock, _dir) = shop();
    env.world.allow_orders("example.com", 1);
    env.world.allow_orders("vm.example.com", 1);
    env.write_config(&format!(
        "{}certificates = \"http-01\"\n[[alias]]\napex = \"example.com\"\nsubdomain = \"vm\"\nnode = \"{}\"\n{}",
        domain("example.com", "none", Some(true)),
        node_id(),
        env.acme("")
    ));
    let gw = start(&env);
    for name in ["example.com", "vm.example.com"] {
        let leaf = issued(&env, name, 1);
        served(&gw, name, &leaf);
        assert_eq!(authority(&env, name).as_deref(), Some("http-01\n"));
    }
    settle(&env);
    let mut ordered = orders(&env);
    ordered.sort();
    assert_eq!(ordered, ["example.com", "vm.example.com"]);
    assert_eq!(cloudflare_calls(&env), 0);
    let wildcard = wanted(&sock, "*.example.com");
    assert_eq!(wildcard["issuer"], Value::Null);
    assert_eq!(wildcard["state"], "reserved");
    env.finish();
}

/// ACME is turned off, or the CA changes, while the order of a requested name
/// is open. The name is still requested, so its certificate is stored.
#[test]
fn tg46_a_request_order_outlives_acme_off_and_a_change_of_the_ca() {
    for off in [true, false] {
        let (env, sock, _dir) = shop();
        env.world.allow_orders(S1, 1);
        env.world.hold(Stage::CertFetch, S1);
        env.write_config(&only_requests(&env));
        env.request(&[S1]);
        let gw = start(&env);
        env.world.wait_held(Stage::CertFetch, S1);
        let next = if off {
            domain("example.com", "none", Some(false))
        } else {
            only_requests(&env)
        };
        env.write_config(&next);
        if !off {
            let text = std::fs::read_to_string(env.config_path()).unwrap();
            let moved = env.world.directory_url();
            let text = text.replace(&moved, &format!("{moved}?other"));
            std::fs::write(env.config_path(), text).unwrap();
        }
        reload_all(&gw);
        env.world.release(Stage::CertFetch, S1);
        gw.wait_log("certificate stored");
        assert_eq!(authority(&env, S1).as_deref(), Some("request\n"));
        let leaf = issued(&env, S1, 1);
        if off {
            let fixed = fingerprint(&env.static_cert.der);
            settle(&env);
            assert_eq!(tls_fp(gw.tls, S1), Ok(fixed), "served with ACME off");
            assert_eq!(report(&sock, Some(S1))["host"]["covered"], false);
        } else {
            served(&gw, S1, &leaf);
        }
        settle(&env);
        assert_eq!(orders(&env), [S1]);
        env.finish();
    }
}
