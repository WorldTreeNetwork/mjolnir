//! Spec scenarios, the account wait, crash recovery, QUIC, `cert issue`, and
//! the findings of the second code review that had no live test.

use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use super::*;

/// The z32 form of a real Iroh node id.
pub(super) fn node_id() -> String {
    z32::encode(iroh::SecretKey::from_bytes(&[7u8; 32]).public().as_bytes())
}

pub(super) fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// Unix seconds with their fraction.
pub(super) fn wall() -> f64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.unwrap().as_secs_f64()
}

pub(super) fn attempt_path(env: &Env, name: &str) -> PathBuf {
    name_dir(&env.state(), name).join("attempt.json")
}

/// `(next_permitted_unix, backoff_secs)` of the attempt record for `name`.
pub(super) fn attempt(env: &Env, name: &str) -> Option<(u64, u64)> {
    let bytes = std::fs::read(attempt_path(env, name)).ok()?;
    let doc: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    Some((
        doc["next_permitted_unix"].as_u64()?,
        doc["backoff_secs"].as_u64()?,
    ))
}

fn write_attempt(env: &Env, name: &str, text: &str) -> Vec<u8> {
    let path = attempt_path(env, name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    text.as_bytes().to_vec()
}

pub(super) fn write_dropin(env: &Env, file: &str, text: &str) {
    let dir = env.dir().join("gateway.d");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(file), text).unwrap();
}

/// A `[[cert]]` entry whose files hold `cert_pem` and `key_pem`.
pub(super) fn cert_entry(env: &Env, host: &str, cert_pem: &str, key_pem: &str) -> String {
    let cert = env.dir().join(format!("{host}.crt"));
    let key = env.dir().join(format!("{host}.key"));
    std::fs::write(&cert, cert_pem).unwrap();
    std::fs::write(&key, key_pem).unwrap();
    format!(
        "\n[[cert]]\nhost = \"{host}\"\ncert = \"{}\"\nkey = \"{}\"\n",
        cert.display(),
        key.display()
    )
}

pub(super) fn reloads(gw: &Gw) -> usize {
    gw.log().matches("route table swapped").count()
}

/// Send SIGHUP and wait until that reload has been applied.
pub(super) fn reload(gw: &Gw) {
    let before = reloads(gw);
    gw.hup();
    assert!(
        eventually(WAIT, || reloads(gw) > before),
        "the reload was not applied\n{}",
        gw.log()
    );
}

fn ca_events(env: &Env) -> Vec<Ev> {
    env.world
        .events()
        .into_iter()
        .filter(|ev| !matches!(ev, Ev::Zone { .. }))
        .collect()
}

// ── 7. The spec's scenarios ──────────────────────────────────────────────────

#[test]
fn t07_new_wildcard_that_cannot_issue_does_not_stop_the_exact_renewal() {
    let mut env = Env::new();
    env.timing.pass = ONE_PASS;
    let apex = seed_bundle(&env.state(), "example.com", days(-1), days(80));
    let old = seed_bundle(&env.state(), "shop.example.com", days(-85), days(5));
    let shop = backend("shop");
    let config = |wildcard: bool, lead: &str| {
        format!(
            "{}{}{}",
            domain("example.com", "none", Some(wildcard)),
            route("example.com", "shop", shop),
            env.acme(lead)
        )
    };
    // With a one-hour renewal lead nothing is due.
    env.write_config(&config(false, "renew_before_secs = 3600"));
    let gw = env.start();
    assert_eq!(
        tls_fp(gw.tls, "shop.example.com"),
        Ok(fingerprint(&old.der))
    );
    settle(&env);
    assert_eq!(env.world.events(), Vec::<Ev>::new());

    // The wildcard is enabled and the CA refuses it. With the default lead
    // the exact name is now due.
    env.world.allow_orders("*.example.com", 1);
    env.world.set_order_error("*.example.com", 403, None);
    env.world.allow_orders("shop.example.com", 1);
    env.write_config(&config(true, ""));
    gw.hup();
    let leaf = issued(&env, "shop.example.com", 1);
    served(&gw, "shop.example.com", &leaf);
    assert_eq!(
        https_get(gw.tls, "shop.example.com"),
        Some((200, "shop".into()))
    );
    let events = env.world.events();
    let wildcard = index_of(&events, |ev| *ev == Ev::NewOrder("*.example.com".into()));
    let exact = index_of(&events, |ev| *ev == Ev::NewOrder("shop.example.com".into()));
    assert!(
        wildcard.is_some() && wildcard < exact,
        "the refused wildcard was not tried before the exact name: {events:?}"
    );
    assert!(!bundle_path(&env.state(), "*.example.com").exists());
    assert!(attempt(&env, "*.example.com").is_some());
    // A name only the wildcard would cover gets the default certificate.
    assert_eq!(
        tls_fp(gw.tls, "other.example.com"),
        Ok(fingerprint(&apex.der))
    );
    settle(&env);
    assert_eq!(env.world.orders_for("*.example.com"), 1);
    assert_eq!(env.world.orders_for("shop.example.com"), 1);
    env.finish();
}

#[test]
fn t07_wildcard_on_a_none_apex_is_issued_on_reload_and_is_not_routed_to_iroh() {
    let env = Env::new();
    seed_bundle(&env.state(), "base.example.com", days(-1), days(80));
    let base = domain("base.example.com", "none", None);
    env.write_config(&format!("{base}{}", env.acme("")));
    let mut gw = env.start();
    settle(&env);
    assert_eq!(env.world.events(), Vec::<Ev>::new());

    env.world.allow_orders("team.example.com", 1);
    env.world.allow_orders("*.team.example.com", 1);
    let path = env.write_config(&format!(
        "{base}{}{}",
        domain("team.example.com", "none", Some(true)),
        env.acme("")
    ));
    gw.hup();
    let apex = issued(&env, "team.example.com", 1);
    let wild = issued(&env, "*.team.example.com", 1);
    served(&gw, "team.example.com", &apex);
    served(&gw, "x.team.example.com", &wild);
    assert!(gw.running(), "the gateway exited");
    assert_eq!(gw.log().matches("gateway starting").count(), 1);

    // A name under the apex that looks exactly like a node id is still refused.
    let node = format!("{}.team.example.com", node_id());
    for host in [node.as_str(), "x.team.example.com"] {
        assert_eq!(http_get(gw.plain, host).map(|r| r.0), Some(404), "{host}");
        assert_eq!(https_get(gw.tls, host).map(|r| r.0), Some(404), "{host}");
    }
    assert!(!gw.log().contains("route=\"iroh\""), "{}", gw.log());
    let word = env.run(&[
        "config",
        "classify",
        &node,
        "--config",
        path.to_str().unwrap(),
    ]);
    assert_eq!(String::from_utf8_lossy(&word.stdout).trim(), "reject");
    env.finish();
}

#[test]
fn t07_nested_apex_added_keeps_the_route_and_the_alias() {
    let env = Env::new();
    let shop = backend("shop");
    let node = node_id();
    let first = format!(
        "{}{}\n[[alias]]\napex = \"example.com\"\nsubdomain = \"team\"\nnode = \"{node}\"\nport = 8080\n",
        domain("example.com", "none", None),
        route("example.com", "shop.team", shop),
    );
    let path = env.write_config(&first);
    let gw = env.start();
    let target = format!("subdomain={node}-8080");
    let to_alias = |gw: &Gw| {
        gw.log()
            .lines()
            .filter(|line| {
                line.contains("proxy decision")
                    && line.contains("route=\"iroh\"")
                    && line.contains(&target)
            })
            .count()
    };
    let check = |gw: &Gw, before: usize| {
        assert_eq!(
            http_get(gw.plain, "shop.team.example.com"),
            Some((200, "shop".into()))
        );
        // No such node is reachable from the test. The gateway dials it and
        // gives up, which is not the 400 or 404 of a refused name.
        let status = http_get(gw.plain, "team.example.com").map(|r| r.0);
        assert!(
            matches!(status, Some(502 | 504)),
            "team.example.com answered {status:?}\n{}",
            gw.log()
        );
        assert_eq!(to_alias(gw), before + 1, "{}", gw.log());
    };
    check(&gw, 0);

    env.write_config(&format!(
        "{first}{}",
        domain("team.example.com", "none", None)
    ));
    reload(&gw);
    assert_eq!(gw.marker(), Some(gw.disk_marker()));
    let apexes = config_check(&path).unwrap()["apexes"].to_string();
    assert!(apexes.contains("team.example.com"), "{apexes}");
    check(&gw, 1);
    // An unmatched name under the new apex follows the new apex.
    assert_eq!(
        http_get(gw.plain, "x.team.example.com").map(|r| r.0),
        Some(404)
    );
    for (host, word) in [
        ("shop.team.example.com", "local"),
        ("team.example.com", "iroh"),
        ("x.team.example.com", "reject"),
    ] {
        let out = env.run(&[
            "config",
            "classify",
            host,
            "--config",
            path.to_str().unwrap(),
        ]);
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), word, "{host}");
    }
    env.finish();
}

