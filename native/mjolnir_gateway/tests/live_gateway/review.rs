//! The findings of the final code review: A1 to A6, and the three smaller
//! ones that followed them.
//!
//! Some cases deny the gateway a directory through its mode. Root is not
//! denied, so each of those says so on stderr and ends early when the mode
//! has no effect.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::Stdio;

use super::more::{
    account_failure_is_tried_once, attempt, now_unix, reload, reloads, seed_journal,
};
use super::*;

fn chmod(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod");
}

/// Root ignores directory modes. Say that the case did not run.
fn skipped_as_root(case: &str) {
    eprintln!("SKIPPED as root, a directory mode denies nothing: {case}");
}

fn logged_failure(gw: &Gw, name: &str) -> bool {
    gw.log()
        .lines()
        .any(|line| line.contains(name) && line.contains("state=\"failed\""))
}

fn one_name(env: &Env, name: &str, extra: &str) -> String {
    format!(
        "{}{}",
        domain("example.com", "none", Some(false)),
        env.acme(&format!("{}\n{extra}", pinned(&[name])))
    )
}

// ── A1. A certificate that looks fresh does not erase an attempt ─────────────

#[test]
fn t14_a1_a_refused_renewal_keeps_its_wait_while_the_incumbent_looks_fresh() {
    let env = Env::new();
    let name = "a.example.com";
    // Ninety days of life, twenty left: due with a thirty-day lead.
    let old = seed_bundle(&env.state(), name, days(-70), days(20));
    env.world.set_order_error(name, 429, Some("7200"));
    env.world.allow_orders(name, 1);
    let lead = |days: u64| {
        one_name(
            &env,
            name,
            &format!("renew_before_secs = {}", days * 86_400),
        )
    };
    env.write_config(&lead(30));
    let mut gw = env.start();
    assert!(
        eventually(WAIT, || logged_failure(&gw, name)),
        "the refusal was not logged\n{}",
        gw.log()
    );
    let kept = attempt(&env, name).expect("the record of the refused order");
    assert_eq!(kept.1, 7200);

    // With a one-day lead the same certificate is not due. Passes run, and
    // none of them may take the refused order's wait away.
    env.write_config(&lead(1));
    reload(&gw);
    gw.wait_log("state=\"idle\"");
    settle(&env);
    assert_eq!(
        attempt(&env, name),
        Some(kept),
        "a pass in which the certificate looked fresh erased the wait"
    );

    // The lead is thirty days again, in a new process.
    gw.kill();
    env.write_config(&lead(30));
    let gw = env.start();
    gw.wait_log("state=\"waiting\"");
    settle(&env);
    assert_eq!(
        env.world.orders_for(name),
        1,
        "ordered again inside the wait"
    );
    assert_eq!(attempt(&env, name), Some(kept));
    assert_eq!(tls_fp(gw.tls, name), Ok(fingerprint(&old.der)));
    env.finish();
}

#[test]
fn t14_a1_a_certificate_that_was_not_synced_keeps_its_wait_across_a_pass_and_a_restart() {
    let env = Env::new();
    let name = "a.example.com";
    env.world.allow_orders(name, 1);
    env.world.hold(Stage::Finalize, name);
    env.write_config(&one_name(&env, name, ""));
    let mut gw = env.start();
    env.world.wait_held(Stage::Finalize, name);

    // Write and search, no read: the bundle is renamed into place, and the
    // directory cannot be opened to sync it.
    let dir = name_dir(&env.state(), name);
    chmod(&dir, 0o300);
    let denied = std::fs::read_dir(&dir).is_err();
    env.world.release(Stage::Finalize, name);
    let leaf = issued(&env, name, 1);
    // The certificate was checked before it was written, and is served.
    served(&gw, name, &leaf);
    assert!(eventually(WAIT, || env.world.live_records().is_empty()));
    if !denied {
        skipped_as_root("an unsynced certificate keeps its wait");
        env.finish();
        return;
    }
    let kept = attempt(&env, name).expect("the wait of a certificate a crash could still lose");

    // The directory still cannot be synced. Later passes and a reload see a
    // fresh certificate there, which shows nothing about its durability.
    reload(&gw);
    settle(&env);
    assert_eq!(
        attempt(&env, name),
        Some(kept),
        "a later pass erased the wait of a certificate that was never synced"
    );
    gw.kill();
    let gw = env.start();
    assert_eq!(tls_fp(gw.tls, name), Ok(fingerprint(&leaf)));
    settle(&env);
    assert_eq!(attempt(&env, name), Some(kept), "after a restart");
    assert_eq!(env.world.orders_for(name), 1);
    chmod(&dir, 0o700);
    env.finish();
}

