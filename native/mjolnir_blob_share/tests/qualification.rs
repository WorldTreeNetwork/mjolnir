// SPDX-License-Identifier: AGPL-3.0-or-later
#![cfg(feature = "qualification")]

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Barrier,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use http::{header, HeaderMap, Method};
use mjolnir_blob_ledger::{GrantId, GrantKey, GrantRegistration, IssuerId, Ledger, Namespace};
use mjolnir_blob_share::*;

const ROOT: [u8; 32] = [7; 32];
const GROUP: u64 = 16 * 1024;

struct Authority(bool);
impl IssueAuthority for Authority {
    fn approves(&self, service: &str, _: &Issue) -> bool {
        self.0 && service == "fixture"
    }
}

struct Exchange {
    audience: &'static str,
    namespace: Namespace,
    live: AtomicBool,
}

impl HttpExchange for Exchange {
    fn audience(&self) -> &str {
        self.audience
    }
    fn service(&self) -> &str {
        "fixture"
    }
    fn namespace(&self) -> &Namespace {
        &self.namespace
    }
    fn is_live(&self) -> bool {
        self.live.load(Ordering::SeqCst)
    }
}

struct Fixture {
    dir: tempfile::TempDir,
    store: ShareStore,
    exchange: Exchange,
    issue: Issue,
}

impl Fixture {
    fn new(length: u64, interval: std::ops::Range<u64>, ceiling: i64) -> Self {
        let dir = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let ledger_path = dir.path().join("ledger");
        let share_path = dir.path().join("shares");
        let mut ledger = Ledger::open(&ledger_path).unwrap();
        let parent = GrantKey {
            issuer: IssuerId::parse("issuer").unwrap(),
            namespace: Namespace::parse("fixture-space").unwrap(),
            grant_id: GrantId::parse(&"1".repeat(64)).unwrap(),
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        ledger
            .set_epoch(&parent.issuer, &parent.namespace, 1)
            .unwrap();
        ledger
            .register_grant(&GrantRegistration {
                key: parent.clone(),
                parent: None,
                ceiling,
                epoch: 1,
                now,
                expires_at: now + 120,
            })
            .unwrap();
        ShareStore::provision(&share_path).unwrap();
        let store = ShareStore::open(
            share_path,
            ledger_path,
            "fixture",
            parent.namespace.clone(),
            Duration::from_secs(30),
            Duration::from_secs(60),
        )
        .unwrap();
        let exchange = Exchange {
            audience: AUDIENCE,
            namespace: parent.namespace.clone(),
            live: AtomicBool::new(true),
        };
        let issue = Issue {
            parent,
            parent_of_parent: None,
            epoch: 1,
            resource: Resource { root: ROOT, length },
            interval,
            ceiling,
            expires_at: now + 60,
        };
        Self {
            dir,
            store,
            exchange,
            issue,
        }
    }

    fn reopen(&self, deadline: Duration) -> ShareStore {
        ShareStore::open(
            self.dir.path().join("shares"),
            self.dir.path().join("ledger"),
            "fixture",
            self.issue.parent.namespace.clone(),
            deadline,
            Duration::from_secs(60),
        )
        .unwrap()
    }

    fn ledger(&self) -> Ledger {
        Ledger::open_existing(&self.dir.path().join("ledger")).unwrap()
    }

    fn used(&self) -> i64 {
        self.ledger()
            .account(&self.issue.parent)
            .unwrap()
            .used()
            .unwrap()
    }

    fn mint(&self) -> IssuedShare {
        self.store.issue(&Authority(true), &self.issue).unwrap()
    }

    fn get(&self, headers: &HeaderMap) -> std::result::Result<Session<'_>, Denied> {
        self.store.authorize(
            &self.exchange,
            &Method::GET,
            headers,
            false,
            ROOT,
            Read::Raw,
        )
    }
}

fn headers(handle: &IssuedShare) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::AUTHORIZATION,
        handle.authorization().parse().unwrap(),
    );
    headers
}

