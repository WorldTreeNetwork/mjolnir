use std::sync::{Arc, Barrier};
use std::thread;

use mjolnir_blob_ledger::{
    Completion, Error, GrantId, GrantKey, GrantRegistration, IssuerId, Label, LeaseId,
    LeaseRequest, Ledger, Namespace, ReservationId, Reserve, ScopeDigest,
};

const ISSUER: &str = "issuer-a";
const OTHER: &str = "issuer-b";
const NS: &str = "ns-one";
const OTHER_NS: &str = "ns-two";

fn hex_id(byte: u8) -> String {
    format!("{:02x}", byte).repeat(32)
}

fn key(issuer: &str, namespace: &str, byte: u8) -> GrantKey {
    GrantKey {
        issuer: IssuerId::parse(issuer).unwrap(),
        namespace: Namespace::parse(namespace).unwrap(),
        grant_id: GrantId::parse(&hex_id(byte)).unwrap(),
    }
}

fn reg(grant: GrantKey, parent: Option<GrantKey>, ceiling: i64, exp: i64) -> GrantRegistration {
    GrantRegistration {
        key: grant,
        parent,
        ceiling,
        epoch: 1,
        expires_at: exp,
        now: 1_000,
    }
}

fn open_ready() -> (tempfile::NamedTempFile, Ledger, GrantKey) {
    let file = tempfile::NamedTempFile::new().unwrap();
    let mut ledger = Ledger::open(file.path()).unwrap();
    let parent = key(ISSUER, NS, 1);
    ledger
        .set_epoch(&parent.issuer, &parent.namespace, 1)
        .unwrap();
    ledger
        .register_grant(&reg(parent.clone(), None, 100, 5_000))
        .unwrap();
    (file, ledger, parent)
}

#[test]
fn migration_survives_reopen() {
    let file = tempfile::NamedTempFile::new().unwrap();
    Ledger::open(file.path()).unwrap();
    let ledger = Ledger::open(file.path()).unwrap();
    let issuer = IssuerId::parse(ISSUER).unwrap();
    let namespace = Namespace::parse(NS).unwrap();
    assert_eq!(ledger.epoch(&issuer, &namespace), Err(Error::EpochMissing));
}

#[test]
fn two_reserves_that_do_not_both_fit_allow_exactly_one() {
    let (file, ledger, parent) = open_ready();
    drop(ledger);
    let path = file.path().to_path_buf();
    let barrier = Arc::new(Barrier::new(2));
    let mut handles = Vec::new();
    for slot in 0..2 {
        let path = path.clone();
        let barrier = Arc::clone(&barrier);
        let parent = parent.clone();
        handles.push(thread::spawn(move || {
            let mut ledger = Ledger::open(&path).unwrap();
            barrier.wait();
            ledger.reserve(&Reserve {
                key: parent,
                reservation_id: ReservationId::parse(&format!("race-{slot}")).unwrap(),
                bytes: 60,
                now: 1_100,
            })
        }));
    }
    let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    let allows = results.iter().filter(|r| r.is_ok()).count();
    let denials = results
        .iter()
        .filter(|r| matches!(r, Err(Error::CeilingExceeded { .. })))
        .count();
    assert_eq!(allows, 1);
    assert_eq!(denials, 1);
    let ledger = Ledger::open(&path).unwrap();
    let account = ledger.account(&parent).unwrap();
    assert_eq!(account.outstanding, 60);
    assert_eq!(account.charged, 0);
    assert_eq!(account.ceiling - account.outstanding, 40);
}

#[test]
fn restart_keeps_the_reservation_and_settle_is_once() {
    let (file, mut ledger, parent) = open_ready();
    let id = ReservationId::parse("hold-1").unwrap();
    ledger
        .reserve(&Reserve {
            key: parent.clone(),
            reservation_id: id.clone(),
            bytes: 70,
            now: 1_100,
        })
        .unwrap();
    drop(ledger);
    let mut ledger = Ledger::open(file.path()).unwrap();
    let account = ledger.account(&parent).unwrap();
    assert_eq!(account.outstanding, 70);
    let err = ledger
        .reserve(&Reserve {
            key: parent.clone(),
            reservation_id: ReservationId::parse("hold-2").unwrap(),
            bytes: 40,
            now: 1_200,
        })
        .unwrap_err();
    assert!(matches!(err, Error::CeilingExceeded { .. }));
    let settled = ledger.settle(&id, Completion::Delivered, 1_300).unwrap();
    assert!(settled.settled);
    let again = ledger.settle(&id, Completion::Delivered, 1_400).unwrap();
    assert_eq!(again.completion, Some(Completion::Delivered));
    assert_eq!(
        ledger
            .settle(&id, Completion::Ambiguous, 1_500)
            .unwrap_err(),
        Error::CompletionConflict
    );
    let account = ledger.account(&parent).unwrap();
    assert_eq!(account.charged, 70);
    assert_eq!(account.outstanding, 0);
}