// ── A2. Every directory is synced before every order and registration ────────

#[test]
fn t14_a2_nothing_is_ordered_while_the_store_directory_cannot_be_synced() {
    let env = Env::new();
    let name = "a.example.com";
    seed_account(&env.state(), &env.world.directory_url());
    env.world.allow_accounts(0);
    env.write_config(&one_name(&env, name, ""));
    // Write and search, no read: `names/` can be made inside, and `acme/`
    // itself cannot be opened to sync that entry.
    let acme = env.state().join("acme");
    chmod(&acme, 0o300);
    if std::fs::read_dir(&acme).is_ok() {
        chmod(&acme, 0o700);
        skipped_as_root("no order while acme/ cannot be synced");
        env.finish();
        return;
    }
    let mut gw = env.start();
    assert!(
        eventually(WAIT, || logged_failure(&gw, name)),
        "{}",
        gw.log()
    );
    // Later passes of the same process find `names/` already there.
    settle(&env);
    assert_eq!(
        env.world.orders_for(name),
        0,
        "ordered in a later pass, with acme/ still not synced"
    );

    // So does a new process.
    gw.kill();
    let gw = env.start();
    assert!(
        eventually(WAIT, || logged_failure(&gw, name)),
        "{}",
        gw.log()
    );
    settle(&env);
    assert_eq!(
        env.world.orders_for(name),
        0,
        "ordered after a restart, with acme/ still not synced"
    );
    assert_eq!(
        attempt(&env, name),
        None,
        "a wait was recorded for an order that was never placed"
    );

    // Repaired: the next pass orders, with no reload and no hour of waiting.
    env.world.allow_orders(name, 1);
    chmod(&acme, 0o700);
    let leaf = issued(&env, name, 1);
    served(&gw, name, &leaf);
    env.finish();
}

#[test]
fn t14_a2_no_account_is_registered_while_the_state_root_cannot_be_synced() {
    let mut env = Env::new();
    // The account wait ends quickly, so one process tries more than once.
    env.timing.account_retry = 300;
    let name = "a.example.com";
    env.write_config(&one_name(&env, name, ""));
    let state = env.state();
    chmod(&state, 0o300);
    if std::fs::read_dir(&state).is_ok() {
        chmod(&state, 0o700);
        skipped_as_root("no registration while the state root cannot be synced");
        env.finish();
        return;
    }
    let mut gw = env.start();
    gw.wait_log("account setup failed");
    // `acme/` exists from the first try. The second must sync all the same.
    std::thread::sleep(Duration::from_millis(1_500));
    assert_eq!(
        env.world.count(|ev| *ev == Ev::NewAccount),
        0,
        "registered on a later try, with the state root still not synced"
    );
    gw.kill();
    let gw = env.start();
    gw.wait_log("account setup failed");
    std::thread::sleep(Duration::from_millis(1_500));
    assert_eq!(
        env.world.count(|ev| *ev == Ev::NewAccount),
        0,
        "after a restart"
    );
    assert_eq!(env.world.count(|ev| matches!(ev, Ev::NewOrder(_))), 0);

    env.world.allow_orders(name, 1);
    chmod(&state, 0o700);
    let leaf = issued(&env, name, 1);
    served(&gw, name, &leaf);
    assert_eq!(env.world.count(|ev| *ev == Ev::NewAccount), 1);
    env.finish();
}

// ── A3. Startup with another table's marker still in place ───────────────────