#[test]
fn issuance_and_http_credentials_are_separate() {
    let f = Fixture::new(10, 0..10, 100);
    assert!(f.store.issue(&Authority(false), &f.issue).is_err());
    let share = f.mint();
    let token = share.authorization();
    let h = headers(&share);
    let wrong = Exchange {
        audience: "mjolnir-blob-holder",
        ..f.exchange
    };
    assert!(f
        .store
        .authorize(&wrong, &Method::GET, &h, false, ROOT, Read::Raw)
        .is_err());
    let wrong = Exchange {
        audience: "api-proxy",
        ..wrong
    };
    assert!(f
        .store
        .authorize(&wrong, &Method::GET, &h, false, ROOT, Read::Raw)
        .is_err());
    let right = Exchange {
        audience: AUDIENCE,
        ..wrong
    };
    assert!(f
        .store
        .authorize(&right, &Method::GET, &h, true, ROOT, Read::Raw)
        .is_err());
    assert!(f
        .store
        .authorize(&right, &Method::GET, &h, false, [9; 32], Read::Raw)
        .is_err());
    let mut dup = h.clone();
    dup.append(header::AUTHORIZATION, token.parse().unwrap());
    let mut cookie = h.clone();
    cookie.insert(header::COOKIE, "untrusted=1".parse().unwrap());
    let mut proof = h.clone();
    proof.insert("mjolnir-blob-proof", "fixture".parse().unwrap());
    for rejected in [dup, cookie, proof] {
        assert!(f
            .store
            .authorize(&right, &Method::GET, &rejected, false, ROOT, Read::Raw)
            .is_err());
    }
    for invalid in [
        "Bearer biscuit:YWJj".to_owned(),
        token.replacen("Bearer ", "Bearer  ", 1),
        format!("Bearer share:{}", "A".repeat(64)),
    ] {
        let mut rejected = HeaderMap::new();
        rejected.insert(header::AUTHORIZATION, invalid.parse().unwrap());
        assert!(f
            .store
            .authorize(&right, &Method::GET, &rejected, false, ROOT, Read::Raw)
            .is_err());
    }
    let conn = rusqlite::Connection::open(f.dir.path().join("shares")).unwrap();
    let raw = hex::decode(token.strip_prefix("Bearer share:").unwrap()).unwrap();
    let digest: Vec<u8> = conn
        .query_row("SELECT digest FROM shares", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        digest,
        blake3::Hasher::new()
            .update(b"mjolnir/blob-share/v1")
            .update(&raw)
            .finalize()
            .as_bytes()
    );
    assert!(conn
        .execute("UPDATE shares SET parent = child", [])
        .is_err());
}

#[test]
fn metadata_and_full_fallback_require_full_scope() {
    let f = Fixture::new(10, 2..5, 100);
    let mut h = headers(&f.mint());
    h.insert(header::RANGE, "bytes=2-4".parse().unwrap());
    h.insert(header::IF_RANGE, "\"wrong\"".parse().unwrap());
    assert!(f.get(&h).is_err());
    h.remove(header::IF_RANGE);
    assert!(f
        .store
        .authorize(&f.exchange, &Method::HEAD, &h, false, ROOT, Read::Raw)
        .is_err());
    assert_eq!(f.used(), 0);
    let mut session = f.get(&h).unwrap();
    let plan = session.begin().unwrap();
    assert!(plan.partial);
    assert_eq!(plan.interval, 2..5);
    assert!(session.begin().is_err());
    session.release(3).unwrap();
    session.finish().unwrap();
    assert_eq!(f.used(), 3);

    let f = Fixture::new(10, 0..10, 100);
    let mut head = f
        .store
        .authorize(
            &f.exchange,
            &Method::HEAD,
            &headers(&f.mint()),
            false,
            ROOT,
            Read::Raw,
        )
        .unwrap();
    let plan = head.begin().unwrap();
    assert_eq!((plan.content_length, plan.body_bytes), (10, 0));
    head.finish().unwrap();
    assert_eq!(f.used(), 0);
}

#[test]
fn concurrent_workers_and_replayed_bearers_use_one_parent_budget() {
    let f = Fixture::new(60, 0..60, 100);
    let first = headers(&f.mint());
    let second = headers(&f.mint());
    let other = f.reopen(Duration::from_secs(30));
    let barrier = Barrier::new(2);
    let wins = std::thread::scope(|scope| {
        let workers = [(&f.store, &first), (&other, &second)].map(|(store, h)| {
            let exchange = &f.exchange;
            let barrier = &barrier;
            scope.spawn(move || {
                barrier.wait();
                store
                    .authorize(exchange, &Method::GET, h, false, ROOT, Read::Raw)
                    .is_ok()
            })
        });
        workers
            .into_iter()
            .map(|worker| usize::from(worker.join().unwrap()))
            .sum::<usize>()
    });
    assert_eq!(wins, 1);
    assert_eq!(f.used(), 60);
    let restarted = f.reopen(Duration::from_secs(30));
    for h in [first, second] {
        assert!(restarted
            .authorize(&f.exchange, &Method::GET, &h, false, ROOT, Read::Raw)
            .is_err());
    }
}