#[test]
fn t07_unusable_exact_certificate_falls_back_to_the_stored_wildcard() {
    let env = Env::new();
    env.world.allow_accounts(0);
    let wild = seed_bundle(&env.state(), "*.example.com", days(-1), days(80));
    // The certificate a name with no match is given. It is not the wildcard,
    // so a name served by the wildcard was found by its own lookup.
    let apex = seed_bundle(&env.state(), "example.com", days(-1), days(80));
    let expired = self_signed(&["a.example.com"], days(-30), days(-1));
    let closing = self_signed(&["b.example.com"], days(-30), hours(1));
    let future = self_signed(&["c.example.com"], days(1), days(30));
    let cert_d = self_signed(&["d.example.com"], days(-1), days(30));
    let other_key = self_signed(&["d.example.com"], days(-1), days(30));
    let elsewhere = self_signed(&["elsewhere.example.com"], days(-1), days(30));
    let good = self_signed(&["f.example.com"], days(-1), days(30));
    let certs = [
        cert_entry(&env, "a.example.com", &expired.cert_pem, &expired.key_pem),
        cert_entry(&env, "b.example.com", &closing.cert_pem, &closing.key_pem),
        cert_entry(&env, "c.example.com", &future.cert_pem, &future.key_pem),
        cert_entry(&env, "d.example.com", &cert_d.cert_pem, &other_key.key_pem),
        cert_entry(
            &env,
            "e.example.com",
            &elsewhere.cert_pem,
            &elsewhere.key_pem,
        ),
        cert_entry(&env, "f.example.com", &good.cert_pem, &good.key_pem),
    ]
    .concat();
    env.write_config(&format!(
        "{}{certs}{}",
        domain("example.com", "none", Some(true)),
        env.acme(&pinned(&["*.example.com"]))
    ));
    let gw = env.start();
    for (host, why) in [
        ("a.example.com", "expired"),
        ("b.example.com", "inside the refusal window"),
        ("c.example.com", "not yet valid"),
        ("d.example.com", "a key that does not match"),
        ("e.example.com", "another name"),
    ] {
        assert_eq!(
            tls_fp(gw.tls, host),
            Ok(fingerprint(&wild.der)),
            "{host}: its [[cert]] is {why}"
        );
    }
    // A usable exact certificate still comes first.
    assert_eq!(tls_fp(gw.tls, "f.example.com"), Ok(fingerprint(&good.der)));
    assert_eq!(tls_fp(gw.tls, "example.com"), Ok(fingerprint(&apex.der)));
    assert_eq!(
        tls_leaf(gw.tls, None).map(|der| fingerprint(&der)),
        Ok(fingerprint(&apex.der))
    );
    reload(&gw);
    assert_eq!(tls_fp(gw.tls, "a.example.com"), Ok(fingerprint(&wild.der)));
    assert_eq!(tls_fp(gw.tls, "f.example.com"), Ok(fingerprint(&good.der)));
    assert_eq!(env.world.events(), Vec::<Ev>::new());
    env.finish();
}

// ── 8. One registration attempt, whatever the reloads ────────────────────────

/// The CA refuses the registration with `status` and `retry_after`. Six
/// reloads later it has still been asked once. `change` then alters the email,
/// and the next reload registers at once.
pub(super) fn account_failure_is_tried_once(
    status: u16,
    retry_after: Option<&str>,
    hold_secs: u64,
    change: impl Fn(&Env) -> String,
) {
    let env = Env::new();
    env.world.set_account_error(Some((status, retry_after)));
    let names = pinned(&["a.example.com", "b.example.com"]);
    let body = |acme: String, tag: u32| {
        format!(
            "{}{acme}# reload {tag}\n",
            domain("example.com", "none", Some(false))
        )
    };
    env.write_config(&body(env.acme(&names), 0));
    let gw = env.start();
    env.world
        .wait_count("the registration", 1, |ev| *ev == Ev::NewAccount);
    gw.wait_log(&format!("hold_secs={hold_secs}"));
    for tag in 1..=6 {
        if tag % 2 == 0 {
            env.write_config(&body(env.acme(&names), tag));
        }
        reload(&gw);
        std::thread::sleep(Duration::from_millis(150));
    }
    settle(&env);
    assert_eq!(
        env.world.count(|ev| *ev == Ev::NewAccount),
        1,
        "registrations after six reloads"
    );
    assert_eq!(env.world.count(|ev| *ev == Ev::Directory), 1);
    assert_eq!(env.world.count(|ev| matches!(ev, Ev::NewOrder(_))), 0);

    env.world.set_account_error(None);
    env.world.allow_accounts(2);
    env.world.allow_orders("a.example.com", 1);
    env.world.allow_orders("b.example.com", 1);
    env.write_config(&body(change(&env), 7));
    gw.hup();
    for name in ["a.example.com", "b.example.com"] {
        let leaf = issued(&env, name, 1);
        served(&gw, name, &leaf);
    }
    assert_eq!(env.world.count(|ev| *ev == Ev::NewAccount), 2);
    env.finish();
}

#[test]
fn t08_account_failure_is_one_registration_across_reloads_until_the_email_changes() {
    account_failure_is_tried_once(500, None, 3600, |env| {
        env.acme_as(
            "other@example.com",
            &pinned(&["a.example.com", "b.example.com"]),
        )
    });
}

/// The hold is the CA's answer to a registration, and the token has no part
/// in one. Another contact address, another directory and a new process ask
/// again.
#[test]
fn tg66_a_changed_token_does_not_end_an_account_hold_and_the_rest_does() {
    let mut env = Env::new();
    env.world.set_account_error(Some((429, Some("7200"))));
    env.world.grant("second", &["example.com"]);
    let names = pinned(&["a.example.com"]);
    let zone = domain("example.com", "none", Some(false));
    let registrations = |env: &Env| env.world.count(|ev| *ev == Ev::NewAccount);
    env.write_config(&format!("{zone}{}", env.acme(&names)));
    let mut gw = env.start();
    gw.wait_log("hold_secs=7200");
    env.world.allow_accounts(9);
    env.set_token("second");
    for tag in 0..3 {
        env.write_config(&format!("{zone}{}# {tag}\n", env.acme(&names)));
        reload(&gw);
        settle(&env);
    }
    assert_eq!(registrations(&env), 1, "after the token changed");

    let other = env.acme_as("other@example.com", &names);
    env.write_config(&format!("{zone}{other}"));
    gw.hup();
    env.world
        .wait_count("the new contact address", 2, |ev| *ev == Ev::NewAccount);
    settle(&env);

    gw.kill();
    gw = env.start();
    env.world
        .wait_count("the new process", 3, |ev| *ev == Ev::NewAccount);
    settle(&env);
    assert_eq!(registrations(&env), 3);
    assert_eq!(env.world.count(|ev| matches!(ev, Ev::NewOrder(_))), 0);

    // The harness fixes the address by environment. Without that it is the
    // one in the file, and a query makes it another address of the same CA.
    gw.kill();
    env.directory_from_file = true;
    gw = env.start();
    env.world
        .wait_count("the last process", 4, |ev| *ev == Ev::NewAccount);
    settle(&env);
    let url = env.world.directory_url();
    env.world.set_account_error(None);
    env.world.allow_orders("a.example.com", 1);
    env.write_config(&format!(
        "{zone}{}",
        other.replace(&url, &format!("{url}?other"))
    ));
    gw.hup();
    issued(&env, "a.example.com", 1);
    assert_eq!(registrations(&env), 5);
    env.finish();
}

#[test]
fn t08_unreachable_ca_is_retried_on_a_timer_and_not_once_per_reload() {
    let mut env = Env::new();
    env.timing.account_retry = 4_000;
    env.world.set_directory_down(true);
    env.world.allow_orders("a.example.com", 1);
    env.write_config(&format!(
        "{}{}",
        domain("example.com", "none", Some(false)),
        env.acme(&pinned(&["a.example.com"]))
    ));
    let gw = env.start();
    env.world
        .wait_count("the directory fetch", 1, |ev| *ev == Ev::Directory);
    let first = env.world.timed_events()[0].0;
    for _ in 0..8 {
        reload(&gw);
        std::thread::sleep(Duration::from_millis(100));
    }
    let fetches = env.world.count(|ev| *ev == Ev::Directory);
    let timer_allows = 1 + (first.elapsed().as_millis() / 4_000) as usize;
    assert!(
        fetches <= timer_allows,
        "{fetches} directory fetches after eight reloads; the retry timer allows {timer_allows}"
    );
    assert_eq!(env.world.count(|ev| *ev == Ev::NewAccount), 0);

    // The CA comes back. No reload is needed.
    env.world.set_directory_down(false);
    let leaf = issued(&env, "a.example.com", 1);
    served(&gw, "a.example.com", &leaf);
    assert_eq!(env.world.count(|ev| *ev == Ev::NewAccount), 1);
    env.finish();
}