#[test]
fn disconnect_and_ambiguous_are_not_refunded() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let mut ledger = Ledger::open(file.path()).unwrap();
    let parent = key(ISSUER, NS, 3);
    ledger
        .set_epoch(&parent.issuer, &parent.namespace, 1)
        .unwrap();
    ledger
        .register_grant(&reg(parent.clone(), None, 5_000, 9_000))
        .unwrap();
    let id = ReservationId::parse("body-1000").unwrap();
    ledger
        .reserve(&Reserve {
            key: parent.clone(),
            reservation_id: id.clone(),
            bytes: 1_000,
            now: 1_100,
        })
        .unwrap();
    ledger.settle(&id, Completion::Disconnected, 1_200).unwrap();
    let account = ledger.account(&parent).unwrap();
    assert_eq!(account.charged, 1_000);
    assert_eq!(account.outstanding, 0);
    let retry = ledger.reserve(&Reserve {
        key: parent.clone(),
        reservation_id: ReservationId::parse("retry").unwrap(),
        bytes: 4_100,
        now: 1_300,
    });
    assert!(matches!(retry, Err(Error::CeilingExceeded { .. })));
    ledger
        .reserve(&Reserve {
            key: parent.clone(),
            reservation_id: ReservationId::parse("fits").unwrap(),
            bytes: 4_000,
            now: 1_300,
        })
        .unwrap();
    let ambiguous = ReservationId::parse("maybe").unwrap();
    // 1000 charged + 4000 outstanding leaves no room; settle the open row as ambiguous.
    ledger
        .settle(
            &ReservationId::parse("fits").unwrap(),
            Completion::Ambiguous,
            1_400,
        )
        .unwrap();
    assert_eq!(ledger.account(&parent).unwrap().charged, 5_000);
    assert_eq!(
        ledger
            .settle(&ambiguous, Completion::Ambiguous, 1_500)
            .unwrap_err(),
        Error::ReservationMissing
    );
}

#[test]
fn recover_after_restart_charges_open_reserves_once() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let mut ledger = Ledger::open(file.path()).unwrap();
    let parent = key(ISSUER, NS, 4);
    ledger
        .set_epoch(&parent.issuer, &parent.namespace, 1)
        .unwrap();
    ledger
        .register_grant(&reg(parent.clone(), None, 100, 9_000))
        .unwrap();
    ledger
        .reserve(&Reserve {
            key: parent.clone(),
            reservation_id: ReservationId::parse("open").unwrap(),
            bytes: 25,
            now: 1_100,
        })
        .unwrap();
    drop(ledger);
    let mut ledger = Ledger::open(file.path()).unwrap();
    assert_eq!(ledger.recover_ambiguous(2_000).unwrap(), 1);
    assert_eq!(ledger.recover_ambiguous(2_100).unwrap(), 0);
    let account = ledger.account(&parent).unwrap();
    assert_eq!(account.charged, 25);
    assert_eq!(account.outstanding, 0);
    let row = ledger
        .settle(
            &ReservationId::parse("open").unwrap(),
            Completion::Ambiguous,
            2_200,
        )
        .unwrap();
    assert_eq!(row.completion, Some(Completion::Ambiguous));
    assert_eq!(ledger.account(&parent).unwrap().charged, 25);
}

