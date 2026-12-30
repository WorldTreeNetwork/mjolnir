//! The real `mjolnir-gateway` binary on loopback, against a stand-in CA and a
//! stand-in Cloudflare that fail the test on any account, order or delete it
//! did not allow. Nothing here reaches a real CA, Cloudflare or relay.
//!
//! Run with plain `cargo test -p mjolnir-gateway`. That builds the binary with
//! the `issuance-test-hooks` feature through the crate's dev-dependency on
//! itself. A build without the feature does not compile these tests, and a
//! release build with it does not compile at all.

mod fakes;
mod harness;
mod serving;

use std::net::SocketAddr;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use fakes::{Ev, Leaf, Stage};
use harness::*;

const WAIT: Duration = Duration::from_secs(30);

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

fn pinned(names: &[&str]) -> String {
    let list: Vec<String> = names.iter().map(|name| format!("\"{name}\"")).collect();
    format!("domains = [{}]", list.join(", "))
}

/// A pass interval no test outlives, as in production, where the next pass is
/// twelve hours away. With it only the pass a start or a reload begins can
/// make progress: nothing a pass leaves undone is picked up by the next.
const ONE_PASS: u64 = 600_000;

/// Let several issuance passes run. With [`ONE_PASS`], let the one finish.
fn settle(env: &Env) {
    std::thread::sleep(Duration::from_millis(env.timing.pass.min(400) * 5 + 300));
}

/// Wait until the CA has issued `count` leaves for `name`; return the last.
fn issued(env: &Env, name: &str, count: usize) -> Vec<u8> {
    wait_for(WAIT, || {
        let all = env.world.issued(name);
        (all.len() >= count).then(|| all[count - 1].clone())
    })
    .unwrap_or_else(|| {
        panic!(
            "the CA never issued certificate {count} for {name}. Events: {:?}",
            env.world.events()
        )
    })
}

/// Wait until TLS for `sni` presents exactly `der`.
fn served(gw: &Gw, sni: &str, der: &[u8]) {
    let want = fingerprint(der);
    let mut last = Err("never tried".to_owned());
    let ok = eventually(WAIT, || {
        last = tls_fp(gw.tls, sni);
        last.as_deref() == Ok(want.as_str())
    });
    assert!(
        ok,
        "{sni} is not served with the expected certificate {want}; last saw {last:?}\n{}",
        gw.log()
    );
}

fn index_of(events: &[Ev], matches: impl Fn(&Ev) -> bool) -> Option<usize> {
    events.iter().position(matches)
}

// ── 1. A new certificate is served, with and without a restart ───────────────

#[test]
fn t01_issued_certificate_is_served_by_fingerprint_without_and_after_a_restart() {
    let env = Env::new();
    env.world.allow_orders("a.example.com", 1);
    env.write_config(&format!(
        "{}{}",
        domain("example.com", "none", Some(false)),
        env.acme(&pinned(&["a.example.com"]))
    ));
    let mut gw = env.start();
    let leaf = issued(&env, "a.example.com", 1);
    served(&gw, "a.example.com", &leaf);
    assert!(gw.running(), "the gateway restarted or exited");
    assert!(
        !gw.log().contains("gateway starting\n")
            || gw.log().matches("gateway starting").count() == 1
    );

    // The stored bundle is the key and the chain, private to the owner.
    let bundle = bundle_path(&env.state(), "a.example.com");
    let mode = std::fs::metadata(&bundle).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "bundle mode");
    let attempt = name_dir(&env.state(), "a.example.com").join("attempt.json");
    assert!(
        eventually(WAIT, || !attempt.exists()),
        "the attempt record stayed after the certificate was stored"
    );

    gw.kill();
    let gw = env.start();
    // The first handshake after the restart already has the certificate.
    assert_eq!(
        tls_fp(gw.tls, "a.example.com"),
        Ok(fingerprint(&leaf)),
        "the restart did not serve the stored certificate\n{}",
        gw.log()
    );
    settle(&env);
    assert_eq!(env.world.orders_for("a.example.com"), 1);
    assert_eq!(env.world.count(|ev| *ev == Ev::NewAccount), 1);
    env.finish();
}

// ── 2. One name fails or hangs; the next is still served ─────────────────────