// ── 9. Killed between the TXT record and the end of the order ────────────────

#[test]
fn t09_killed_after_the_txt_record_deletes_it_on_restart_and_does_not_order_again() {
    let env = Env::new();
    env.world.allow_orders("a.example.com", 1);
    env.world.hold(Stage::ChallengeReady, "a.example.com");
    env.write_config(&format!(
        "{}{}",
        domain("example.com", "none", Some(false)),
        env.acme(&pinned(&["a.example.com"]))
    ));
    let mut gw = env.start();
    env.world.wait_held(Stage::ChallengeReady, "a.example.com");
    assert_eq!(env.world.live_records().len(), 1);
    let journal = name_dir(&env.state(), "a.example.com").join("txt.json");
    assert!(journal.exists(), "the TXT record was not written down");
    let recorded = std::fs::read(attempt_path(&env, "a.example.com")).expect("attempt record");
    gw.kill();
    env.world.release(Stage::ChallengeReady, "a.example.com");

    let gw = env.start();
    env.world
        .wait_count("the delete of the record left behind", 1, |ev| {
            matches!(ev, Ev::TxtDelete { .. })
        });
    assert!(eventually(WAIT, || !journal.exists()));
    settle(&env);
    settle(&env);
    assert_eq!(env.world.live_records(), Vec::<String>::new());
    assert_eq!(env.world.orders_for("a.example.com"), 1, "a second order");
    assert_eq!(env.world.count(|ev| *ev == Ev::NewAccount), 1);
    assert_eq!(
        env.world.count(|ev| *ev == Ev::Directory),
        1,
        "the restarted gateway contacted the CA although the name has to wait"
    );
    assert_eq!(
        std::fs::read(attempt_path(&env, "a.example.com")).unwrap(),
        recorded,
        "the wait of the interrupted attempt was rewritten"
    );
    let (next, backoff) = attempt(&env, "a.example.com").unwrap();
    assert_eq!(backoff, 3600);
    assert!(
        next > now_unix() + 3000,
        "the name may be ordered again too early"
    );
    drop(gw);
    env.finish();
}

// ── 10. An unreadable store, and ACME switched off ───────────────────────────