#[test]
fn t14_a3_startup_serves_nothing_while_another_tables_marker_survives() {
    let env = Env::new();
    let to = backend("b");
    let path = env.write_config(&format!(
        "{}{}",
        domain("example.com", "none", Some(false)),
        route("example.com", "v", to)
    ));
    let state = env.state();
    let marker = state.join("applied-config");
    let lock_in = |contents: &str| {
        chmod(&state, 0o755);
        if marker.exists() {
            chmod(&marker, 0o644);
        }
        std::fs::write(&marker, contents).unwrap();
        // Neither removal nor truncation is allowed.
        chmod(&marker, 0o444);
        chmod(&state, 0o555);
    };
    let unlock = || {
        chmod(&state, 0o755);
        chmod(&marker, 0o644);
    };

    // The digest of some other configuration.
    let earlier = format!("{}\n", "ab".repeat(32));
    lock_in(&earlier);
    if std::fs::write(state.join("probe"), b"").is_ok() {
        unlock();
        skipped_as_root("startup with a marker that cannot be removed or emptied");
        env.finish();
        return;
    }
    let log_path = env.dir().join("refused.log");
    let mut child = env
        .command()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(&log_path).unwrap())
        .spawn()
        .expect("spawn the gateway");
    let log = || std::fs::read_to_string(&log_path).unwrap_or_default();
    let mut exit = None;
    eventually(WAIT, || {
        exit = child.try_wait().expect("wait");
        exit.is_some() || log().contains("Gateway ready")
    });
    let _ = child.kill();
    let _ = child.wait();
    let (log, left) = (log(), read_marker(&state));
    assert!(
        exit.is_some_and(|status| !status.success()),
        "the gateway did not refuse to start; exit {exit:?}, marker {left:?}\n{log}"
    );
    assert!(
        !log.contains("listener on"),
        "a listener was bound before the refusal\n{log}"
    );
    assert!(
        log.contains("applied-config") && log.contains("not starting"),
        "the refusal does not say why\n{log}"
    );
    assert_eq!(left, Some(earlier), "the marker was changed");

    // The same file with this configuration's digest is true evidence.
    unlock();
    let own = format!("{}\n", check_digest(&path));
    lock_in(&own);
    let gw = env.start();
    assert_eq!(http_get(gw.plain, "v.example.com"), Some((200, "b".into())));
    assert_eq!(gw.marker(), Some(own));
    drop(gw);
    unlock();
    env.finish();
}

// ── A4. The offline listener check ───────────────────────────────────────────

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[test]
fn t14_a4_the_offline_check_compares_tcp_listeners_and_lets_udp_share_a_port() {
    let env = Env::new();
    let path = env.config_path();
    let rest = format!(
        "{}{}",
        domain("example.com", "none", Some(false)),
        env.static_tls()
    );
    let write = |listeners: &str| std::fs::write(&path, format!("{listeners}{rest}")).unwrap();
    let port = free_port();

    // The metrics endpoint is TCP. On the plain listener's address the
    // daemon cannot bind both, whatever the QUIC port is.
    write(&format!(
        "listen = \"127.0.0.1:{port}\"\nlisten_tls = \"127.0.0.1:0\"\n\n[quic]\nlisten = \"127.0.0.1:0\"\nprotocol = \"iroh-qad\"\nmetrics = \"127.0.0.1:{port}\"\n"
    ));
    let refused = config_check(&path).expect_err("metrics on the plain listener's address");
    assert!(
        refused.contains("metrics") && refused.contains("share"),
        "{refused}"
    );
    let classified = env.run(&[
        "config",
        "classify",
        "x.example.com",
        "--config",
        path.to_str().unwrap(),
    ]);
    assert!(!classified.status.success() && classified.stdout.is_empty());

    // On Linux a wildcard address covers the specific one on the same port.
    // Elsewhere both bind, and the check must not refuse them.
    write(&format!(
        "listen = \"0.0.0.0:{port}\"\nlisten_tls = \"127.0.0.1:{port}\"\n"
    ));
    if cfg!(target_os = "linux") {
        let refused = config_check(&path).expect_err("a wildcard over a specific address");
        assert!(refused.contains("share"), "{refused}");
    } else {
        config_check(&path).expect("a wildcard beside a specific address");
        drop(env.start());
    }

    // TCP and UDP on one address and port are two sockets that do not meet.
    write(&format!(
        "listen = \"127.0.0.1:0\"\nlisten_tls = \"127.0.0.1:{port}\"\n\n[quic]\nlisten = \"127.0.0.1:{port}\"\nprotocol = \"iroh-qad\"\n"
    ));
    config_check(&path).expect("TLS over TCP and QUIC over UDP on one port");
    let gw = env.start();
    assert_eq!((gw.tls, gw.quic), (port, Some(port)));
    let want = Ok(fingerprint(&env.static_cert.der));
    assert_eq!(tls_fp(port, "static.example.com"), want);
    assert_eq!(
        quic_leaf(port, "static.example.com").map(|der| fingerprint(&der)),
        want
    );
    drop(gw);
    env.finish();
}

// ── A5. A store that fails before the rename ─────────────────────────────────