#[test]
fn child_reserve_fails_when_the_parent_remainder_is_short() {
    let (_file, mut ledger, parent) = open_ready();
    let child = key(ISSUER, NS, 2);
    ledger
        .register_grant(&reg(child.clone(), Some(parent.clone()), 100, 5_000))
        .unwrap();
    ledger
        .reserve(&Reserve {
            key: parent.clone(),
            reservation_id: ReservationId::parse("parent-spent").unwrap(),
            bytes: 90,
            now: 1_100,
        })
        .unwrap();
    let err = ledger
        .reserve(&Reserve {
            key: child.clone(),
            reservation_id: ReservationId::parse("child").unwrap(),
            bytes: 11,
            now: 1_200,
        })
        .unwrap_err();
    assert_eq!(
        err,
        Error::CeilingExceeded {
            grant_id: parent.grant_id.as_str().to_owned(),
        }
    );
    assert_eq!(ledger.account(&child).unwrap().outstanding, 0);
    assert_eq!(ledger.account(&parent).unwrap().outstanding, 90);
}

#[test]
fn same_grant_attenuation_shares_one_counter() {
    let (_file, mut ledger, parent) = open_ready();
    ledger
        .reserve(&Reserve {
            key: parent.clone(),
            reservation_id: ReservationId::parse("spent").unwrap(),
            bytes: 90,
            now: 1_100,
        })
        .unwrap();
    ledger
        .settle(
            &ReservationId::parse("spent").unwrap(),
            Completion::Delivered,
            1_150,
        )
        .unwrap();
    let err = ledger
        .reserve(&Reserve {
            key: parent.clone(),
            reservation_id: ReservationId::parse("other-provider").unwrap(),
            bytes: 11,
            now: 1_200,
        })
        .unwrap_err();
    assert!(matches!(err, Error::CeilingExceeded { .. }));
    assert_eq!(ledger.account(&parent).unwrap().charged, 90);
}

#[test]
fn proof_overhead_is_the_callers_byte_count() {
    let (_file, mut ledger, _parent) = open_ready();
    // Replace the 100-byte grant with a 16384 ceiling via a sibling issuer namespace.
    let grant = key(ISSUER, "proof-ns", 9);
    ledger
        .set_epoch(&grant.issuer, &grant.namespace, 1)
        .unwrap();
    ledger
        .register_grant(&reg(grant.clone(), None, 16_384, 9_000))
        .unwrap();
    let err = ledger
        .reserve(&Reserve {
            key: grant,
            reservation_id: ReservationId::parse("proof").unwrap(),
            bytes: 16_384 + 64,
            now: 1_100,
        })
        .unwrap_err();
    assert!(matches!(err, Error::CeilingExceeded { .. }));
}

#[test]
fn wrong_issuer_and_namespace_do_not_link() {
    let (_file, mut ledger, parent) = open_ready();
    let other_issuer = key(OTHER, NS, 5);
    ledger
        .set_epoch(&other_issuer.issuer, &other_issuer.namespace, 1)
        .unwrap();
    let err = ledger
        .register_grant(&reg(other_issuer, Some(parent.clone()), 10, 5_000))
        .unwrap_err();
    assert_eq!(err, Error::WrongIssuer);

    let other_ns = key(ISSUER, OTHER_NS, 6);
    ledger
        .set_epoch(&other_ns.issuer, &other_ns.namespace, 1)
        .unwrap();
    let err = ledger
        .register_grant(&reg(other_ns, Some(parent.clone()), 10, 5_000))
        .unwrap_err();
    assert_eq!(err, Error::WrongNamespace);

    let missing_parent = key(ISSUER, NS, 7);
    let child = key(ISSUER, NS, 8);
    let err = ledger
        .register_grant(&reg(child, Some(missing_parent), 10, 5_000))
        .unwrap_err();
    assert_eq!(err, Error::ParentMissing);
}