#[test]
fn t10_unreadable_store_on_reload_keeps_every_live_certificate() {
    let env = Env::new();
    env.world.allow_accounts(0);
    let a = seed_bundle(&env.state(), "a.example.com", days(-1), days(80));
    let b = seed_bundle(&env.state(), "b.example.com", days(-1), days(80));
    let old = seed_combined(&env.state(), &["old.example.com"], days(60));
    let (one, two) = (backend("one"), backend("two"));
    let body = |to: SocketAddr, tag: u32| {
        format!(
            "{}{}{}# {tag}\n",
            domain("example.com", "none", Some(false)),
            route("example.com", "v", to),
            env.acme(&pinned(&["a.example.com", "b.example.com"]))
        )
    };
    env.write_config(&body(one, 0));
    let gw = env.start();
    let all_served = |when: &str| {
        for (host, made) in [
            ("a.example.com", &a),
            ("b.example.com", &b),
            ("old.example.com", &old),
        ] {
            assert_eq!(
                tls_fp(gw.tls, host),
                Ok(fingerprint(&made.der)),
                "{host} {when}"
            );
        }
    };
    all_served("at start");

    // The store cannot be listed, and half of the combined pair is gone.
    let acme = env.state().join("acme");
    std::fs::rename(acme.join("names"), acme.join("names.real")).unwrap();
    std::fs::write(acme.join("names"), b"not a directory").unwrap();
    std::fs::rename(acme.join("privkey.pem"), acme.join("privkey.away")).unwrap();
    env.write_config(&body(two, 1));
    reload(&gw);
    gw.wait_log("stored certificates were not read");
    assert_eq!(
        http_get(gw.plain, "v.example.com"),
        Some((200, "two".into()))
    );
    all_served("after a reload that could not read the store");
    settle(&env);
    assert_eq!(
        env.world.events(),
        Vec::<Ev>::new(),
        "the issuer acted on a store it could not read"
    );

    std::fs::remove_file(acme.join("names")).unwrap();
    std::fs::rename(acme.join("names.real"), acme.join("names")).unwrap();
    std::fs::rename(acme.join("privkey.away"), acme.join("privkey.pem")).unwrap();
    env.write_config(&body(one, 2));
    reload(&gw);
    all_served("after the store came back");

    // A directory that refuses to be read. Root is not refused, so this part
    // needs an ordinary user.
    std::fs::set_permissions(acme.join("names"), std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read_dir(acme.join("names")).is_err() {
        env.write_config(&body(two, 3));
        reload(&gw);
        assert_eq!(
            http_get(gw.plain, "v.example.com"),
            Some((200, "two".into()))
        );
        all_served("after a reload with a store of mode 000");
    }
    std::fs::set_permissions(acme.join("names"), std::fs::Permissions::from_mode(0o700)).unwrap();
    settle(&env);
    assert_eq!(env.world.events(), Vec::<Ev>::new());
    env.finish();
}

#[test]
fn t10_a_store_that_cannot_be_listed_orders_nothing_for_a_new_name() {
    let env = Env::new();
    env.world.allow_accounts(0);
    let a = seed_bundle(&env.state(), "a.example.com", days(-1), days(80));
    let body = |names: &[&str]| {
        format!(
            "{}{}",
            domain("example.com", "none", Some(false)),
            env.acme(&pinned(names))
        )
    };
    env.write_config(&body(&["a.example.com"]));
    let gw = env.start();
    assert_eq!(tls_fp(gw.tls, "a.example.com"), Ok(fingerprint(&a.der)));

    // Search without read permission: every known path below still opens,
    // and the directory cannot be listed. Root is not refused.
    let names = env.state().join("acme").join("names");
    std::fs::set_permissions(&names, std::fs::Permissions::from_mode(0o300)).unwrap();
    if std::fs::read_dir(&names).is_ok() {
        eprintln!("running as root: the unlistable store case was not exercised");
        std::fs::set_permissions(&names, std::fs::Permissions::from_mode(0o700)).unwrap();
        env.finish();
        return;
    }
    assert!(bundle_path(&env.state(), "a.example.com").exists());
    env.write_config(&body(&["a.example.com", "new.example.com"]));
    reload(&gw);
    gw.wait_log("stored certificates were not read");
    assert_eq!(tls_fp(gw.tls, "a.example.com"), Ok(fingerprint(&a.der)));
    settle(&env);
    assert_eq!(
        env.world.events(),
        Vec::<Ev>::new(),
        "a name was looked up or ordered against a store that could not be listed"
    );
    assert!(!name_dir(&env.state(), "new.example.com").exists());

    // Listable again: the next pass orders the new name.
    env.world.allow_accounts(1);
    env.world.allow_orders("new.example.com", 1);
    std::fs::set_permissions(&names, std::fs::Permissions::from_mode(0o700)).unwrap();
    let leaf = issued(&env, "new.example.com", 1);
    served(&gw, "new.example.com", &leaf);
    assert_eq!(tls_fp(gw.tls, "a.example.com"), Ok(fingerprint(&a.der)));
    env.finish();
}

/// The base file still names the issuer, and only `enabled` changed. The
/// certificate is stored for later.
#[test]
fn t10_a_certificate_that_arrives_after_acme_was_turned_off_is_not_served() {
    let env = Env::new();
    env.world.allow_orders("a.example.com", 1);
    env.world.hold(Stage::Finalize, "a.example.com");
    let on = format!(
        "{}{}",
        domain("example.com", "none", Some(false)),
        env.acme(&pinned(&["a.example.com"]))
    );
    env.write_config(&on);
    let gw = env.start();
    env.world.wait_held(Stage::Finalize, "a.example.com");

    // ACME is turned off while the order is in flight. The static
    // certificate is now the only one.
    let off = on.replace("enabled = true", "enabled = false") + &env.static_tls();
    env.write_config(&off);
    reload(&gw);
    let fixed = fingerprint(&env.static_cert.der);
    assert_eq!(tls_fp(gw.tls, "a.example.com"), Ok(fixed.clone()));

    env.world.release(Stage::Finalize, "a.example.com");
    let leaf = issued(&env, "a.example.com", 1);
    gw.wait_log("stored certificate is now served");
    assert_eq!(
        tls_fp(gw.tls, "a.example.com"),
        Ok(fixed.clone()),
        "a stored certificate was served with ACME off"
    );
    reload(&gw);
    assert_eq!(tls_fp(gw.tls, "a.example.com"), Ok(fixed));

    // Turned on again, the certificate that was stored is served, and it is
    // not ordered a second time.
    env.write_config(&on);
    reload(&gw);
    served(&gw, "a.example.com", &leaf);
    settle(&env);
    assert_eq!(env.world.orders_for("a.example.com"), 1);
    env.finish();
}

/// ACME is turned off and the name leaves the configuration with it. Nothing
/// says any more that this issuer may replace the certificate.
#[test]
fn tg46_a_name_that_is_removed_as_acme_goes_off_keeps_its_certificate() {
    let env = Env::new();
    let name = "a.example.com";
    env.world.allow_orders(name, 1);
    env.world.hold(Stage::Finalize, name);
    seed_bundle(&env.state(), name, days(-80), days(10));
    let kept = std::fs::read(bundle_path(&env.state(), name)).unwrap();
    let plain = domain("example.com", "none", Some(false));
    env.write_config(&format!("{plain}{}", env.acme(&pinned(&[name]))));
    let gw = env.start();
    env.world.wait_held(Stage::Finalize, name);
    env.write_config(&plain);
    reload(&gw);
    env.world.release(Stage::Finalize, name);
    issued(&env, name, 1);
    gw.wait_log("superseded");
    settle(&env);
    assert_eq!(
        std::fs::read(bundle_path(&env.state(), name)).unwrap(),
        kept
    );
    env.finish();
}

#[test]
fn t10_acme_off_serves_the_static_certificate_and_reads_no_acme_files() {
    let env = Env::new();
    env.world.allow_accounts(0);
    // Everything a gateway with ACME on would pick up and serve.
    seed_bundle(&env.state(), "a.example.com", days(-1), days(80));
    seed_combined(&env.state(), &["a.example.com", "b.example.com"], days(60));
    seed_account(&env.state(), &env.world.directory_url());
    let body = |tag: u32| format!("{}# {tag}\n", domain("example.com", "iroh", None));
    env.write_config(&body(0));
    let fixed = fingerprint(&env.static_cert.der);
    let acme = env.state().join("acme");
    let acme_text = acme.display().to_string();
    let quiet = |gw: &Gw| {
        let log = gw.log();
        let noisy: Vec<&str> = log
            .lines()
            .filter(|line| line.contains(&acme_text) || line.contains("not read"))
            .collect();
        assert!(
            noisy.is_empty(),
            "the gateway touched the ACME files: {noisy:#?}"
        );
    };
    let all_static = |gw: &Gw, when: &str| {
        for sni in [
            Some("a.example.com"),
            Some("b.example.com"),
            Some("x.example.com"),
            None,
        ] {
            assert_eq!(
                tls_leaf(gw.tls, sni).map(|der| fingerprint(&der)),
                Ok(fixed.clone()),
                "{sni:?} {when}"
            );
        }
    };

    let mut gw = env.start();
    all_static(&gw, "at start");
    reload(&gw);
    all_static(&gw, "after a reload");
    quiet(&gw);

    // Now any read below the ACME directory fails, and a failure is logged.
    std::fs::remove_dir_all(&acme).unwrap();
    std::fs::write(&acme, b"not a directory").unwrap();
    env.write_config(&body(1));
    reload(&gw);
    all_static(&gw, "after a reload with no ACME directory");
    quiet(&gw);
    gw.kill();
    let gw = env.start();
    all_static(&gw, "after a restart with no ACME directory");
    settle(&env);
    quiet(&gw);
    assert_eq!(std::fs::read(&acme).unwrap(), b"not a directory");
    assert_eq!(env.world.events(), Vec::<Ev>::new());
    env.finish();
}

// ── 11. QUIC ─────────────────────────────────────────────────────────────────

#[test]
fn t11_quic_serves_the_same_new_certificate_as_tls() {
    let env = Env::new();
    let old = seed_bundle(&env.state(), "a.example.com", days(-85), days(5));
    env.world.allow_orders("a.example.com", 1);
    env.world.hold(Stage::Finalize, "a.example.com");
    env.write_config(&format!(
        "\n[quic]\nlisten = \"127.0.0.1:0\"\nprotocol = \"iroh-qad\"\n{}{}",
        domain("example.com", "none", Some(false)),
        env.acme(&pinned(&["a.example.com"]))
    ));
    let mut gw = env.start();
    let quic = gw.quic.expect("the QUIC listener's port in the log");
    let over_quic = || quic_leaf(quic, "a.example.com").map(|der| fingerprint(&der));

    env.world.wait_held(Stage::Finalize, "a.example.com");
    assert_eq!(tls_fp(gw.tls, "a.example.com"), Ok(fingerprint(&old.der)));
    assert_eq!(over_quic(), Ok(fingerprint(&old.der)));

    env.world.release(Stage::Finalize, "a.example.com");
    let leaf = issued(&env, "a.example.com", 1);
    served(&gw, "a.example.com", &leaf);
    let mut last = over_quic();
    assert!(
        eventually(WAIT, || {
            last = over_quic();
            last == Ok(fingerprint(&leaf))
        }),
        "QUIC does not present the new certificate; last saw {last:?}"
    );
    assert_eq!(over_quic(), tls_fp(gw.tls, "a.example.com"));
    assert!(gw.running(), "the gateway exited");
    assert_eq!(gw.log().matches("gateway starting").count(), 1);
    env.finish();
}

// ── 12. `cert issue` ─────────────────────────────────────────────────────────

fn first_cert_der(pem: &[u8]) -> Vec<u8> {
    rustls_pemfile::certs(&mut &pem[..])
        .next()
        .expect("a certificate")
        .expect("a readable certificate")
        .to_vec()
}

#[test]
fn t12_cert_issue_twice_into_the_same_ordinary_directory() {
    let env = Env::new();
    env.world.allow_orders("h.example.com", 2);
    let out = env.dir().join("issued");
    let webroot = env.dir().join("webroot");
    let issue = || {
        env.run(&[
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
        ])
    };
    let _ = rustls::crypto::ring::default_provider().install_default();
    for round in 1..=2 {
        let run = issue();
        assert!(
            run.status.success(),
            "run {round} failed: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        // Every output of the run before is still there when the next starts.
        for file in [
            "fullchain.pem",
            "privkey.pem",
            "metadata.json",
            "account.json",
        ] {
            assert!(out.join(file).exists(), "{file} after run {round}");
        }
        let chain = std::fs::read(out.join("fullchain.pem")).unwrap();
        let key = std::fs::read(out.join("privkey.pem")).unwrap();
        let leaf = issued(&env, "h.example.com", round);
        assert_eq!(
            fingerprint(&first_cert_der(&chain)),
            fingerprint(&leaf),
            "run {round} did not install the certificate the CA issued"
        );
        assert!(
            mjolnir_gateway::catalog::material_from_pem(&chain, Some(&key)).is_some(),
            "the key of run {round} does not belong to its certificate"
        );
        let mode = std::fs::metadata(out.join("privkey.pem"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    assert_eq!(env.world.count(|ev| *ev == Ev::NewAccount), 1);
    assert_eq!(
        std::fs::read_dir(&webroot).unwrap().count(),
        0,
        "challenge files left"
    );
    env.finish();
}

#[test]
fn t12_cert_issue_removes_its_challenge_file_when_the_ready_answer_has_no_token() {
    let env = Env::new();
    env.world.allow_orders("h.example.com", 1);
    env.world.set_empty_ready_token("h.example.com");
    let out = env.dir().join("issued");
    let webroot = env.dir().join("webroot");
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
    assert!(
        !run.status.success(),
        "a ready answer without a token passed"
    );
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(stderr.contains("no token"), "{stderr}");
    assert!(!out.join("fullchain.pem").exists());
    assert_eq!(
        std::fs::read_dir(&webroot).unwrap().count(),
        0,
        "challenge files left"
    );
    env.finish();
}

#[test]
fn t12_cert_issue_refuses_the_daemon_store_also_through_a_symlink() {
    let env = Env::new();
    env.world.allow_accounts(0);
    let acme = env.state().join("acme");
    std::fs::create_dir_all(acme.join("names")).unwrap();
    std::fs::write(acme.join("fullchain.pem"), b"kept").unwrap();
    let link = env.dir().join("link");
    symlink(&acme, &link).unwrap();
    let state_link = env.dir().join("state-link");
    symlink(env.state(), &state_link).unwrap();
    let webroot = env.dir().join("webroot");
    let targets = [
        acme.clone(),
        acme.join("names"),
        acme.join("names").join("h.example.com"),
        acme.join("not-yet").join("deeper"),
        link.clone(),
        link.join("sub"),
        state_link.join("acme"),
        state_link.join("acme").join("new"),
    ];
    for (index, out) in targets.iter().enumerate() {
        let mut args = vec![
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
        ];
        if index % 2 == 1 {
            args.push("--manual");
        }
        let run = env.run(&args);
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(!run.status.success(), "{} was accepted", out.display());
        assert!(stderr.contains("refusing"), "{}: {stderr}", out.display());
    }
    assert_eq!(env.world.events(), Vec::<Ev>::new());
    assert_eq!(std::fs::read(acme.join("fullchain.pem")).unwrap(), b"kept");
    let mut left: Vec<String> = std::fs::read_dir(&acme)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    left.sort();
    assert_eq!(left, ["fullchain.pem", "names"]);
    assert_eq!(std::fs::read_dir(acme.join("names")).unwrap().count(), 0);
    assert!(!webroot.exists());
    env.finish();
}

// ── 13. Review findings that had no live test ────────────────────────────────

#[test]
fn t13_restart_with_a_bad_name_serves_stored_certificates_and_logs_the_failure() {
    let env = Env::new();
    let a = seed_bundle(&env.state(), "a.example.com", days(-1), days(80));
    seed_account(&env.state(), &env.world.directory_url());
    env.world.allow_accounts(0);
    env.world.allow_orders("bad.example.com", 1);
    env.world.set_order_error("bad.example.com", 403, None);
    env.world.hold(Stage::NewOrder, "bad.example.com");
    env.write_config(&format!(
        "{}{}",
        domain("example.com", "none", Some(false)),
        env.acme(&pinned(&["bad.example.com", "a.example.com"]))
    ));
    let mut gw = env.start();
    // Served from the first handshake, before the CA has answered anything.
    assert_eq!(tls_fp(gw.tls, "a.example.com"), Ok(fingerprint(&a.der)));
    env.world.wait_count("the order for the bad name", 1, |ev| {
        *ev == Ev::NewOrder("bad.example.com".into())
    });
    assert_eq!(tls_fp(gw.tls, "a.example.com"), Ok(fingerprint(&a.der)));
    env.world.release(Stage::NewOrder, "bad.example.com");
    assert!(
        eventually(WAIT, || gw.log().lines().any(
            |line| line.contains("ERROR") && line.contains("bad.example.com")
        )),
        "the failure was not logged\n{}",
        gw.log()
    );

    gw.kill();
    let gw = env.start();
    assert_eq!(tls_fp(gw.tls, "a.example.com"), Ok(fingerprint(&a.der)));
    settle(&env);
    assert_eq!(
        env.world.orders_for("bad.example.com"),
        1,
        "ordered again after a restart"
    );
    env.finish();
}

#[test]
fn t13_two_reload_signals_100_ms_apart_order_one_certificate() {
    let env = Env::new();
    seed_bundle(&env.state(), "a.example.com", days(-1), days(80));
    let body = |names: &[&str]| {
        format!(
            "{}{}",
            domain("example.com", "none", Some(false)),
            env.acme(&pinned(names))
        )
    };
    env.write_config(&body(&["a.example.com"]));
    let gw = env.start();
    settle(&env);
    assert_eq!(env.world.events(), Vec::<Ev>::new());

    env.world.allow_orders("b.example.com", 1);
    env.write_config(&body(&["a.example.com", "b.example.com"]));
    gw.hup();
    std::thread::sleep(Duration::from_millis(100));
    gw.hup();
    let leaf = issued(&env, "b.example.com", 1);
    served(&gw, "b.example.com", &leaf);
    assert!(eventually(WAIT, || gw
        .log()
        .matches("SIGHUP received")
        .count()
        == 2));
    settle(&env);
    assert_eq!(env.world.orders_for("b.example.com"), 1);
    assert_eq!(env.world.count(|ev| *ev == Ev::NewAccount), 1);
    assert_eq!(gw.marker(), Some(gw.disk_marker()));
    env.finish();
}

#[test]
fn t13_reload_signal_during_startup_is_applied_once_the_gateway_is_ready() {
    // The signal has to land between the first log line and readiness. That
    // window is short, so try a few times and require one clean hit.
    for round in 0..8 {
        let env = Env::new();
        let (one, two) = (backend("one"), backend("two"));
        let apex = domain("example.com", "none", Some(false));
        env.write_config(&format!("{apex}{}", route("example.com", "v", one)));
        let (mut gw, early) = env.start_hooked(|pid| {
            env.write_config(&format!("{apex}{}", route("example.com", "v", two)));
            let sent = std::process::Command::new("kill")
                .args(["-HUP", &pid.to_string()])
                .status()
                .expect("run kill");
            assert!(sent.success());
        });
        assert!(
            gw.running(),
            "a reload signal during startup stopped the gateway"
        );
        assert!(
            eventually(WAIT, || http_get(gw.plain, "v.example.com")
                == Some((200, "two".into()))),
            "the signal sent during startup was never applied\n{}",
            gw.log()
        );
        assert!(eventually(WAIT, || gw.marker() == Some(gw.disk_marker())));
        env.finish();
        if early {
            return;
        }
        eprintln!("round {round}: the gateway was ready before the signal; trying again");
    }
    panic!("the signal never landed before readiness");
}

#[test]
fn t13_wanted_names_come_from_the_base_file_only() {
    let env = Env::new();
    let (shop, app, term) = (backend("shop"), backend("app"), backend("term"));
    let node = node_id();
    // The apex has a wildcard. The base file names shop and term. The drop-in
    // adds app and takes term over from the alias.
    let path = env.write_config(&format!(
        "{}{}\n[[alias]]\napex = \"example.com\"\nsubdomain = \"term\"\nnode = \"{node}\"\n{}",
        domain("example.com", "iroh", None),
        route("example.com", "shop", shop),
        env.acme("")
    ));
    write_dropin(
        &env,
        "apps.toml",
        &format!(
            "{}{}",
            route("example.com", "app", app),
            route("example.com", "term", term)
        ),
    );
    let wanted = [
        "example.com",
        "*.example.com",
        "shop.example.com",
        "term.example.com",
    ];
    assert_eq!(
        config_check(&path).unwrap()["names"],
        serde_json::json!(wanted)
    );
    for name in wanted {
        env.world.allow_orders(name, 1);
    }
    let gw = env.start();
    let leaf_of: Vec<Vec<u8>> = wanted.iter().map(|name| issued(&env, name, 1)).collect();
    // An exact name has its own certificate although the wildcard covers it.
    served(&gw, "example.com", &leaf_of[0]);
    served(&gw, "shop.example.com", &leaf_of[2]);
    served(&gw, "term.example.com", &leaf_of[3]);
    // The drop-in's name has none. The wildcard serves it.
    served(&gw, "app.example.com", &leaf_of[1]);
    assert_eq!(
        https_get(gw.tls, "app.example.com"),
        Some((200, "app".into()))
    );
    assert_eq!(
        https_get(gw.tls, "term.example.com"),
        Some((200, "term".into()))
    );
    reload(&gw);
    settle(&env);
    assert_eq!(env.world.count(|ev| matches!(ev, Ev::NewOrder(_))), 4);
    assert!(!name_dir(&env.state(), "app.example.com").exists());
    env.finish();
}

#[test]
fn t13_dangling_dropin_fails_the_check_and_the_reload_keeps_the_route() {
    let env = Env::new();
    let app = backend("app");
    let path = env.write_config(&domain("example.com", "none", Some(false)));
    write_dropin(&env, "apps.toml", &route("example.com", "app", app));
    let gw = env.start();
    assert_eq!(
        http_get(gw.plain, "app.example.com"),
        Some((200, "app".into()))
    );
    assert!(eventually(WAIT, || gw.marker().is_some()));
    let live = gw.marker().unwrap();
    let failures = |gw: &Gw| gw.log().matches("config reload failed").count();
    let refused = |what: &str, count: usize| {
        assert!(config_check(&path).is_err(), "{what}: the check passed");
        gw.hup();
        assert!(
            eventually(WAIT, || failures(&gw) == count),
            "{what}: the reload was not refused\n{}",
            gw.log()
        );
        assert_eq!(
            http_get(gw.plain, "app.example.com"),
            Some((200, "app".into())),
            "{what}: the route is gone"
        );
        assert_eq!(
            gw.marker(),
            Some(live.clone()),
            "{what}: the marker changed"
        );
    };

    // The listed file points nowhere.
    let dir = env.dir().join("gateway.d");
    std::fs::rename(dir.join("apps.toml"), env.dir().join("apps.real")).unwrap();
    symlink(env.dir().join("gone.toml"), dir.join("apps.toml")).unwrap();
    refused("a dangling drop-in", 1);

    // The whole directory is a link that points nowhere.
    std::fs::remove_file(dir.join("apps.toml")).unwrap();
    std::fs::remove_dir(&dir).unwrap();
    symlink(env.dir().join("gone.d"), &dir).unwrap();
    refused("a dangling drop-in directory", 2);

    // Put back, it loads again.
    std::fs::remove_file(&dir).unwrap();
    write_dropin(&env, "apps.toml", &route("example.com", "app", app));
    assert!(config_check(&path).is_ok());
    reload(&gw);
    assert_eq!(
        http_get(gw.plain, "app.example.com"),
        Some((200, "app".into()))
    );
    env.finish();
}

#[test]
fn t13_offline_commands_fail_where_startup_would() {
    let env = Env::new();
    let path = env.config_path();
    let classify = |host: &str| {
        let out = env.run(&[
            "config",
            "classify",
            host,
            "--config",
            path.to_str().unwrap(),
        ]);
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).trim().to_owned(),
        )
    };
    let apex = domain("example.com", "iroh", None);
    let tls = env.static_tls();

    // No base file: nothing to check, and every name is rejected.
    assert!(config_check(&path).is_err());
    assert_eq!(classify("x.example.com"), (true, "reject".into()));

    // Two listeners on one address cannot both bind.
    std::fs::write(
        &path,
        format!("listen = \"127.0.0.1:18443\"\nlisten_tls = \"127.0.0.1:18443\"\n{apex}{tls}"),
    )
    .unwrap();
    assert!(config_check(&path).unwrap_err().contains("share"));
    assert_eq!(classify("x.example.com"), (false, String::new()));

    // No listener at all.
    std::fs::write(&path, &apex).unwrap();
    assert!(config_check(&path).is_err());
    assert_eq!(classify("x.example.com"), (false, String::new()));

    // The test seams are not configuration.
    for knob in [
        "cloudflare_api = \"http://127.0.0.1:9\"",
        "cloudflare_api_base = \"http://127.0.0.1:9\"",
        "propagation_secs = 0",
        "attempt_budget_secs = 1",
    ] {
        env.write_config(&format!("{apex}{}", env.acme(knob)));
        assert!(config_check(&path).is_err(), "[acme] accepted {knob}");
    }

    // A config the server would start with.
    let shop = backend("shop");
    env.write_config(&format!(
        "{apex}{}{}",
        domain("park.example.net", "parked", None),
        route("example.com", "shop", shop)
    ));
    let checked = config_check(&path).unwrap();
    let digest = checked["digest"].as_str().unwrap();
    assert_eq!(digest.len(), 64);
    assert!(digest
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
    assert_eq!(classify("shop.example.com"), (true, "local".into()));
    assert_eq!(
        classify(&format!("{}.example.com", node_id())),
        (true, "iroh".into())
    );
    assert_eq!(classify("free.park.example.net"), (true, "parked".into()));
    assert_eq!(classify("elsewhere.test"), (true, "reject".into()));
    assert!(
        !env.state().join("applied-config").exists(),
        "an offline command wrote the marker"
    );
    assert_eq!(env.world.events(), Vec::<Ev>::new());
    env.finish();
}

#[test]
fn t13_a_certificate_that_is_due_when_issued_is_not_ordered_again() {
    let env = Env::new();
    let names = ["short.example.com", "back.example.com", "big.example.com"];
    // Fifteen days of life against a thirty-day renewal lead.
    env.world.set_leaf(
        "short.example.com",
        Leaf {
            not_after: days(15),
            ..Leaf::default()
        },
    );
    // Ten days left of ninety: inside the lead the moment it is stored.
    env.world.set_leaf(
        "back.example.com",
        Leaf {
            not_before: days(-80),
            not_after: days(10),
            ..Leaf::default()
        },
    );
    // A chain larger than the gateway will read back.
    env.world.set_leaf(
        "big.example.com",
        Leaf {
            pad_to: 1024 * 1024 + 4096,
            ..Leaf::default()
        },
    );
    for name in names {
        env.world.allow_orders(name, 1);
    }
    env.write_config(&format!(
        "{}{}",
        domain("example.com", "none", Some(false)),
        env.acme(&pinned(&names))
    ));
    let gw = env.start();
    for name in ["short.example.com", "back.example.com"] {
        let leaf = issued(&env, name, 1);
        served(&gw, name, &leaf);
    }
    let big = issued(&env, "big.example.com", 1);
    env.world
        .wait_count("the end of the oversize order", 3, |ev| {
            matches!(ev, Ev::TxtDelete { .. })
        });
    settle(&env);
    settle(&env);
    for name in names {
        assert_eq!(env.world.orders_for(name), 1, "{name} was ordered again");
    }
    assert!(!bundle_path(&env.state(), "big.example.com").exists());
    assert_ne!(tls_fp(gw.tls, "big.example.com"), Ok(fingerprint(&big)));
    assert!(attempt(&env, "big.example.com").is_some());
    assert!(
        attempt(&env, "back.example.com").is_some(),
        "a certificate that is already due lost its wait"
    );
    assert!(attempt(&env, "short.example.com").is_none());
    env.finish();
}

#[test]
fn t13_a_not_yet_valid_stored_certificate_is_replaced() {
    let env = Env::new();
    let future = seed_bundle(&env.state(), "a.example.com", days(3650), days(3700));
    env.world.allow_orders("a.example.com", 1);
    env.write_config(&format!(
        "{}{}",
        domain("example.com", "none", Some(false)),
        env.acme(&pinned(&["a.example.com"]))
    ));
    let gw = env.start();
    let leaf = issued(&env, "a.example.com", 1);
    served(&gw, "a.example.com", &leaf);
    assert_ne!(fingerprint(&leaf), fingerprint(&future.der));
    let stored = std::fs::read(bundle_path(&env.state(), "a.example.com")).unwrap();
    assert_eq!(fingerprint(&first_cert_der(&stored)), fingerprint(&leaf));
    settle(&env);
    assert_eq!(env.world.orders_for("a.example.com"), 1);
    env.finish();
}

/// `prepare` leaves the ACME directory in a state in which the account cannot
/// be opened, or returns false when it cannot (root is refused nothing). The
/// gateway then registers nothing, logs `logged` once however many reloads
/// follow, and `after` checks the directory.
fn no_account_is_registered(
    prepare: impl FnOnce(&Path) -> bool,
    logged: &str,
    after: impl FnOnce(&Path),
) {
    let env = Env::new();
    env.world.allow_accounts(0);
    let acme = env.state().join("acme");
    std::fs::create_dir_all(&acme).unwrap();
    if !prepare(&acme) {
        eprintln!("running as root: this account case was not exercised");
        env.finish();
        return;
    }
    env.write_config(&format!(
        "{}{}",
        domain("example.com", "none", Some(false)),
        env.acme(&pinned(&["a.example.com", "b.example.com"]))
    ));
    let gw = env.start();
    gw.wait_log(logged);
    for _ in 0..3 {
        reload(&gw);
        std::thread::sleep(Duration::from_millis(150));
    }
    settle(&env);
    assert_eq!(ca_events(&env), Vec::<Ev>::new());
    assert_eq!(
        gw.log().matches(logged).count(),
        1,
        "the account was tried again on a reload\n{}",
        gw.log()
    );
    after(&acme);
    assert!(attempt(&env, "a.example.com").is_none());
    env.finish();
}

/// `account.json` holds `contents`. The gateway neither uses it at the
/// configured CA nor registers a new account over it.
fn account_file_is_left_alone(contents: &[u8], logged: &str) {
    no_account_is_registered(
        |acme| {
            std::fs::write(acme.join("account.json"), contents).unwrap();
            true
        },
        logged,
        |acme| assert_eq!(std::fs::read(acme.join("account.json")).unwrap(), contents),
    );
}

#[test]
fn t13_an_account_saved_for_another_ca_is_not_used_and_not_replaced() {
    let key = rcgen::KeyPair::generate().unwrap();
    let saved = serde_json::json!({
        "id": "http://127.0.0.1:9/acct/1",
        "key_pkcs8": fakes::b64url_encode(&key.serialize_der()),
        "directory": "http://127.0.0.1:9/directory",
    });
    account_file_is_left_alone(saved.to_string().as_bytes(), "different ACME directory");
}

#[test]
fn t13_an_unreadable_account_file_is_not_replaced() {
    account_file_is_left_alone(b"{ this is not json", "account setup failed");
}

#[test]
fn t13_an_account_path_that_is_not_a_file_is_not_replaced() {
    // Reading it fails for a reason other than "no such file".
    no_account_is_registered(
        |acme| {
            std::fs::create_dir(acme.join("account.json")).unwrap();
            true
        },
        "account setup failed",
        |acme| assert!(acme.join("account.json").is_dir()),
    );
}

#[test]
fn t13_an_account_directory_that_cannot_be_written_registers_nothing() {
    // The CA would accept the registration and the key could not be saved, so
    // the next attempt would register another.
    no_account_is_registered(
        |acme| {
            std::fs::set_permissions(acme, std::fs::Permissions::from_mode(0o555)).unwrap();
            if std::fs::write(acme.join("probe"), b"").is_ok() {
                std::fs::remove_file(acme.join("probe")).unwrap();
                return false;
            }
            true
        },
        "account setup failed",
        |acme| {
            std::fs::set_permissions(acme, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert!(!acme.join("account.json").exists());
        },
    );
}

#[test]
fn t13_a_client_without_sni_gets_the_combined_certificate_that_has_no_apex_name() {
    let env = Env::new();
    let combined = seed_combined(&env.state(), &["*.example.com"], days(60));
    seed_account(&env.state(), &env.world.directory_url());
    env.world.allow_accounts(0);
    env.world.allow_orders("*.example.com", 1);
    env.world.hold(Stage::Finalize, "*.example.com");
    env.write_config(&format!(
        "{}{}",
        domain("example.com", "iroh", None),
        env.acme(&pinned(&["*.example.com"]))
    ));
    let gw = env.start();
    let no_sni = || tls_leaf(gw.tls, None).map(|der| fingerprint(&der));
    env.world.wait_held(Stage::Finalize, "*.example.com");
    assert_eq!(no_sni(), Ok(fingerprint(&combined.der)));
    assert_eq!(
        tls_fp(gw.tls, "x.example.com"),
        Ok(fingerprint(&combined.der))
    );
    assert_eq!(
        tls_fp(gw.tls, "unrelated.test"),
        Ok(fingerprint(&combined.der))
    );

    env.world.release(Stage::Finalize, "*.example.com");
    let leaf = issued(&env, "*.example.com", 1);
    served(&gw, "x.example.com", &leaf);
    assert!(
        no_sni().is_ok(),
        "a client without SNI is refused: {:?}",
        no_sni()
    );
    env.finish();
}

#[test]
fn t13_a_static_certificate_with_only_an_ip_name_is_still_the_default() {
    let env = Env::new();
    env.world.allow_accounts(0);
    let ip_only = self_signed(&["127.0.0.1"], days(-1), days(30));
    std::fs::write(env.dir().join("ip.crt"), &ip_only.cert_pem).unwrap();
    std::fs::write(env.dir().join("ip.key"), &ip_only.key_pem).unwrap();
    env.write_config(&format!(
        "{}\n[tls]\ncert = \"{}\"\nkey = \"{}\"\n",
        domain("example.com", "iroh", None),
        env.dir().join("ip.crt").display(),
        env.dir().join("ip.key").display()
    ));
    let gw = env.start();
    for sni in [None, Some("x.example.com")] {
        assert_eq!(
            tls_leaf(gw.tls, sni).map(|der| fingerprint(&der)),
            Ok(fingerprint(&ip_only.der)),
            "{sni:?}"
        );
    }
    reload(&gw);
    assert_eq!(
        tls_leaf(gw.tls, None).map(|der| fingerprint(&der)),
        Ok(fingerprint(&ip_only.der))
    );
    env.finish();
}

/// Records an earlier process left in Cloudflare and in the journals.
/// Returns their ids.
pub(super) fn seed_journal(env: &Env, name: &str, count: usize) -> Vec<String> {
    let mut ids = Vec::new();
    let journal: Vec<serde_json::Value> = (0..count)
        .map(|_| {
            let (zone, id) = env
                .world
                .seed_record("example.com", &format!("_acme-challenge.{name}"));
            ids.push(id.clone());
            serde_json::json!({"zone": zone, "id": id})
        })
        .collect();
    let dir = name_dir(&env.state(), name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("txt.json"), serde_json::json!(journal).to_string()).unwrap();
    ids
}

#[test]
fn t13_txt_replay_is_capped_for_the_whole_pass() {
    let mut env = Env::new();
    env.timing.pass = 4_000;
    env.world.allow_accounts(0);
    seed_bundle(&env.state(), "a.example.com", days(-1), days(80));
    seed_journal(&env, "x1.example.com", 3);
    seed_journal(&env, "x2.example.com", 2);
    seed_journal(&env, "x3.example.com", 2);
    env.write_config(&format!(
        "{}{}",
        domain("example.com", "none", Some(false)),
        env.acme(&pinned(&["a.example.com"]))
    ));
    let gw = env.start();
    let deletes = || env.world.count(|ev| matches!(ev, Ev::TxtDelete { .. }));
    env.world.wait_count("the first replay", 4, |ev| {
        matches!(ev, Ev::TxtDelete { .. })
    });
    std::thread::sleep(Duration::from_millis(1_000));
    assert_eq!(deletes(), 4, "one pass replayed more than its cap");
    // The rest follows on the next pass, with no reload.
    env.world.wait_count("the second replay", 7, |ev| {
        matches!(ev, Ev::TxtDelete { .. })
    });
    assert!(eventually(WAIT, || env.world.live_records().is_empty()));
    for name in ["x1.example.com", "x2.example.com", "x3.example.com"] {
        let journal = name_dir(&env.state(), name).join("txt.json");
        assert!(eventually(WAIT, || !journal.exists()), "{name}");
    }
    assert_eq!(deletes(), 7);
    assert_eq!(ca_events(&env).len(), 7, "{:?}", env.world.events());
    drop(gw);
    env.finish();
}

#[test]
fn t13_hanging_txt_deletes_do_not_hold_back_issuance() {
    let mut env = Env::new();
    env.timing.budget = 5_000;
    env.timing.http = 120_000;
    seed_journal(&env, "x1.example.com", 1);
    seed_journal(&env, "x2.example.com", 1);
    seed_journal(&env, "x3.example.com", 1);
    env.world.set_hang_deletes(true);
    env.world.allow_orders("a.example.com", 1);
    env.write_config(&format!(
        "{}{}",
        domain("example.com", "none", Some(false)),
        env.acme(&pinned(&["a.example.com"]))
    ));
    let started = std::time::Instant::now();
    let gw = env.start();
    env.world.wait_count("the order", 1, |ev| {
        *ev == Ev::NewOrder("a.example.com".into())
    });
    let waited = started.elapsed();
    // Clean-up gets a fifth of the budget, once, however many records wait.
    assert!(
        waited < Duration::from_millis(3_500),
        "the first order waited {waited:?} behind deletes that never answer"
    );
    // The certificate is served although its own TXT delete hangs too, and
    // without waiting for that delete to run out of time.
    let leaf = issued(&env, "a.example.com", 1);
    let fetched = std::time::Instant::now();
    served(&gw, "a.example.com", &leaf);
    assert!(
        fetched.elapsed() < Duration::from_secs(2),
        "the certificate waited {:?} behind its own TXT delete",
        fetched.elapsed()
    );

    env.world.set_hang_deletes(false);
    assert!(
        eventually(WAIT, || env.world.live_records().is_empty()),
        "records left: {:?}",
        env.world.live_records()
    );
    settle(&env);
    assert_eq!(env.world.orders_for("a.example.com"), 1);
    env.finish();
}

#[test]
fn t13_attempt_records_are_read_once_and_never_shortened() {
    let env = Env::new();
    let now = now_unix();
    let max = write_attempt(
        &env,
        "max.example.com",
        r#"{"next_permitted_unix":18446744073709551615,"backoff_secs":3600}"#,
    );
    let junk = write_attempt(&env, "junk.example.com", "{");
    let wait = write_attempt(
        &env,
        "wait.example.com",
        &format!(
            r#"{{"next_permitted_unix":{},"backoff_secs":3600}}"#,
            now + 1800
        ),
    );
    write_attempt(
        &env,
        "past.example.com",
        &format!(
            r#"{{"next_permitted_unix":{},"backoff_secs":3600}}"#,
            now - 10
        ),
    );
    write_attempt(
        &env,
        "again.example.com",
        &format!(
            r#"{{"next_permitted_unix":{},"backoff_secs":3600}}"#,
            now - 10
        ),
    );
    env.world.allow_orders("past.example.com", 1);
    env.world.allow_orders("again.example.com", 1);
    env.world.set_order_error("again.example.com", 403, None);
    env.write_config(&format!(
        "{}{}",
        domain("example.com", "none", Some(false)),
        env.acme(&pinned(&[
            "max.example.com",
            "junk.example.com",
            "wait.example.com",
            "again.example.com",
            "past.example.com",
        ]))
    ));
    let gw = env.start();
    let leaf = issued(&env, "past.example.com", 1);
    served(&gw, "past.example.com", &leaf);
    reload(&gw);
    settle(&env);
    for (name, before) in [
        ("max.example.com", &max),
        ("junk.example.com", &junk),
        ("wait.example.com", &wait),
    ] {
        assert_eq!(
            &std::fs::read(attempt_path(&env, name)).unwrap(),
            before,
            "the record of {name} was rewritten"
        );
        assert_eq!(env.world.orders_for(name), 0, "{name}");
    }
    for name in ["max.example.com", "junk.example.com"] {
        assert!(
            gw.log()
                .lines()
                .any(|line| line.contains("ERROR") && line.contains(name)),
            "an unusable record for {name} was not reported\n{}",
            gw.log()
        );
    }
    // A second failure doubles the wait of the first.
    let (next, backoff) = attempt(&env, "again.example.com").unwrap();
    assert_eq!(backoff, 7200);
    assert!(
        (now + 7190..=now + 7300).contains(&next),
        "{next} against {now}"
    );
    assert!(attempt(&env, "past.example.com").is_none());
    env.finish();
}

#[test]
fn t13_retry_after_from_the_ca_is_recorded_and_survives_a_restart() {
    let env = Env::new();
    let names = ["long.example.com", "short.example.com", "none.example.com"];
    env.world
        .set_order_error("long.example.com", 429, Some("7200"));
    env.world
        .set_order_error("short.example.com", 429, Some("5"));
    env.world.set_order_error("none.example.com", 400, None);
    for name in names {
        env.world.allow_orders(name, 1);
    }
    env.write_config(&format!(
        "{}{}",
        domain("example.com", "none", Some(false)),
        env.acme(&pinned(&names))
    ));
    let mut gw = env.start();
    env.world
        .wait_count("three orders", 3, |ev| matches!(ev, Ev::NewOrder(_)));
    // The record is final once the refusal is logged: a Retry-After is
    // written after the order's answer, not with the first record. It is
    // read once below: a wait that was shortened must not pass by being
    // lengthened again when the next attempt begins.
    for name in names {
        assert!(
            eventually(WAIT, || gw.log().lines().any(
                |line| line.contains(name) && line.contains("state=\"failed\"")
            )),
            "{name}: the refusal was not logged\n{}",
            gw.log()
        );
    }
    let now = now_unix();
    for (name, wait) in [
        ("long.example.com", 7200),
        ("short.example.com", 3600),
        ("none.example.com", 3600),
    ] {
        let (next, backoff) = attempt(&env, name).expect("an attempt record");
        assert_eq!(backoff, wait, "{name}");
        assert!(
            (now + wait - 30..=now + wait + 30).contains(&next),
            "{name} may be ordered again at {next}, now is {now}"
        );
    }
    gw.kill();
    let gw = env.start();
    reload(&gw);
    settle(&env);
    assert_eq!(env.world.count(|ev| matches!(ev, Ev::NewOrder(_))), 3);
    env.finish();
}

#[test]
fn t13_a_refused_order_removes_its_txt_record_and_waits() {
    let mut env = Env::new();
    env.timing.budget = 3_000;
    // The attempt deletes its own record. No later pass does it for it.
    env.timing.pass = ONE_PASS;
    let names = [
        "invalid.example.com",
        "wrong.example.com",
        "never.example.com",
        "ok.example.com",
    ];
    env.world.set_invalid("invalid.example.com");
    env.world.set_never_ready("never.example.com");
    env.world.set_leaf(
        "wrong.example.com",
        Leaf {
            name: Some("other.example.com".into()),
            ..Leaf::default()
        },
    );
    for name in names {
        env.world.allow_orders(name, 1);
    }
    env.write_config(&format!(
        "{}{}",
        domain("example.com", "none", Some(false)),
        env.acme(&pinned(&names))
    ));
    let gw = env.start();
    // The control: the same pass does issue and serve a name that is fine.
    let ok = issued(&env, "ok.example.com", 1);
    served(&gw, "ok.example.com", &ok);
    let wrong = issued(&env, "wrong.example.com", 1);
    assert!(eventually(WAIT, || env.world.live_records().is_empty()));
    settle(&env);
    for name in &names[..3] {
        assert!(
            !bundle_path(&env.state(), name).exists(),
            "{name} was stored"
        );
        assert!(attempt(&env, name).is_some(), "{name} has no wait");
        assert_eq!(env.world.orders_for(name), 1, "{name}");
    }
    assert_ne!(tls_fp(gw.tls, "wrong.example.com"), Ok(fingerprint(&wrong)));
    assert_eq!(
        env.world.count(|ev| matches!(ev, Ev::TxtCreate { .. })),
        env.world.count(|ev| matches!(ev, Ev::TxtDelete { .. }))
    );
    env.finish();
}

#[test]
fn t13_environment_mode_validates_its_pinned_names_and_issues_for_them() {
    let mut env = Env::new();
    let base = |pins: &str, world: &fakes::World| {
        vec![
            ("GATEWAY_DOMAIN".to_owned(), "example.com".to_owned()),
            ("GATEWAY_LISTEN".to_owned(), "127.0.0.1:0".to_owned()),
            ("GATEWAY_TLS_LISTEN".to_owned(), "127.0.0.1:0".to_owned()),
            ("GATEWAY_ACME".to_owned(), "enabled".to_owned()),
            (
                "GATEWAY_ACME_EMAIL".to_owned(),
                "certs@example.com".to_owned(),
            ),
            ("GATEWAY_ACME_DIRECTORY".to_owned(), world.directory_url()),
            ("GATEWAY_ACME_DOMAINS".to_owned(), pins.to_owned()),
            ("CLOUDFLARE_API_TOKEN".to_owned(), "tok".to_owned()),
        ]
    };
    // No config file exists, so the gateway reads the environment.
    for bad in [
        "../evil",
        "a..example.com",
        "_wildcard.example.com",
        "*.*.example.com",
        "a.example.com,/etc/passwd",
        " , ",
    ] {
        env.extra_env = base(bad, &env.world);
        let run = env.run(&[]);
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(!run.status.success(), "{bad:?} was accepted");
        assert!(stderr.contains("GATEWAY_ACME_DOMAINS"), "{bad:?}: {stderr}");
    }
    assert!(!env.state().join("acme").exists());
    assert_eq!(env.world.events(), Vec::<Ev>::new());

    env.world.allow_orders("a.example.com", 1);
    env.extra_env = base("A.example.com, a.example.com", &env.world);
    let gw = env.start();
    let leaf = issued(&env, "a.example.com", 1);
    served(&gw, "a.example.com", &leaf);
    gw.hup();
    gw.wait_log("route table swapped");
    settle(&env);
    assert_eq!(env.world.count(|ev| matches!(ev, Ev::NewOrder(_))), 1);
    assert_eq!(tls_fp(gw.tls, "a.example.com"), Ok(fingerprint(&leaf)));
    env.finish();
}

#[test]
fn t13_a_fifo_where_a_file_belongs_does_not_stall_startup_or_a_reload() {
    let env = Env::new();
    let fifo = |path: &Path| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let made = std::process::Command::new("mkfifo")
            .arg(path)
            .status()
            .expect("run mkfifo");
        assert!(made.success());
    };
    let acme = env.state().join("acme");
    fifo(&bundle_path(&env.state(), "a.example.com"));
    fifo(&acme.join("fullchain.pem"));
    fifo(&acme.join("privkey.pem"));
    fifo(&env.state().join("applied-config"));
    fifo(&env.dir().join("pipe.crt"));
    fifo(&env.dir().join("pipe.key"));
    let site = backend("site");
    let body = |tag: u32| {
        format!(
            "{}{}\n[[cert]]\nhost = \"p.example.com\"\ncert = \"{}\"\nkey = \"{}\"\n{}# {tag}\n",
            domain("example.com", "none", Some(false)),
            route("example.com", "site", site),
            env.dir().join("pipe.crt").display(),
            env.dir().join("pipe.key").display(),
            env.acme(&pinned(&["a.example.com"]))
        )
    };
    let path = env.write_config(&body(0));
    // A pipe as a drop-in fails the check at once. It does not hang it.
    fifo(&env.dir().join("gateway.d").join("pipe.toml"));
    assert!(config_check(&path).is_err());
    std::fs::remove_dir_all(env.dir().join("gateway.d")).unwrap();

    env.world.allow_orders("a.example.com", 1);
    let gw = env.start();
    assert_eq!(
        http_get(gw.plain, "site.example.com"),
        Some((200, "site".into()))
    );
    assert!(eventually(WAIT, || gw.marker() == Some(gw.disk_marker())));
    // The pipe in the store counts as no certificate, so one is issued.
    let leaf = issued(&env, "a.example.com", 1);
    served(&gw, "a.example.com", &leaf);
    env.write_config(&body(1));
    reload(&gw);
    assert_eq!(
        http_get(gw.plain, "site.example.com"),
        Some((200, "site".into()))
    );
    assert_eq!(tls_fp(gw.tls, "a.example.com"), Ok(fingerprint(&leaf)));
    assert!(eventually(WAIT, || gw.marker() == Some(gw.disk_marker())));
    env.finish();
}