#[test]
fn abandoned_reservation_survives_restart_and_revocation_is_durable() {
    let f = Fixture::new(10, 0..10, 20);
    let share = f.mint();
    let h = headers(&share);
    let session = f.get(&h).unwrap();
    std::mem::forget(session); // No destructor runs, as on process death.
    let restarted = f.reopen(Duration::from_secs(30));
    let mut retry = restarted
        .authorize(&f.exchange, &Method::GET, &h, false, ROOT, Read::Raw)
        .unwrap();
    retry.begin().unwrap();
    assert_eq!(f.used(), 20);
    restarted.revoke(share.revocation_id()).unwrap();
    assert!(retry.renew().is_err());
    assert!(retry.release(1).is_err());
    assert!(f.get(&h).is_err());
}

#[test]
fn proof_alignment_overhead_and_empty_objects() {
    let mut f = Fixture::new(2 * GROUP, 0..GROUP, GROUP as i64 + 64);
    f.issue.ceiling = GROUP as i64;
    let h = headers(&f.mint());
    let authorize = |h: &HeaderMap, interval| {
        f.store.authorize(
            &f.exchange,
            &Method::GET,
            h,
            false,
            ROOT,
            Read::Proof {
                length: 2 * GROUP,
                interval,
            },
        )
    };
    assert!(authorize(&h, 0..GROUP).is_err());
    f.issue.ceiling += 64;
    let h = headers(&f.mint());
    assert!(authorize(&h, 1..GROUP).is_err());
    assert_eq!(f.used(), 0);
    let mut session = authorize(&h, 0..GROUP).unwrap();
    assert_eq!(session.begin().unwrap().body_bytes, GROUP + 64);
    assert!(session.release(GROUP + 65).is_err());
    assert!(session.release(GROUP + 64).is_err());
    assert_eq!(f.used(), GROUP as i64 + 64);

    let empty = Fixture::new(0, 0..0, 1);
    let mut response = empty.get(&headers(&empty.mint())).unwrap();
    assert_eq!(response.begin().unwrap().interval, 0..0);
    response.finish().unwrap();
}

#[test]
fn live_epoch_parent_transport_deadline_and_missing_state() {
    let f = Fixture::new(1, 0..1, 100);
    let h = headers(&f.mint());
    // The timer includes the durable SQLite reservation. Allow time for
    // sync under load while keeping the session shorter than its 5 s lease.
    let timeout = Duration::from_secs(2);
    let short = f.reopen(timeout);
    let started = std::time::Instant::now();
    let mut session = short
        .authorize(&f.exchange, &Method::GET, &h, false, ROOT, Read::Raw)
        .unwrap();
    session.begin().unwrap();
    assert!(session.deadline() <= std::time::Instant::now() + timeout);
    assert!(session.deadline() >= started + timeout);
    std::thread::sleep(
        session
            .deadline()
            .saturating_duration_since(std::time::Instant::now())
            + Duration::from_millis(5),
    );
    assert!(session.release(1).is_err());

    let mut session = f.get(&h).unwrap();
    session.begin().unwrap();
    f.exchange.live.store(false, Ordering::SeqCst);
    assert!(session.release(1).is_err());
    assert!(f.get(&h).is_err());
    f.exchange.live.store(true, Ordering::SeqCst);

    let mut session = f.get(&h).unwrap();
    session.begin().unwrap();
    f.ledger()
        .set_epoch(&f.issue.parent.issuer, &f.issue.parent.namespace, 2)
        .unwrap();
    assert!(session.renew().is_err());
    assert!(f.get(&h).is_err());

    let f = Fixture::new(1, 0..1, 100);
    let h = headers(&f.mint());
    let mut session = f.get(&h).unwrap();
    session.begin().unwrap();
    f.ledger().revoke(&f.issue.parent).unwrap();
    assert!(session.renew().is_err());
    assert!(f.get(&h).is_err());
    std::fs::remove_file(f.dir.path().join("ledger")).unwrap();
    assert!(f.get(&h).is_err());
    assert!(!f.dir.path().join("ledger").exists());
}

#[test]
fn expired_authority_cannot_issue() {
    let mut f = Fixture::new(1, 0..1, 10);
    f.issue.expires_at -= 61;
    assert!(f.store.issue(&Authority(true), &f.issue).is_err());
}

#[test]
fn live_handle_expires_during_an_exchange() {
    let mut f = Fixture::new(1, 0..1, 10);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    f.issue.expires_at = now + 2;
    let h = headers(&f.mint());
    let mut session = f.get(&h).unwrap();
    session.begin().unwrap();
    let expiry = UNIX_EPOCH + Duration::from_secs(f.issue.expires_at as u64);
    while let Ok(remaining) = expiry.duration_since(SystemTime::now()) {
        std::thread::sleep(remaining + Duration::from_millis(1));
    }
    assert!(session.release(1).is_err());
    assert!(session.renew().is_err());
    assert!(f.get(&h).is_err());
    assert_eq!(f.used(), 1);
}