#[test]
fn epoch_expiry_and_parent_revocation_deny_the_next_reserve() {
    let (_file, mut ledger, parent) = open_ready();
    let child = key(ISSUER, NS, 2);
    ledger
        .register_grant(&reg(child.clone(), Some(parent.clone()), 50, 2_000))
        .unwrap();
    ledger
        .set_epoch(&parent.issuer, &parent.namespace, 2)
        .unwrap();
    let err = ledger
        .reserve(&Reserve {
            key: child.clone(),
            reservation_id: ReservationId::parse("stale").unwrap(),
            bytes: 1,
            now: 1_100,
        })
        .unwrap_err();
    assert!(matches!(err, Error::EpochMismatch { .. }));
    assert_eq!(
        ledger.set_epoch(&parent.issuer, &parent.namespace, 1),
        Err(Error::EpochRollback)
    );
    let (_fresh_file, mut ledger, parent) = open_ready();
    ledger
        .register_grant(&reg(child.clone(), Some(parent.clone()), 50, 2_000))
        .unwrap();
    ledger.revoke(&parent).unwrap();
    let err = ledger
        .reserve(&Reserve {
            key: child.clone(),
            reservation_id: ReservationId::parse("revoked").unwrap(),
            bytes: 1,
            now: 1_100,
        })
        .unwrap_err();
    assert_eq!(
        err,
        Error::Revoked {
            grant_id: parent.grant_id.as_str().to_owned(),
        }
    );

    let fresh = key(ISSUER, "late", 9);
    ledger
        .set_epoch(&fresh.issuer, &fresh.namespace, 1)
        .unwrap();
    ledger
        .register_grant(&reg(fresh.clone(), None, 10, 1_500))
        .unwrap();
    let err = ledger
        .reserve(&Reserve {
            key: fresh,
            reservation_id: ReservationId::parse("late").unwrap(),
            bytes: 1,
            now: 1_500,
        })
        .unwrap_err();
    assert!(matches!(err, Error::Expired { .. }));
}

#[test]
fn renewal_does_not_move_the_counter_or_the_identity() {
    let (_file, mut ledger, parent) = open_ready();
    ledger
        .reserve(&Reserve {
            key: parent.clone(),
            reservation_id: ReservationId::parse("spent").unwrap(),
            bytes: 100,
            now: 1_100,
        })
        .unwrap();
    ledger
        .settle(
            &ReservationId::parse("spent").unwrap(),
            Completion::Delivered,
            1_150,
        )
        .unwrap();
    let scope = ScopeDigest::parse(&hex_id(0xab)).unwrap();
    let request = LeaseRequest {
        lease_id: LeaseId::parse("lease-1").unwrap(),
        key: parent.clone(),
        scope: scope.clone(),
        holder: Label::parse("holder-1").unwrap(),
        session: Label::parse("session-1").unwrap(),
        audience: Label::parse("mjolnir-blob-holder").unwrap(),
        now: 1_200,
        ttl_secs: 5,
    };
    let issued = ledger.issue_lease(&request).unwrap();
    assert_eq!(issued.expires_at, 1_205);
    let mut renewed_req = request.clone();
    renewed_req.now = 1_204;
    renewed_req.ttl_secs = 5;
    let renewed = ledger.renew_lease(&renewed_req).unwrap();
    assert_eq!(renewed.expires_at, 1_209);
    assert_eq!(ledger.account(&parent).unwrap().charged, 100);
    renewed_req.now = 1_209;
    assert_eq!(ledger.renew_lease(&renewed_req), Err(Error::LeaseExpired));
    let mut wrong = request.clone();
    wrong.now = 1_206;
    wrong.scope = ScopeDigest::parse(&hex_id(0xcd)).unwrap();
    assert_eq!(
        ledger.renew_lease(&wrong).unwrap_err(),
        Error::LeaseIdentityMismatch
    );
    assert_eq!(ledger.lease(&request.lease_id).unwrap().expires_at, 1_209);
    assert_eq!(ledger.account(&parent).unwrap().charged, 100);
    assert_eq!(
        ledger
            .issue_lease(&LeaseRequest {
                ttl_secs: 6,
                ..request
            })
            .unwrap_err(),
        Error::LeaseTtl
    );
}

#[test]
fn lease_does_not_pass_grant_expiry() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let mut ledger = Ledger::open(file.path()).unwrap();
    let grant = key(ISSUER, NS, 1);
    ledger
        .set_epoch(&grant.issuer, &grant.namespace, 1)
        .unwrap();
    ledger
        .register_grant(&reg(grant.clone(), None, 10, 1_103))
        .unwrap();
    let request = LeaseRequest {
        lease_id: LeaseId::parse("short").unwrap(),
        key: grant,
        scope: ScopeDigest::parse(&hex_id(1)).unwrap(),
        holder: Label::parse("h").unwrap(),
        session: Label::parse("s").unwrap(),
        audience: Label::parse("mjolnir-blob-share").unwrap(),
        now: 1_100,
        ttl_secs: 5,
    };
    let lease = ledger.issue_lease(&request).unwrap();
    assert_eq!(lease.expires_at, 1_103);
}