#[test]
fn t14_a5_a_store_that_fails_before_the_rename_fails_the_name_and_not_the_issuer() {
    let mut env = Env::new();
    env.timing.pass = ONE_PASS;
    let (a, b) = ("a.example.com", "b.example.com");
    env.world.allow_orders(a, 1);
    env.world.allow_orders(b, 1);
    env.world.hold(Stage::Finalize, a);
    env.write_config(&format!(
        "{}{}",
        domain("example.com", "none", Some(false)),
        env.acme(&pinned(&[a, b]))
    ));
    let gw = env.start();
    env.world.wait_held(Stage::Finalize, a);

    // A pipe where the bundle goes, in a directory that takes no new file.
    // The temporary file cannot be made, so nothing is renamed. Reading the
    // pipe to see what is there would wait for a writer that never comes.
    let dir = name_dir(&env.state(), a);
    let pipe = dir.join("bundle.pem");
    let made = std::process::Command::new("mkfifo")
        .arg(&pipe)
        .status()
        .expect("run mkfifo");
    assert!(made.success());
    chmod(&dir, 0o500);
    let denied = std::fs::write(dir.join("probe"), b"").is_err();
    if !denied {
        std::fs::remove_file(dir.join("probe")).unwrap();
        std::fs::remove_file(&pipe).unwrap();
        chmod(&dir, 0o700);
        skipped_as_root("a store that fails before the rename");
    }
    env.world.release(Stage::Finalize, a);
    let b_leaf = wait_for(Duration::from_secs(8), || {
        env.world.issued(b).first().cloned()
    });
    if denied {
        chmod(&dir, 0o700);
        std::fs::remove_file(&pipe).unwrap();
    }
    let b_leaf = b_leaf.unwrap_or_else(|| {
        panic!(
            "b was not issued: the issuer is stuck behind a's store. Events: {:?}\n{}",
            env.world.events(),
            gw.log()
        )
    });
    served(&gw, b, &b_leaf);
    assert!(
        eventually(WAIT, || env.world.live_records().is_empty()),
        "TXT records left: {:?}",
        env.world.live_records()
    );
    if denied {
        assert!(logged_failure(&gw, a), "{}", gw.log());
        assert!(attempt(&env, a).is_some(), "the failed name lost its wait");
        assert!(tls_fp(gw.tls, a).is_err() || tls_fp(gw.tls, a) == Ok(fingerprint(&b_leaf)));
    }
    env.finish();
}

// ── A6. One bundle that cannot be read on a reload ───────────────────────────

#[test]
fn t14_a6_a_bundle_that_cannot_be_read_on_reload_keeps_its_live_certificate() {
    let mut env = Env::new().with_gate();
    // Only a start or a reload begins a pass, so the issuer never looks at
    // the store while the bundle is out of reach.
    env.timing.pass = ONE_PASS;
    env.world.allow_accounts(0);
    let (name, removed) = ("a.example.com", "gone.example.com");
    let a = seed_bundle(&env.state(), name, days(-1), days(80));
    let gone = seed_bundle(&env.state(), removed, days(-1), days(80));
    let acme_on = |tag: u32| format!("{}# {tag}\n", one_name(&env, name, ""));
    env.write_config(&acme_on(0));
    let gw = env.start();
    assert_eq!(tls_fp(gw.tls, name), Ok(fingerprint(&a.der)));
    assert_eq!(tls_fp(gw.tls, removed), Ok(fingerprint(&gone.der)));

    // A directory where the file was: it is there and reading it fails, for
    // root as for anyone. The other bundle is really removed.
    let bundle = bundle_path(&env.state(), name);
    let aside = bundle.with_extension("aside");
    let out_of_reach = || {
        std::fs::rename(&bundle, &aside).unwrap();
        std::fs::create_dir(&bundle).unwrap();
    };
    let back = || {
        std::fs::remove_dir(&bundle).unwrap();
        std::fs::rename(&aside, &bundle).unwrap();
    };
    out_of_reach();
    std::fs::remove_file(bundle_path(&env.state(), removed)).unwrap();
    let gate = env.gate();
    gate.hold("reload:built");
    env.write_config(&acme_on(1));
    gw.hup();
    gate.wait_at("reload:built");
    // The reload has read the store. The file is whole again before the
    // table goes live and before the issuer is told.
    back();
    gate.pass("reload:built");
    assert!(eventually(WAIT, || reloads(&gw) == 1), "{}", gw.log());
    assert_eq!(
        tls_fp(gw.tls, name),
        Ok(fingerprint(&a.der)),
        "one failed read took a name with a healthy certificate off the air\n{}",
        gw.log()
    );
    assert_ne!(
        tls_fp(gw.tls, removed),
        Ok(fingerprint(&gone.der)),
        "a bundle that was removed is still served"
    );
    settle(&env);
    assert_eq!(env.world.events(), Vec::<Ev>::new());

    // With ACME off nothing stored is served, readable or not.
    out_of_reach();
    env.write_config(&domain("example.com", "none", Some(false)));
    gw.hup();
    assert!(eventually(WAIT, || reloads(&gw) == 2), "{}", gw.log());
    assert_eq!(tls_fp(gw.tls, name), Ok(fingerprint(&env.static_cert.der)));
    back();
    assert_eq!(env.world.events(), Vec::<Ev>::new());
    env.finish();
}

