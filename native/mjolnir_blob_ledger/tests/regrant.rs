// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

use std::sync::Barrier;

use mjolnir_blob_ledger::{
    Completion, Error, GrantId, GrantKey, GrantRegistration, IssuerId, Ledger, Namespace,
    RegrantRegistration, ReservationId, Reserve, MIGRATION_VERSION,
};
use rusqlite::Connection;

const NOW: i64 = 10;

fn key(id: u8) -> GrantKey {
    GrantKey {
        issuer: IssuerId::parse("issuer").unwrap(),
        namespace: Namespace::parse("namespace").unwrap(),
        grant_id: GrantId::parse(&format!("{id:02x}").repeat(32)).unwrap(),
    }
}

fn grant(id: u8, parent: Option<u8>, ceiling: i64) -> GrantRegistration {
    GrantRegistration {
        key: key(id),
        parent: parent.map(key),
        ceiling,
        epoch: 1,
        expires_at: 100,
        now: NOW,
    }
}

fn child(id: u8, parent: u8, nonce: u8) -> RegrantRegistration {
    let mut child = grant(id, Some(parent), 40);
    child.expires_at = 70;
    RegrantRegistration {
        child,
        signed_parent_grant_id: None,
        parent_ceiling: 60,
        parent_expires_at: 80,
        holder_fingerprint: [1; 32],
        recipient_fingerprint: [2; 32],
        session_id: [3; 32],
        nonce: [nonce; 32],
        parent_token_identity: [4; 32],
        scope_digest: [5; 32],
    }
}

fn reserve(grant_id: u8, id: &str, bytes: i64) -> Reserve {
    Reserve {
        key: key(grant_id),
        reservation_id: ReservationId::parse(id).unwrap(),
        bytes,
        now: NOW,
    }
}

fn ready() -> (tempfile::TempDir, Ledger) {
    let dir = tempfile::tempdir().unwrap();
    let mut ledger = Ledger::open(&dir.path().canonicalize().unwrap().join("ledger.db")).unwrap();
    ledger
        .set_epoch(&key(1).issuer, &key(1).namespace, 1)
        .unwrap();
    ledger.register_grant(&grant(1, None, 100)).unwrap();
    (dir, ledger)
}

#[test]
fn concurrent_replay_has_one_winner_and_leaves_no_partial_child() {
    let (dir, ledger) = ready();
    drop(ledger);
    let path = dir.path().canonicalize().unwrap().join("ledger.db");
    let barrier = Barrier::new(2);
    let mut first = Ledger::open_existing(&path).unwrap();
    let mut second = Ledger::open_existing(&path).unwrap();
    let barrier = &barrier;
    let (a, b) = std::thread::scope(|scope| {
        let a = scope.spawn(move || {
            barrier.wait();
            first.register_child(&child(2, 1, 9))
        });
        let b = scope.spawn(move || {
            barrier.wait();
            second.register_child(&child(3, 1, 9))
        });
        (a.join().unwrap(), b.join().unwrap())
    });
    let (winner, loser) = match (a, b) {
        (Ok(()), Err(Error::RegrantReplay)) => (2, 3),
        (Err(Error::RegrantReplay), Ok(())) => (3, 2),
        other => panic!("expected one registration and one replay, got {other:?}"),
    };

    let mut ledger = Ledger::open_existing(&path).unwrap();
    assert_eq!(ledger.account(&key(winner)).unwrap().used().unwrap(), 0);
    assert_eq!(ledger.account(&key(loser)), Err(Error::GrantMissing));
    assert_eq!(
        ledger.register_child(&child(loser, 1, 9)),
        Err(Error::RegrantReplay)
    );
    assert_eq!(
        ledger.register_child(&child(winner, 1, 10)),
        Err(Error::GrantConflict)
    );
    ledger.register_child(&child(loser, 1, 10)).unwrap();

    let conn = Connection::open(&path).unwrap();
    conn.query_row(
        "SELECT parent_grant_id, signed_parent_grant_id, parent_ceiling, parent_expires_at,
                holder_fingerprint, recipient_fingerprint, session_id, nonce,
                parent_token_identity, scope_digest
         FROM regrant_registrations WHERE grant_id = ?1",
        [key(winner).grant_id.as_str()],
        |row| {
            assert_eq!(row.get::<_, String>(0)?, key(1).grant_id.as_str());
            assert_eq!(row.get::<_, Option<String>>(1)?, None);
            assert_eq!(row.get::<_, i64>(2)?, 60);
            assert_eq!(row.get::<_, i64>(3)?, 80);
            for (column, byte) in [(4, 1), (5, 2), (6, 3), (7, 9), (8, 4), (9, 5)] {
                assert_eq!(row.get::<_, Vec<u8>>(column)?, vec![byte; 32]);
            }
            Ok(())
        },
    )
    .unwrap();
}

#[test]
fn regrant_uses_signed_lineage_live_epoch_and_remaining_ancestor_budget() {
    let (_dir, mut ledger) = ready();
    ledger.register_grant(&grant(2, Some(1), 90)).unwrap();
    let mut reg = child(3, 2, 9);
    assert_eq!(ledger.register_child(&reg), Err(Error::ParentMismatch));
    reg.signed_parent_grant_id = Some(key(1).grant_id);
    reg.child.epoch = 0;
    assert!(matches!(
        ledger.register_child(&reg),
        Err(Error::EpochMismatch { .. })
    ));
    reg.child.epoch = 1;
    reg.parent_expires_at = 69;
    assert_eq!(ledger.register_child(&reg), Err(Error::ChildExpiry));
    reg.parent_expires_at = 80;
    ledger.reserve(&reserve(1, "ancestor", 61)).unwrap();
    assert_eq!(ledger.register_child(&reg), Err(Error::ChildCeiling));
    reg.child.ceiling = 39;
    ledger.reserve(&reserve(2, "parent", 1)).unwrap();
    assert_eq!(ledger.register_child(&reg), Err(Error::ChildCeiling));
    reg.child.ceiling = 38;
    ledger.register_child(&reg).unwrap();
    ledger.revoke(&key(1)).unwrap();
    reg.child.key = key(4);
    assert!(matches!(
        ledger.register_child(&reg),
        Err(Error::Revoked { .. })
    ));
    assert_eq!(ledger.account(&key(4)), Err(Error::GrantMissing));
}