#[test]
fn repeated_reserve_of_the_same_id_does_not_double_count() {
    let (_file, mut ledger, parent) = open_ready();
    let id = ReservationId::parse("same").unwrap();
    let req = Reserve {
        key: parent.clone(),
        reservation_id: id,
        bytes: 30,
        now: 1_100,
    };
    ledger.reserve(&req).unwrap();
    assert_eq!(
        ledger.reserve(&req).unwrap_err(),
        Error::ReservationConflict
    );
    assert_eq!(ledger.account(&parent).unwrap().outstanding, 30);
    let mut other = req.clone();
    other.bytes = 10;
    assert_eq!(
        ledger.reserve(&other).unwrap_err(),
        Error::ReservationConflict
    );
}

#[test]
fn child_cannot_raise_the_parent_ceiling() {
    let (_file, mut ledger, parent) = open_ready();
    let child = key(ISSUER, NS, 2);
    let err = ledger
        .register_grant(&reg(child, Some(parent), 101, 5_000))
        .unwrap_err();
    assert_eq!(err, Error::ChildCeiling);
}

#[test]
fn open_failure_is_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        Ledger::open(dir.path()),
        Err(Error::Unavailable(_))
    ));
}

#[test]
fn attenuation_and_child_creation_respect_prior_spend() {
    let (_file, mut ledger, parent) = open_ready();
    let mut req = Reserve {
        key: parent.clone(),
        reservation_id: ReservationId::parse("earlier").unwrap(),
        bytes: 80,
        now: 1100,
    };
    ledger.reserve(&req).unwrap();
    req.reservation_id = ReservationId::parse("later").unwrap();
    req.bytes = 11;
    assert!(matches!(
        ledger.reserve_attenuated(&req, 90),
        Err(Error::CeilingExceeded { .. })
    ));
    let child = key(ISSUER, NS, 2);
    assert_eq!(
        ledger.register_grant(&reg(child.clone(), Some(parent.clone()), 21, 5000)),
        Err(Error::ChildCeiling)
    );
    ledger.revoke(&parent).unwrap();
    assert!(matches!(
        ledger.register_grant(&reg(child, Some(parent), 10, 5000)),
        Err(Error::Revoked { .. })
    ));
}

#[test]
fn serving_cannot_reinitialize_a_lost_ledger() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap().join("ledger.db");
    assert!(Ledger::open_existing(&path).is_err());
    assert!(!path.exists());
    std::fs::write(&path, []).unwrap();
    assert!(matches!(
        Ledger::open_existing(&path),
        Err(Error::UnsupportedSchema(0))
    ));
    drop(Ledger::open(&path).unwrap());
    Ledger::open_existing(&path).unwrap();
}

#[test]
fn metadata_requires_exact_registered_ancestry_and_live_epoch() {
    let (_file, mut ledger, parent) = open_ready();
    let child = key(ISSUER, NS, 7);
    ledger
        .register_grant(&reg(child.clone(), Some(parent.clone()), 50, 2000))
        .unwrap();
    ledger
        .check_grant(&child, Some(&parent.grant_id), 1, 1100)
        .unwrap();
    assert_eq!(
        ledger.check_grant(&child, None, 1, 1100),
        Err(Error::ParentMismatch)
    );
    assert!(matches!(
        ledger.check_grant(&child, Some(&parent.grant_id), 2, 1100),
        Err(Error::EpochMismatch { .. })
    ));
    ledger.revoke(&parent).unwrap();
    assert!(matches!(
        ledger.check_grant(&child, Some(&parent.grant_id), 1, 1100),
        Err(Error::Revoked { .. })
    ));
}

#[test]
fn crash_recovery_charges_more_than_one_page() {
    let (_file, mut ledger, key) = open_ready();
    for i in 0..90 {
        ledger
            .reserve(&Reserve {
                key: key.clone(),
                reservation_id: ReservationId::parse(&format!("page-{i}")).unwrap(),
                bytes: 1,
                now: 1100,
            })
            .unwrap();
    }
    assert_eq!(ledger.recover_ambiguous(1200).unwrap(), 90);
    assert_eq!(ledger.recover_ambiguous(1201).unwrap(), 0);
    let account = ledger.account(&key).unwrap();
    assert_eq!((account.charged, account.outstanding), (90, 0));
}