// ── 7. The smaller ones ──────────────────────────────────────────────────────

/// The largest `Retry-After` a header can carry as seconds.
const FOREVER: &str = "18446744073709551615";

#[test]
fn t14_account_retry_after_too_long_for_the_clock_is_still_one_registration() {
    account_failure_is_tried_once(429, Some(FOREVER), 24 * 3600, |env| {
        env.acme_as(
            "other@example.com",
            &pinned(&["a.example.com", "b.example.com"]),
        )
    });
}

#[test]
fn t14_order_retry_after_too_long_for_the_clock_is_recorded_as_a_day() {
    let env = Env::new();
    let name = "a.example.com";
    env.world.set_order_error(name, 429, Some(FOREVER));
    env.world.allow_orders(name, 1);
    env.write_config(&one_name(&env, name, ""));
    let mut gw = env.start();
    assert!(
        eventually(WAIT, || logged_failure(&gw, name)),
        "{}",
        gw.log()
    );
    let now = now_unix();
    let (next, backoff) = attempt(&env, name).expect("an attempt record");
    assert_eq!(backoff, 86_400, "the wait recorded for an unusable hint");
    assert!(
        (now + 86_400 - 30..=now + 86_400 + 30).contains(&next),
        "may be ordered again at {next}, now is {now}"
    );
    gw.kill();
    let gw = env.start();
    reload(&gw);
    settle(&env);
    assert_eq!(env.world.orders_for(name), 1);
    env.finish();
}

#[test]
fn t14_txt_records_that_cannot_be_deleted_do_not_starve_the_journals_after_them() {
    let mut env = Env::new();
    env.timing.pass = 300;
    env.world.allow_accounts(0);
    seed_bundle(&env.state(), "a.example.com", days(-1), days(80));
    // Four records fill one pass. Their journals sort before the fifth.
    let mut stuck = Vec::new();
    for name in [
        "s1.example.com",
        "s2.example.com",
        "s3.example.com",
        "s4.example.com",
    ] {
        stuck.extend(seed_journal(&env, name, 1));
    }
    env.world.set_stuck_deletes(&stuck);
    let last = seed_journal(&env, "z.example.com", 1);
    env.write_config(&one_name(&env, "a.example.com", ""));
    let gw = env.start();
    let deleted = |id: &String| !env.world.live_records().contains(id);
    assert!(
        eventually(Duration::from_secs(8), || deleted(&last[0])),
        "the record behind four stuck ones was never tried. Events: {:?}",
        env.world.events()
    );
    let journal = name_dir(&env.state(), "z.example.com").join("txt.json");
    assert!(eventually(WAIT, || !journal.exists()));
    let mut left = env.world.live_records();
    left.sort();
    stuck.sort();
    assert_eq!(left, stuck);

    // The stuck ones are still tried, and go once Cloudflare lets them.
    env.world.set_stuck_deletes(&[]);
    assert!(eventually(WAIT, || env.world.live_records().is_empty()));
    drop(gw);
    env.finish();
}

// ── Siblings ─────────────────────────────────────────────────────────────────

#[test]
fn t14_http01_answers_come_from_small_regular_files_only() {
    let mut env = Env::new();
    let webroot = env.dir().join("http-01");
    std::fs::create_dir(&webroot).unwrap();
    std::fs::write(webroot.join("small"), b"small.key-authorization").unwrap();
    std::fs::write(webroot.join("huge"), vec![b'x'; 1024 * 1024]).unwrap();
    std::fs::create_dir(webroot.join("dir")).unwrap();
    env.extra_env.push((
        "MJOLNIR_HTTP01_DIR".into(),
        webroot.to_str().unwrap().into(),
    ));
    env.write_config(&domain("example.com", "none", Some(false)));
    let gw = env.start();
    let get = |token: &str| {
        let mut sock = TcpStream::connect(("127.0.0.1", gw.plain)).unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        write!(
            sock,
            "GET /.well-known/acme-challenge/{token} HTTP/1.1\r\nHost: a.example.com\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut answer = Vec::new();
        let _ = sock.read_to_end(&mut answer);
        String::from_utf8_lossy(&answer).to_string()
    };
    let small = get("small");
    assert!(
        small.starts_with("HTTP/1.1 200") && small.ends_with("small.key-authorization"),
        "{small}"
    );
    for token in ["huge", "dir", "missing"] {
        let answer = get(token);
        assert!(
            answer.starts_with("HTTP/1.1 404") && answer.len() < 512,
            "{token}: {}",
            &answer[..answer.len().min(200)]
        );
    }
    env.finish();
}