#[test]
fn attenuated_link_caps_parent_total_for_descendants_after_restart() {
    let (dir, mut ledger) = ready();
    ledger.register_child(&child(2, 1, 9)).unwrap();
    let mut descendant = grant(3, Some(2), 40);
    descendant.expires_at = 70;
    ledger.register_grant(&descendant).unwrap();
    ledger.reserve(&reserve(1, "parent", 35)).unwrap();
    ledger
        .settle(
            &ReservationId::parse("parent").unwrap(),
            Completion::Delivered,
            NOW,
        )
        .unwrap();
    drop(ledger);

    let mut ledger =
        Ledger::open_existing(&dir.path().canonicalize().unwrap().join("ledger.db")).unwrap();
    assert_eq!(
        ledger.register_grant(&GrantRegistration {
            key: key(4),
            ceiling: 26,
            ..descendant
        }),
        Err(Error::ChildCeiling)
    );
    assert_eq!(
        ledger.reserve(&reserve(3, "over", 26)),
        Err(Error::CeilingExceeded {
            grant_id: key(1).grant_id.as_str().into()
        })
    );
    assert_eq!(ledger.account(&key(3)).unwrap().used().unwrap(), 0);
    ledger.reserve(&reserve(3, "fits", 25)).unwrap();
    assert_eq!(ledger.account(&key(1)).unwrap().used().unwrap(), 60);
    assert_eq!(ledger.account(&key(2)).unwrap().used().unwrap(), 25);
    assert_eq!(ledger.account(&key(3)).unwrap().used().unwrap(), 25);
}

#[test]
fn sibling_reservations_race_against_the_same_parent_total() {
    let (dir, mut first) = ready();
    first.register_child(&child(2, 1, 9)).unwrap();
    first.register_child(&child(3, 1, 10)).unwrap();
    let path = dir.path().canonicalize().unwrap().join("ledger.db");
    let mut second = Ledger::open_existing(&path).unwrap();
    let barrier = &Barrier::new(2);
    let (a, b) = std::thread::scope(|scope| {
        let a = scope.spawn(move || {
            barrier.wait();
            first.reserve(&reserve(2, "first", 35))
        });
        let b = scope.spawn(move || {
            barrier.wait();
            second.reserve(&reserve(3, "second", 35))
        });
        (a.join().unwrap(), b.join().unwrap())
    });
    let denied = Error::CeilingExceeded {
        grant_id: key(1).grant_id.as_str().into(),
    };
    match (a, b) {
        (Ok(_), Err(err)) | (Err(err), Ok(_)) => assert_eq!(err, denied),
        other => panic!("expected one reservation and one denial, got {other:?}"),
    }
    let ledger = Ledger::open_existing(&path).unwrap();
    assert_eq!(ledger.account(&key(1)).unwrap().outstanding, 35);
}

#[test]
fn upgrades_v1_fixture_with_existing_lineage_and_outstanding_reservation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap().join("ledger.db");
    assert!(Ledger::open_existing(&path).is_err());
    assert!(!path.exists());

    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(include_str!("../migrations/0001_shared_ledger.sql"))
        .unwrap();
    conn.execute_batch(
        "PRAGMA user_version = 1;
         INSERT INTO epochs VALUES ('issuer', 'namespace', 1);
         INSERT INTO grants VALUES ('issuer', 'namespace', printf('%064d', 0),
                                    NULL, NULL, NULL, 100, 1, 100, 0, 1);
         INSERT INTO counters VALUES ('issuer', 'namespace', printf('%064d', 0), 11, 7);
         INSERT INTO grants VALUES ('issuer', 'namespace', printf('%064d', 1),
                                    'issuer', 'namespace', printf('%064d', 0),
                                    70, 1, 90, 0, 2);
         INSERT INTO counters VALUES ('issuer', 'namespace', printf('%064d', 1), 0, 7);
         INSERT INTO reservations VALUES ('old', 'issuer', 'namespace', printf('%064d', 1),
                                          7, 'reserved', NULL, 3, NULL);",
    )
    .unwrap();
    drop(conn);

    let mut ledger = Ledger::open_existing(&path).unwrap();
    let root = key(0);
    let mut old = key(1);
    old.grant_id = GrantId::parse(&format!("{:064}", 1)).unwrap();
    ledger
        .check_grant(&old, Some(&root.grant_id), 1, NOW)
        .unwrap();
    assert_eq!(ledger.account(&root).unwrap().used().unwrap(), 18);
    assert_eq!(ledger.recover_ambiguous(NOW).unwrap(), 1);
    assert_eq!(ledger.account(&root).unwrap().charged, 18);
    assert_eq!(ledger.account(&old).unwrap().charged, 7);
    let mut reg = child(2, 1, 9);
    reg.child.parent = Some(old);
    reg.signed_parent_grant_id = Some(root.grant_id);
    ledger.register_child(&reg).unwrap();
    drop(ledger);

    let conn = Connection::open(path).unwrap();
    let version: i32 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, MIGRATION_VERSION);
}