#[test]
fn t02_first_name_fails_and_the_second_is_served() {
    let mut env = Env::new();
    env.timing.pass = ONE_PASS;
    env.world.allow_orders("bad.example.com", 1);
    env.world.allow_orders("good.example.com", 1);
    env.world.set_order_error("bad.example.com", 400, None);
    env.write_config(&format!(
        "{}{}",
        domain("example.com", "none", Some(false)),
        env.acme(&pinned(&["bad.example.com", "good.example.com"]))
    ));
    let gw = env.start();
    let leaf = issued(&env, "good.example.com", 1);
    served(&gw, "good.example.com", &leaf);
    let events = env.world.events();
    let bad = index_of(&events, |ev| *ev == Ev::NewOrder("bad.example.com".into()));
    let good = index_of(&events, |ev| *ev == Ev::NewOrder("good.example.com".into()));
    assert!(
        bad < good,
        "the failing name was not tried first: {events:?}"
    );
    assert!(!bundle_path(&env.state(), "bad.example.com").exists());
    gw.wait_log("bad.example.com");
    env.finish();
}

#[test]
fn t02_first_name_hangs_and_the_second_is_served_within_the_budget() {
    let mut env = Env::new();
    // Only the attempt budget can end the first order: one HTTP call may take
    // far longer than the budget.
    env.timing.budget = 4_000;
    env.timing.http = 120_000;
    env.timing.pass = ONE_PASS;
    env.world.allow_orders("slow.example.com", 1);
    env.world.allow_orders("fast.example.com", 1);
    env.world.hang(Stage::NewOrder, "slow.example.com");
    let kept = seed_bundle(&env.state(), "kept.example.com", days(-1), days(80));
    let site = backend("site");
    env.write_config(&format!(
        "{}{}{}",
        domain("example.com", "none", Some(false)),
        route("example.com", "site", site),
        env.acme(&pinned(&[
            "slow.example.com",
            "fast.example.com",
            "kept.example.com"
        ]))
    ));
    let gw = env.start();
    env.world.wait_count("the hanging order", 1, |ev| {
        *ev == Ev::NewOrder("slow.example.com".into())
    });
    // While the order hangs, the gateway serves.
    assert_eq!(
        tls_fp(gw.tls, "kept.example.com"),
        Ok(fingerprint(&kept.der))
    );
    assert_eq!(
        http_get(gw.plain, "site.example.com"),
        Some((200, "site".into()))
    );
    let leaf = issued(&env, "fast.example.com", 1);
    served(&gw, "fast.example.com", &leaf);
    let timed = env.world.timed_events();
    let at = |name: &str| {
        timed
            .iter()
            .find(|(_, ev)| *ev == Ev::NewOrder(name.into()))
            .map(|(when, _)| *when)
            .unwrap()
    };
    let waited = at("fast.example.com").duration_since(at("slow.example.com"));
    assert!(
        waited <= Duration::from_millis(env.timing.budget + 2_500),
        "the next name waited {waited:?} behind a hanging order; the budget is {} ms",
        env.timing.budget
    );
    env.finish();
}

// ── 3. Production's upgrade ─────────────────────────────────────────────────

#[test]
fn t03_upgrade_moves_six_pinned_names_off_the_combined_certificate() {
    let mut env = Env::new();
    env.timing.pass = ONE_PASS;
    // (pinned name, a hostname that name covers)
    let pins: [(&str, &str); 6] = [
        ("example.com", "example.com"),
        ("*.example.com", "x.example.com"),
        ("vm.example.com", "vm.example.com"),
        ("*.vm.example.com", "node.vm.example.com"),
        ("park.example.com", "park.example.com"),
        ("*.sites.example.com", "blog.sites.example.com"),
    ];
    let names: Vec<&str> = pins.iter().map(|(name, _)| *name).collect();
    let combined = seed_combined(&env.state(), &names, days(60));
    seed_account(&env.state(), &env.world.directory_url());
    env.world.allow_accounts(0);
    for name in &names {
        env.world.allow_orders(name, 1);
        env.world.hold(Stage::Finalize, name);
    }
    let acme_dir = env.state().join("acme");
    let old_files = [
        "fullchain.pem",
        "privkey.pem",
        "metadata.json",
        "account.json",
    ];
    let snapshot = |dir: &Path| -> Vec<(Vec<u8>, u32, SystemTime)> {
        old_files
            .iter()
            .map(|file| {
                let path = dir.join(file);
                let meta = std::fs::metadata(&path).unwrap();
                (
                    std::fs::read(&path).unwrap(),
                    meta.permissions().mode() & 0o777,
                    meta.modified().unwrap(),
                )
            })
            .collect()
    };
    let before = snapshot(&acme_dir);
    assert!(!acme_dir.join("names").exists(), "no per-name store yet");

    env.write_config(&format!(
        "{}{}",
        domain("example.com", "iroh", None),
        env.acme(&pinned(&names))
    ));
    let gw = env.start();

    // Every name is served by the combined certificate at once.
    for (_, host) in &pins {
        assert_eq!(
            tls_fp(gw.tls, host),
            Ok(fingerprint(&combined.der)),
            "{host} right after the upgrade"
        );
    }

    // From here on, handshake every name without pause and keep every failure.
    let stop = Arc::new(AtomicBool::new(false));
    let failures = Arc::new(Mutex::new(Vec::<String>::new()));
    let prober = {
        let (stop, failures, port) = (Arc::clone(&stop), Arc::clone(&failures), gw.tls);
        let hosts: Vec<String> = pins.iter().map(|(_, host)| (*host).to_owned()).collect();
        std::thread::spawn(move || {
            let mut handshakes = 0u32;
            while !stop.load(Ordering::Relaxed) {
                for host in &hosts {
                    handshakes += 1;
                    if let Err(err) = tls_leaf(port, Some(host)) {
                        failures.lock().unwrap().push(format!("{host}: {err}"));
                    }
                }
            }
            handshakes
        })
    };

    // The certificate D5 selects for `host` once `have` holds each issued leaf.
    let expected = |host: &str, have: &[(&str, Vec<u8>)]| -> String {
        let own = have.iter().find(|(name, _)| *name == host);
        let wildcard = host
            .split_once('.')
            .map(|(_, parent)| format!("*.{parent}"))
            .and_then(|wild| have.iter().find(|(name, _)| *name == wild));
        match own.or(wildcard) {
            Some((_, der)) => fingerprint(der),
            None => fingerprint(&combined.der),
        }
    };

    let mut have: Vec<(&str, Vec<u8>)> = Vec::new();
    for (name, host) in &pins {
        env.world.wait_held(Stage::Finalize, name);
        // Names not issued yet are still on the combined certificate, and the
        // names already issued are on their own.
        for (_, other) in &pins {
            assert_eq!(
                tls_fp(gw.tls, other),
                Ok(expected(other, &have)),
                "{other} while {name} is being issued"
            );
        }
        env.world.release(Stage::Finalize, name);
        let leaf = issued(&env, name, 1);
        served(&gw, host, &leaf);
        have.push((name, leaf));
    }
    for (name, host) in &pins {
        let own = &have.iter().find(|(n, _)| n == name).unwrap().1;
        assert_eq!(
            tls_fp(gw.tls, host),
            Ok(fingerprint(own)),
            "{host} at the end"
        );
    }

    // A reload in the new layout changes nothing a client sees.
    gw.hup();
    gw.wait_log("route table swapped");
    stop.store(true, Ordering::Relaxed);
    let handshakes = prober.join().unwrap();
    let failures = failures.lock().unwrap().clone();
    assert!(
        handshakes > 50,
        "the prober made only {handshakes} handshakes"
    );
    assert!(
        failures.is_empty(),
        "{} of {handshakes} handshakes failed during the upgrade: {:?}",
        failures.len(),
        &failures[..failures.len().min(5)]
    );

    // The old binary's files are byte for byte what they were, so it can be
    // put back. Nothing else was written beside them but the per-name store.
    assert!(
        snapshot(&acme_dir) == before,
        "a file the previous binary reads was changed"
    );
    let mut top: Vec<String> = std::fs::read_dir(&acme_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    top.sort();
    assert_eq!(
        top,
        [
            "account.json",
            "fullchain.pem",
            "metadata.json",
            "names",
            "privkey.pem",
            // Beside `names/`, where the previous binary does not look.
            "store.lock"
        ]
    );
    env.finish();
}

// ── 4. A reload and an issuance at the same time ─────────────────────────────

/// Hold the publisher inside a reload at `step`, finish an issuance meanwhile,
/// then let go. Both the new route and the new certificate must be live, and
/// the marker must name the live table.
fn reload_held_while_a_certificate_arrives(step: &str) {
    let env = Env::new().with_gate();
    env.world.allow_orders("a.example.com", 1);
    env.world.hold(Stage::CertFetch, "a.example.com");
    let (old, new) = (backend("old"), backend("new"));
    let first = format!(
        "{}{}{}",
        domain("example.com", "none", Some(false)),
        route("example.com", "old", old),
        env.acme(&pinned(&["a.example.com"]))
    );
    env.write_config(&first);
    let gw = env.start();
    env.world.wait_held(Stage::CertFetch, "a.example.com");

    env.gate().hold(step);
    env.write_config(&format!("{first}{}", route("example.com", "new", new)));
    gw.hup();
    env.gate().wait_at(step);
    // Serving does not wait for the publisher.
    assert_eq!(
        http_get(gw.plain, "old.example.com"),
        Some((200, "old".into()))
    );

    // The certificate is stored and handed over while the publisher is held.
    env.world.release(Stage::CertFetch, "a.example.com");
    let leaf = issued(&env, "a.example.com", 1);
    gw.wait_log("certificate stored");
    env.gate().pass(step);

    served(&gw, "a.example.com", &leaf);
    assert!(
        eventually(WAIT, || http_get(gw.plain, "new.example.com")
            == Some((200, "new".into()))),
        "the new route is not live\n{}",
        gw.log()
    );
    assert!(
        eventually(WAIT, || gw.marker() == Some(gw.disk_marker())),
        "the marker {:?} does not name the live table {:?}",
        gw.marker(),
        gw.disk_marker()
    );
    // Still both, after everything queued has been applied.
    settle(&env);
    assert_eq!(tls_fp(gw.tls, "a.example.com"), Ok(fingerprint(&leaf)));
    assert_eq!(
        http_get(gw.plain, "new.example.com"),
        Some((200, "new".into()))
    );
    assert_eq!(gw.marker(), Some(gw.disk_marker()));
    env.finish();
}

#[test]
fn t04_reload_held_at_start_while_a_certificate_arrives() {
    reload_held_while_a_certificate_arrives("reload:start");
}

#[test]
fn t04_reload_held_after_build_while_a_certificate_arrives() {
    reload_held_while_a_certificate_arrives("reload:built");
}

#[test]
fn t04_reload_held_after_staging_while_a_certificate_arrives() {
    reload_held_while_a_certificate_arrives("publish:staged");
}

#[test]
fn t04_reload_held_after_clearing_while_a_certificate_arrives() {
    reload_held_while_a_certificate_arrives("publish:cleared");
}

#[test]
fn t04_reload_held_after_swap_while_a_certificate_arrives() {
    reload_held_while_a_certificate_arrives("publish:swapped");
}

#[test]
fn t04_reload_held_after_commit_while_a_certificate_arrives() {
    reload_held_while_a_certificate_arrives("reload:done");
}

/// The other order: hold the publisher while it publishes a certificate, and
/// send the reload meanwhile.
fn certificate_held_while_a_reload_arrives(step: &str) {
    let env = Env::new().with_gate();
    env.world.allow_orders("a.example.com", 1);
    let (old, new) = (backend("old"), backend("new"));
    let first = format!(
        "{}{}{}",
        domain("example.com", "none", Some(false)),
        route("example.com", "old", old),
        env.acme(&pinned(&["a.example.com"]))
    );
    env.write_config(&first);
    env.gate().hold(step);
    let gw = env.start();
    env.gate().wait_at(step);
    let leaf = issued(&env, "a.example.com", 1);

    env.write_config(&format!("{first}{}", route("example.com", "new", new)));
    gw.hup();
    gw.wait_log("SIGHUP received");
    assert_eq!(
        http_get(gw.plain, "old.example.com"),
        Some((200, "old".into()))
    );
    env.gate().pass(step);

    served(&gw, "a.example.com", &leaf);
    assert!(
        eventually(WAIT, || http_get(gw.plain, "new.example.com")
            == Some((200, "new".into()))),
        "the new route is not live\n{}",
        gw.log()
    );
    assert!(eventually(WAIT, || gw.marker() == Some(gw.disk_marker())));
    settle(&env);
    assert_eq!(tls_fp(gw.tls, "a.example.com"), Ok(fingerprint(&leaf)));
    assert_eq!(gw.marker(), Some(gw.disk_marker()));
    env.finish();
}

#[test]
fn t04_certificate_held_before_it_is_published_while_a_reload_arrives() {
    certificate_held_while_a_reload_arrives("cert:start");
}

#[test]
fn t04_certificate_held_after_it_is_published_while_a_reload_arrives() {
    certificate_held_while_a_reload_arrives("cert:served");
}

#[test]
fn t04_a_signal_during_a_reload_is_applied_afterwards() {
    let env = Env::new().with_gate();
    let (two, three) = (backend("two"), backend("three"));
    let first = domain("example.com", "none", Some(false));
    env.write_config(&first);
    let gw = env.start();

    env.gate().hold("reload:built");
    env.write_config(&format!("{first}{}", route("example.com", "v", two)));
    gw.hup();
    env.gate().wait_at("reload:built");
    // The second config arrives while the first reload is in the publisher.
    env.write_config(&format!("{first}{}", route("example.com", "v", three)));
    gw.hup();
    assert!(eventually(WAIT, || gw
        .log()
        .matches("SIGHUP received")
        .count()
        == 2));
    env.gate().pass("reload:built");

    assert!(
        eventually(WAIT, || http_get(gw.plain, "v.example.com")
            == Some((200, "three".into()))),
        "the signal that arrived during a reload was lost\n{}",
        gw.log()
    );
    assert!(eventually(WAIT, || gw.marker() == Some(gw.disk_marker())));
    env.finish();
}

// ── 5. The applied-config marker ─────────────────────────────────────────────

/// Steps the publisher announced after the `nth` `reload:start`.
fn steps_of_reload(env: &Env, nth: usize) -> Vec<String> {
    let seen = env.gate().seen();
    let start = seen
        .iter()
        .enumerate()
        .filter(|(_, step)| *step == "reload:start")
        .nth(nth - 1)
        .map(|(index, _)| index)
        .expect("that reload started");
    seen[start..].to_vec()
}

fn wait_reload_done(env: &Env, nth: usize) {
    assert!(
        eventually(WAIT, || {
            env.gate()
                .seen()
                .iter()
                .filter(|step| *step == "reload:done")
                .count()
                >= nth
        }),
        "reload {nth} never finished; the publisher announced {:?}",
        env.gate().seen()
    );
}

#[test]
fn t05_marker_after_boot_a_changed_reload_and_an_unchanged_reload() {
    let env = Env::new().with_gate();
    let body = domain("example.com", "none", Some(false));
    env.write_config(&body);
    let gw = env.start();

    // Boot: the digest, a newline, mode 0644.
    assert!(eventually(WAIT, || gw.marker().is_some()));
    let boot = gw.marker().unwrap();
    assert_eq!(boot, gw.disk_marker());
    assert_eq!(boot.len(), 65);
    assert!(boot[..64]
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
    assert!(boot.ends_with('\n'));
    assert_eq!(gw.marker_mode(), Some(0o644));

    // A changed reload: a comment is enough to change the digest.
    env.write_config(&format!("{body}# publication 2\n"));
    gw.hup();
    wait_reload_done(&env, 1);
    let changed = gw.marker().unwrap();
    assert_ne!(changed, boot);
    assert_eq!(changed, gw.disk_marker());
    assert_eq!(gw.marker_mode(), Some(0o644));

    // An unchanged reload does not touch the file at all.
    let path = gw.state.join("applied-config");
    let meta = std::fs::metadata(&path).unwrap();
    gw.hup();
    wait_reload_done(&env, 2);
    assert_eq!(
        steps_of_reload(&env, 2),
        [
            "reload:start",
            "reload:base_read",
            "reload:built",
            "reload:done"
        ],
        "an unchanged reload went through the marker steps"
    );
    let after = std::fs::metadata(&path).unwrap();
    assert_eq!(after.ino(), meta.ino(), "the marker file was replaced");
    assert_eq!(after.modified().unwrap(), meta.modified().unwrap());
    assert_eq!(gw.marker().unwrap(), changed);
    env.finish();
}

#[test]
fn t05_marker_after_a_burst_of_forty_signals() {
    let env = Env::new();
    let apex = domain("example.com", "none", Some(false));
    // Variant i routes probe.example.com to backend i.
    let backends: Vec<SocketAddr> = (0..=40)
        .map(|i| backend(Box::leak(i.to_string().into_boxed_str())))
        .collect();
    let variant = |i: usize| {
        env.config_text(&format!(
            "{apex}{}",
            route("example.com", "probe", backends[i])
        ))
    };
    let marker_of = |i: usize| {
        format!(
            "{}\n",
            mjolnir_gateway::config::config_digest(variant(i).as_bytes(), &[])
        )
    };
    std::fs::write(env.config_path(), variant(0)).unwrap();
    let gw = env.start();
    assert!(eventually(WAIT, || gw.marker() == Some(marker_of(0))));

    // While the burst runs: whenever the marker names variant i before and
    // after a request, that request was answered by variant i.
    let stop = Arc::new(AtomicBool::new(false));
    let wrong = Arc::new(Mutex::new(Vec::<String>::new()));
    let sampler = {
        let (stop, wrong) = (Arc::clone(&stop), Arc::clone(&wrong));
        let markers: Vec<String> = (0..=40).map(marker_of).collect();
        let (state, port) = (gw.state.clone(), gw.plain);
        std::thread::spawn(move || {
            let read = || std::fs::read_to_string(state.join("applied-config")).ok();
            let mut checked = 0u32;
            while !stop.load(Ordering::Relaxed) {
                let before = read();
                let answer = http_get(port, "probe.example.com");
                let after = read();
                let Some(index) = before
                    .as_ref()
                    .filter(|_| before == after)
                    .and_then(|marker| markers.iter().position(|m| m == marker))
                else {
                    continue;
                };
                checked += 1;
                if answer != Some((200, index.to_string())) {
                    wrong.lock().unwrap().push(format!(
                        "the marker named variant {index} while the gateway answered {answer:?}"
                    ));
                }
            }
            checked
        })
    };
    for i in 1..=40 {
        std::fs::write(env.config_path(), variant(i)).unwrap();
        gw.hup();
        if i % 8 == 0 {
            std::thread::sleep(Duration::from_millis(30));
        }
    }
    assert!(
        eventually(WAIT, || gw.marker() == Some(marker_of(40))),
        "after the burst the marker is {:?}, not the last config",
        gw.marker()
    );
    assert_eq!(
        http_get(gw.plain, "probe.example.com"),
        Some((200, "40".into()))
    );
    std::thread::sleep(Duration::from_millis(300));
    stop.store(true, Ordering::Relaxed);
    let checked = sampler.join().unwrap();
    assert!(checked > 0, "the sampler never saw a stable marker");
    assert_eq!(*wrong.lock().unwrap(), Vec::<String>::new());
    assert_eq!(gw.marker(), Some(marker_of(40)));
    assert_eq!(gw.marker(), Some(gw.disk_marker()));
    assert_eq!(gw.marker_mode(), Some(0o644));
    env.finish();
}

#[test]
fn t05_marker_keeps_the_live_digest_after_a_rejected_reload() {
    let env = Env::new();
    let site = backend("site");
    let good = format!(
        "{}{}",
        domain("example.com", "none", Some(false)),
        route("example.com", "site", site)
    );
    env.write_config(&good);
    let gw = env.start();
    assert!(eventually(WAIT, || gw.marker().is_some()));
    let live = gw.marker().unwrap();

    // A config the gateway refuses.
    env.write_config(&domain("*.example.com", "none", None));
    gw.hup();
    gw.wait_log("config reload failed");
    assert_eq!(gw.marker().unwrap(), live);
    assert_eq!(
        http_get(gw.plain, "site.example.com"),
        Some((200, "site".into()))
    );

    // A config file that is gone.
    std::fs::remove_file(env.config_path()).unwrap();
    gw.hup();
    assert!(eventually(WAIT, || gw
        .log()
        .matches("config reload failed")
        .count()
        == 2));
    assert_eq!(gw.marker().unwrap(), live);
    assert_eq!(
        http_get(gw.plain, "site.example.com"),
        Some((200, "site".into()))
    );
    env.finish();
}

#[test]
fn t05_marker_is_never_present_for_a_table_that_is_not_live() {
    let env = Env::new().with_gate();
    let (one, two) = (backend("one"), backend("two"));
    let apex = domain("example.com", "none", Some(false));
    env.write_config(&format!("{apex}{}", route("example.com", "v", one)));
    let gw = env.start();
    assert!(eventually(WAIT, || gw.marker().is_some()));
    let first = gw.marker().unwrap();

    env.gate().hold("publish:staged");
    env.gate().hold("publish:swapped");
    env.write_config(&format!("{apex}{}", route("example.com", "v", two)));
    let second = gw.disk_marker();
    gw.hup();

    // Staged, not swapped: the old table is live and the marker names it.
    env.gate().wait_at("publish:staged");
    assert_eq!(
        http_get(gw.plain, "v.example.com"),
        Some((200, "one".into()))
    );
    assert_eq!(gw.marker(), Some(first.clone()));
    env.gate().pass("publish:staged");

    // Swapped, marker not yet written: the new table is live, and no marker
    // may still name the old one.
    env.gate().wait_at("publish:swapped");
    assert_eq!(
        http_get(gw.plain, "v.example.com"),
        Some((200, "two".into()))
    );
    assert_eq!(
        gw.marker(),
        None,
        "the marker still vouches for a table that is no longer live"
    );
    env.gate().pass("publish:swapped");

    wait_reload_done(&env, 1);
    assert_eq!(gw.marker(), Some(second));
    assert_eq!(gw.marker_mode(), Some(0o644));
    env.finish();
}

#[test]
fn t05_reload_is_refused_when_the_marker_cannot_be_replaced() {
    let env = Env::new().with_gate();
    let (one, two) = (backend("one"), backend("two"));
    let apex = domain("example.com", "none", Some(false));
    env.write_config(&format!("{apex}{}", route("example.com", "v", one)));
    let gw = env.start();
    assert!(eventually(WAIT, || gw.marker().is_some()));
    let first = gw.marker().unwrap();
    let marker = gw.state.join("applied-config");

    // The state directory refuses new files, as a full or read-only disk does.
    // Root is not stopped by the mode, so this half needs an ordinary user.
    std::fs::set_permissions(&gw.state, std::fs::Permissions::from_mode(0o555)).unwrap();
    let restricted = std::fs::write(gw.state.join("probe"), b"").is_err();
    env.write_config(&format!("{apex}{}", route("example.com", "v", two)));
    gw.hup();
    wait_reload_done(&env, 1);
    std::fs::set_permissions(&gw.state, std::fs::Permissions::from_mode(0o755)).unwrap();
    if restricted {
        assert_eq!(
            http_get(gw.plain, "v.example.com"),
            Some((200, "one".into()))
        );
        assert_eq!(gw.marker(), Some(first.clone()), "the marker changed");
        gw.wait_log("reload was not published");
    } else {
        eprintln!("running as root: the read-only state directory case was not exercised");
        let _ = std::fs::remove_file(gw.state.join("probe"));
    }

    // Something that cannot be replaced sits where the marker belongs. This
    // stops root as well.
    let _ = std::fs::remove_file(&marker);
    std::fs::create_dir(&marker).unwrap();
    std::fs::write(marker.join("keep"), b"").unwrap();
    env.write_config(&format!(
        "{apex}{}# again\n",
        route("example.com", "v", two)
    ));
    let refused_from = if restricted { "one" } else { "two" };
    gw.hup();
    wait_reload_done(&env, 2);
    assert_eq!(
        http_get(gw.plain, "v.example.com"),
        Some((200, refused_from.into())),
        "a reload was applied although its marker could not be written"
    );
    assert_eq!(gw.marker(), None);

    // Once the marker can be written again, the next reload is applied.
    std::fs::remove_dir_all(&marker).unwrap();
    gw.hup();
    wait_reload_done(&env, 3);
    assert_eq!(
        http_get(gw.plain, "v.example.com"),
        Some((200, "two".into()))
    );
    assert_eq!(gw.marker(), Some(gw.disk_marker()));
    env.finish();
}

#[test]
fn t05_marker_write_that_fails_after_the_swap_leaves_no_marker_and_is_retried() {
    let env = Env::new().with_gate();
    let (one, two) = (backend("one"), backend("two"));
    let apex = domain("example.com", "none", Some(false));
    env.write_config(&format!("{apex}{}", route("example.com", "v", one)));
    let gw = env.start();
    assert!(eventually(WAIT, || gw.marker().is_some()));
    let marker = gw.state.join("applied-config");

    env.gate().hold("publish:swapped");
    env.write_config(&format!("{apex}{}", route("example.com", "v", two)));
    gw.hup();
    env.gate().wait_at("publish:swapped");
    // The new table is live. Now the rename of the marker cannot succeed.
    assert!(!marker.exists());
    std::fs::create_dir(&marker).unwrap();
    std::fs::write(marker.join("keep"), b"").unwrap();
    env.gate().pass("publish:swapped");
    wait_reload_done(&env, 1);

    assert_eq!(
        http_get(gw.plain, "v.example.com"),
        Some((200, "two".into()))
    );
    assert_eq!(gw.marker(), None, "nothing may vouch while the write fails");
    gw.wait_log("applied-config was not written");

    // The gateway keeps trying on its own, with no further signal.
    std::fs::remove_dir_all(&marker).unwrap();
    assert!(
        eventually(WAIT, || gw.marker() == Some(gw.disk_marker())),
        "the marker was never written after the failure cleared\n{}",
        gw.log()
    );
    assert_eq!(gw.marker_mode(), Some(0o644));
    assert_eq!(
        http_get(gw.plain, "v.example.com"),
        Some((200, "two".into()))
    );
    env.finish();
}

#[test]
fn t05_a_marker_left_by_an_earlier_process_does_not_survive_startup() {
    let env = Env::new().with_gate();
    let path = env.write_config(&domain("example.com", "none", Some(false)));
    // The earlier process served this very configuration, so its marker is
    // the digest a controller is waiting for. It must not be there while the
    // new process has no table yet.
    let earlier = format!("{}\n", check_digest(&path));
    std::fs::write(env.state().join("applied-config"), &earlier).unwrap();
    let gate = env.gate();
    gate.hold("startup:cleared");
    let state = env.state();
    let (gw, while_starting) = std::thread::scope(|scope| {
        let watcher = scope.spawn(|| {
            gate.wait_at("startup:cleared");
            let seen = read_marker(&state);
            gate.pass("startup:cleared");
            seen
        });
        let gw = env.start();
        (gw, watcher.join().expect("watcher"))
    });
    assert_eq!(
        while_starting, None,
        "the earlier marker was there before this process served anything"
    );
    assert!(eventually(WAIT, || gw.marker() == Some(earlier.clone())));
    assert_eq!(gw.marker_mode(), Some(0o644));
    env.finish();
}

// ── 6. A zone the token cannot see ───────────────────────────────────────────

#[test]
fn t06_foreign_zone_gets_no_account_and_no_order_until_the_token_sees_it() {
    let env = Env::new();
    env.world.grant("wide", &["example.com", "foreign.net"]);
    env.write_config(&format!(
        "{}{}",
        domain("foreign.net", "none", Some(false)),
        env.acme(&pinned(&["a.foreign.net"]))
    ));
    let gw = env.start();
    env.world.wait_count(
        "a zone lookup",
        2,
        |ev| matches!(ev, Ev::Zone { name, .. } if name == "foreign.net"),
    );
    settle(&env);
    let quiet = env.world.events();
    assert!(
        quiet
            .iter()
            .all(|ev| matches!(ev, Ev::Zone { token, .. } if token == "tok")),
        "a zone the token cannot see caused more than zone lookups: {quiet:?}"
    );
    assert!(!name_dir(&env.state(), "a.foreign.net")
        .join("attempt.json")
        .exists());

    // Widen the token. The next reload picks it up.
    env.world.allow_orders("a.foreign.net", 1);
    env.set_token("wide");
    gw.hup();
    let leaf = issued(&env, "a.foreign.net", 1);
    served(&gw, "a.foreign.net", &leaf);
    let events = env.world.events();
    let seen = index_of(
        &events,
        |ev| matches!(ev, Ev::Zone { name, token } if name == "foreign.net" && token == "wide"),
    )
    .expect("a lookup with the wider token");
    let first_ca = index_of(&events, |ev| {
        matches!(ev, Ev::Directory | Ev::NewAccount | Ev::NewOrder(_))
    })
    .unwrap();
    assert!(
        seen < first_ca,
        "the CA was contacted before the zone was confirmed: {events:?}"
    );
    env.finish();
}

#[test]
fn t06_nothing_due_contacts_neither_the_ca_nor_cloudflare() {
    let env = Env::new();
    let fresh = seed_bundle(&env.state(), "a.example.com", days(-1), days(80));
    env.world.allow_accounts(0);
    env.write_config(&format!(
        "{}{}",
        domain("example.com", "none", Some(false)),
        env.acme(&pinned(&["a.example.com"]))
    ));
    let gw = env.start();
    assert_eq!(tls_fp(gw.tls, "a.example.com"), Ok(fingerprint(&fresh.der)));
    for _ in 0..3 {
        gw.hup();
        settle(&env);
    }
    assert_eq!(
        env.world.events(),
        Vec::<Ev>::new(),
        "a gateway with nothing due made a request"
    );
    assert!(!env.state().join("acme").join("account.json").exists());
    env.finish();
}

mod certs;
mod more;
mod review;
