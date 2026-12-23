// SPDX-License-Identifier: AGPL-3.0-or-later
//! Crashes, lost answers, damaged journals and competing writers.

mod common;

use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use common::*;
use mjolnir_blob_catalog::local::{Fault, LocalStore, Operation as Call};
use mjolnir_blob_catalog::*;
use mjolnir_blob_publication::*;

const STEPS: [Step; 5] = [
    Step::Reserved,
    Step::EnvelopeWritten,
    Step::MarkerStaged,
    Step::MarkerWritten,
    Step::Applied,
];

fn commits(world: &World) -> usize {
    world
        .store
        .list(&commit_prefix(ns()), None, 1000)
        .unwrap()
        .len()
}

/// Authority, uploads 1 and 2, release A, and A's head.
fn with_head() -> (World, Catalog, Signed<Release>, Signed<Head>) {
    let (world, catalog) = World::published();
    for byte in [1, 2] {
        upload(&catalog, "image", byte, NOW).unwrap();
    }
    let a = release("image", 1, &[1]);
    let head = first_head(&a);
    catalog.commit(a.envelope()).unwrap();
    catalog.commit(head.envelope()).unwrap();
    (world, catalog, a, head)
}

// --- process death -----------------------------------------------------------------

/// Not a test by itself: `killed_at_every_step` runs it in a child process.
#[test]
fn kill_child() {
    let Ok(dir) = std::env::var("CATALOG_KILL_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let kill_at: usize = std::env::var("CATALOG_KILL_STEP").unwrap().parse().unwrap();
    let store = Arc::new(LocalStore::open(dir.join("bucket")).unwrap());
    let catalog = Catalog::open(Config {
        on_step: Some(Arc::new(move |step| {
            if step == STEPS[kill_at] {
                std::process::abort();
            }
        })),
        ..config(&dir.join("state"), store, || NOW)
    })
    .unwrap();
    catalog.reconcile().unwrap();
    let envelope = std::fs::read(dir.join("envelope")).unwrap();
    let _ = catalog.commit(&envelope);
    unreachable!("the commit passes every step");
}

#[test]
fn killed_at_every_step() {
    for (kill_at, step) in STEPS.iter().enumerate() {
        for kind in ["authority", "release", "head", "withdrawal"] {
            let (world, catalog, a, head) = with_head();
            let b = release("image", 2, &[2]);
            let envelope = match kind {
                "authority" => {
                    let delegates = vec![delegate(NOW + 200 * DAY)];
                    let next = Authority::following(&authority(), NOW, NOW + 390 * DAY, delegates);
                    sign(&next.unwrap(), &owner()).envelope().to_vec()
                }
                "release" => b.envelope().to_vec(),
                "head" => next_head(&head, &a, NOW).envelope().to_vec(),
                _ => withdrawal(&a, NOW).envelope().to_vec(),
            };
            let before = view(&catalog, &["image"], &[&a, &b]);
            drop(catalog);
            std::fs::write(world.dir.path().join("envelope"), &envelope).unwrap();
            let child = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "kill_child", "--nocapture"])
                .env("CATALOG_KILL_DIR", world.dir.path())
                .env("CATALOG_KILL_STEP", kill_at.to_string())
                .output()
                .unwrap();
            let log = String::from_utf8_lossy(&child.stderr);
            assert!(
                !child.status.success() && !log.contains("panicked"),
                "{log}"
            );

            let what = format!("{kind} killed at {step:?}");
            let decided = kill_at >= 3;
            assert_eq!(commits(&world), 3 + usize::from(decided), "{what}");

            let catalog = world.open();
            assert!(matches!(
                catalog.resolve(&name("image")),
                Err(ReadError::Unavailable(Error::Unready(Unready::Starting)))
            ));
            let result = catalog.reconcile().unwrap();
            // A staged marker is still valid, so recovery sends it.
            let expect = match kill_at {
                0 | 1 => Some(false),
                2 | 3 => Some(true),
                _ => None,
            };
            let got = result
                .reservation
                .map(|r| matches!(r, Reservation::Committed(_)));
            assert_eq!(got, expect, "{what}");
            let after = view(&catalog, &["image"], &[&a, &b]);
            assert_eq!(after == before, kill_at < 2, "{what}");
            if kind == "release" {
                assert_eq!(catalog.pinned(&name("image"), b.id()).is_ok(), kill_at >= 2);
                assert_eq!(catalog.live_root(root(2)).unwrap().is_some(), kill_at >= 2);
            }

            let retry = catalog.commit(&envelope).unwrap();
            let outcome = if kill_at < 2 {
                Outcome::New
            } else {
                Outcome::Unchanged
            };
            assert_eq!(retry.outcome, outcome, "{what}");
            assert_eq!(commits(&world), 4, "{what}");
            let settled = view(&catalog, &["image"], &[&a, &b]);
            assert_ne!(settled, before, "{what}");
            drop(catalog);
            let rebuilt = world.rebuilt("rebuilt");
            rebuilt.reconcile().unwrap();
            assert_eq!(view(&rebuilt, &["image"], &[&a, &b]), settled, "{what}");
        }
    }
}

// --- store faults --------------------------------------------------------------------

#[test]
fn an_outage_before_the_marker_publishes_nothing() {
    for (call, key) in [
        (Call::Create, "envelopes"),
        (Call::Read, "envelopes"),
        (Call::Create, "commits"),
    ] {
        let (world, catalog, a, head) = with_head();
        let next = next_head(&head, &a, NOW);
        world.store.inject(call, key, Fault::Refuse);
        let result = catalog.commit(next.envelope());
        assert_eq!(world.store.unused_faults(), 0);
        assert!(matches!(result, Err(Error::StoreUnavailable)), "{result:?}");
        // Proof of no effect: the catalog stays ready.
        assert_eq!(catalog.unready(), None);
        assert_eq!(catalog.resolve(&name("image")).unwrap().head, head);
        catalog.commit(next.envelope()).unwrap();
        assert_eq!(commits(&world), 4);
    }
}

#[test]
fn a_lost_marker_answer_blocks_mutations_until_reconciled() {
    for fault in [Fault::LoseRequest, Fault::LoseResponse] {
        let (world, catalog, a, head) = with_head();
        let next = next_head(&head, &a, NOW);
        world.store.inject(Call::Create, "commits", fault);
        // The confirming read fails too.
        world
            .store
            .inject(Call::Read, "commits", Fault::LoseRequest);
        let result = catalog.commit(next.envelope());
        assert!(matches!(result, Err(Error::OutcomeUnknown)), "{result:?}");
        assert_eq!(catalog.unready(), Some(Unready::Uncertain));

        // Readers keep the last confirmed head. Nothing else may start.
        assert_eq!(catalog.resolve(&name("image")).unwrap().head, head);
        assert!(matches!(
            upload(&catalog, "image", 3, NOW),
            Err(Error::Unready(Unready::Uncertain))
        ));
        world.store.set_offline(true);
        assert!(matches!(
            catalog.commit(release("image", 2, &[2]).envelope()),
            Err(Error::StoreUnavailable)
        ));
        assert_eq!(catalog.unready(), Some(Unready::Uncertain));
        world.store.set_offline(false);

        // The client's retry settles it. Either way there is one marker.
        assert_eq!(
            catalog.commit(next.envelope()).unwrap().outcome,
            Outcome::Unchanged
        );
        assert_eq!(catalog.resolve(&name("image")).unwrap().head, next);
        assert_eq!(commits(&world), 4);
    }
}

#[test]
fn a_read_that_confirms_beats_a_lost_answer() {
    let (world, catalog, a, head) = with_head();
    let next = next_head(&head, &a, NOW);
    world
        .store
        .inject(Call::Create, "commits", Fault::LoseResponse);
    assert_eq!(
        catalog.commit(next.envelope()).unwrap().outcome,
        Outcome::New
    );
}

#[test]
fn a_delayed_marker_cannot_land_after_absence_was_confirmed() {
    let (world, catalog, a, head) = with_head();
    let next = next_head(&head, &a, NOW);
    world.store.inject(Call::Create, "commits", Fault::Delay);
    assert!(matches!(
        catalog.commit(next.envelope()),
        Err(Error::OutcomeUnknown)
    ));
    assert_eq!(commits(&world), 3);

    // The delegate entry that signed it expires.
    world.set(NOW + 300 * DAY);
    let result = catalog.reconcile().unwrap();
    assert_eq!(result.reservation, Some(Reservation::Aborted(next.id())));
    assert_eq!(world.store.land_delayed(), [Err(StoreError::Fenced)]);
    assert_eq!(commits(&world), 3);

    // The sequence is free again for someone who may use it.
    let now = NOW + 300 * DAY;
    let c = sign(&release_record("image", 9, &[3], now + DAY), &owner());
    let upload_intent = UploadIntent {
        expires: now + 300,
        ..intent("image", 3, 3, now).record().clone()
    };
    let upload_intent = sign(&upload_intent, &owner());
    let admission = catalog.admit(&upload_intent).unwrap();
    catalog
        .record_receipt(
            &upload_intent,
            &evidence(&upload_intent, 3, now),
            &admission,
        )
        .unwrap();
    catalog.commit(c.envelope()).unwrap();
    let replacement = Head::following(&head, &c, now, now + DAY).unwrap();
    let replacement = sign(&replacement, &owner());
    catalog.commit(replacement.envelope()).unwrap();
    assert_eq!(catalog.resolve(&name("image")).unwrap().head, replacement);
}

#[test]
fn a_delayed_marker_that_lands_first_is_adopted() {
    let (world, catalog, a, head) = with_head();
    let next = next_head(&head, &a, NOW);
    world.store.inject(Call::Create, "commits", Fault::Delay);
    assert!(catalog.commit(next.envelope()).is_err());
    assert_eq!(world.store.land_delayed(), [Ok(Created::New)]);
    // It is a decision now, even though its signer has expired since.
    world.set(NOW + 301 * DAY);
    let result = catalog.reconcile().unwrap();
    assert_eq!(result.reservation, Some(Reservation::Committed(next.id())));
    assert_eq!(
        catalog.commit(next.envelope()).unwrap().outcome,
        Outcome::Unchanged
    );
}

#[test]
fn a_foreign_marker_in_our_place_is_imported_before_anything_is_served() {
    // Only a store that breaks the fencing rule allows this. Fail closed anyway.
    let (world, catalog, a, head) = with_head();
    drop(catalog);
    let gone = withdrawal(&a, NOW);
    let digest = |bytes: &[u8]| BlobRoot::from_bytes(*blake3::hash(bytes).as_bytes());
    let tip = std::fs::read(world.store.path(&commit_key(ns(), 3)).unwrap()).unwrap();
    let foreign = Marker {
        ns: ns(),
        index: 4,
        prev: Some(digest(&tip)),
        envelope: digest(gone.envelope()),
        record: gone.id(),
        authority: authority().id(),
        accepted: NOW,
    };
    let place = world.store.path(&commit_key(ns(), 4)).unwrap();
    let envelope = world
        .store
        .path(&envelope_key(ns(), foreign.envelope))
        .unwrap();
    std::fs::write(envelope, gone.envelope()).unwrap();
    let catalog = world.observed(Arc::new(move |step| {
        if step == Step::MarkerStaged {
            std::fs::write(&place, foreign.encode()).unwrap();
        }
    }));

    let next = next_head(&head, &a, NOW);
    let result = catalog.commit(next.envelope());
    assert!(matches!(result, Err(Error::OutcomeUnknown)), "{result:?}");
    assert_eq!(catalog.unready(), Some(Unready::Stale));
    assert!(matches!(
        catalog.resolve(&name("image")),
        Err(ReadError::Unavailable(_))
    ));
    let result = catalog.reconcile().unwrap();
    assert_eq!(result.reservation, Some(Reservation::Aborted(next.id())));
    assert!(matches!(
        catalog.resolve(&name("image")),
        Err(ReadError::Withdrawn)
    ));
    refused(catalog.commit(next.envelope()), Refusal::Withdrawn);
}

// --- authority ends in the middle of a commit --------------------------------------------

#[test]
fn a_signer_that_expires_before_the_marker_never_commits() {
    let world = World::new();
    let clock: Arc<OnceLock<Arc<AtomicU64>>> = Arc::default();
    let seen = clock.clone();
    let catalog = world.observed(Arc::new(move |step| {
        if let (Step::EnvelopeWritten, Some(clock)) = (step, seen.get()) {
            clock.store(NOW + 300 * DAY, Ordering::SeqCst);
        }
    }));
    catalog.commit(authority().envelope()).unwrap();
    upload(&catalog, "image", 1, NOW).unwrap();
    clock.set(world.clock.clone()).unwrap();
    let a = sign(&release_record("image", 1, &[1], NOW + 390 * DAY), &ci());
    refused(catalog.commit(a.envelope()), VerifyError::DelegateExpired);

    // The envelope is on the store, and stays inert.
    let digest = BlobRoot::from_bytes(*blake3::hash(a.envelope()).as_bytes());
    assert!(world
        .store
        .read(&envelope_key(ns(), digest), 1 << 20)
        .unwrap()
        .is_some());
    assert_eq!(catalog.unready(), None);
    assert!(!catalog.root_reference(root(1)).unwrap().in_progress);
    let rebuilt_view = {
        drop(catalog);
        let rebuilt = world.rebuilt("rebuilt");
        assert_eq!(rebuilt.reconcile().unwrap().commits, 1);
        rebuilt.pinned(&name("image"), a.id()).unwrap_err()
    };
    assert!(matches!(rebuilt_view, ReadError::NotFound));
}

#[test]
fn a_revoked_signers_staged_record_dies_with_the_crash() {
    // The process stops after the envelope. Later, on a new host, the owner
    // removes CI. Neither host may then publish what CI staged.
    let (world, catalog, a, head) = with_head();
    let next = next_head(&head, &a, NOW);
    world
        .store
        .inject(Call::Create, "commits", Fault::LoseRequest);
    assert!(matches!(
        catalog.commit(next.envelope()),
        Err(Error::OutcomeUnknown)
    ));
    drop(catalog);

    let other = world.rebuilt("other");
    other.reconcile().unwrap();
    let second = authority_without_ci(&authority(), NOW);
    other.commit(second.envelope()).unwrap();
    drop(other);

    let old = world.open();
    let result = old.reconcile().unwrap();
    assert_eq!(result.imported, 1);
    assert_eq!(result.reservation, Some(Reservation::Aborted(next.id())));
    refused(old.commit(next.envelope()), VerifyError::NotDelegated);
    assert_eq!(commits(&world), 4);
}

#[test]
fn readers_see_the_old_state_until_the_commit_applies() {
    let world = World::new();
    let slot: Arc<OnceLock<Arc<Catalog>>> = Arc::default();
    let expect: Arc<OnceLock<Signed<Head>>> = Arc::default();
    let checked = Arc::new(AtomicU64::new(0));
    let (seen, old, count) = (slot.clone(), expect.clone(), checked.clone());
    let catalog = world.observed(Arc::new(move |step| {
        let (Some(catalog), Some(old)) = (seen.get(), old.get()) else {
            return;
        };
        let now = catalog.resolve(&name("image")).unwrap().head;
        assert_eq!(now == *old, step != Step::Applied, "{step:?}");
        count.fetch_add(1, Ordering::SeqCst);
    }));
    let catalog = Arc::new(catalog);
    catalog.commit(authority().envelope()).unwrap();
    upload(&catalog, "image", 1, NOW).unwrap();
    let a = release("image", 1, &[1]);
    let head = first_head(&a);
    catalog.commit(a.envelope()).unwrap();
    catalog.commit(head.envelope()).unwrap();
    expect.set(head.clone()).unwrap();
    slot.set(catalog.clone()).ok().unwrap();
    catalog
        .commit(next_head(&head, &a, NOW).envelope())
        .unwrap();
    assert_eq!(checked.load(Ordering::SeqCst), 5);
}

// --- rebuild and old state -------------------------------------------------------------------

/// Copy a closed state directory.
fn copy_state(world: &World, to: &str) {
    let to = world.dir.path().join(to);
    std::fs::create_dir(&to).unwrap();
    for entry in std::fs::read_dir(world.state()).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
    }
}

#[test]
fn an_old_database_catches_up_before_it_serves() {
    let (world, catalog, a, head) = with_head();
    drop(catalog);
    copy_state(&world, "backup");
    let catalog = world.ready();
    let b = release("image", 2, &[2]);
    catalog.commit(b.envelope()).unwrap();
    let second = next_head(&head, &b, NOW);
    catalog.commit(second.envelope()).unwrap();
    catalog.commit(withdrawal(&a, NOW).envelope()).unwrap();
    let truth = view(&catalog, &["image"], &[&a, &b]);
    drop(catalog);

    let later = NOW + 60;
    world.set(later);
    let state = world.dir.path().join("backup");
    let restored = Catalog::open(world.config(&state)).unwrap();
    assert!(matches!(
        restored.pinned(&name("image"), a.id()),
        Err(ReadError::Unavailable(_))
    ));
    world.store.set_offline(true);
    assert!(matches!(restored.reconcile(), Err(Error::StoreUnavailable)));
    assert!(restored.resolve(&name("image")).is_err());
    world.store.set_offline(false);
    // An outage half-way keeps it closed.
    world.store.inject(
        Call::Read,
        "commits/00000000000000000005",
        Fault::LoseRequest,
    );
    assert!(matches!(restored.reconcile(), Err(Error::StoreUnavailable)));
    assert!(restored.resolve(&name("image")).is_err());

    assert_eq!(restored.reconcile().unwrap().commits, 6);
    assert_eq!(view(&restored, &["image"], &[&a, &b]), truth);
    // Receipts issued after the backup may be missing.
    let hold = restored.root_reference(root(1)).unwrap().recovery_hold;
    assert_eq!(hold, later + DAY);
}

#[test]
fn an_empty_state_rebuilds_everything_but_receipts() {
    let (world, catalog) = World::published();
    let mut releases: Vec<Signed<Release>> = Vec::new();
    let mut head: Option<Signed<Head>> = None;
    for n in 0..6u8 {
        let now = NOW + u64::from(n) * 5 * DAY;
        world.set(now);
        upload(&catalog, "image", n, now).unwrap();
        let next = sign(
            &release_record("image", u64::from(n), &[n], now + 60),
            &ci(),
        );
        catalog.commit(next.envelope()).unwrap();
        let next_one = match &head {
            None => first_head(&next),
            Some(head) => next_head(head, &next, now),
        };
        catalog.commit(next_one.envelope()).unwrap();
        head = Some(next_one);
        releases.push(next);
    }
    catalog
        .commit(withdrawal(&releases[4], NOW + 25 * DAY).envelope())
        .unwrap();
    // Its signer is removed at the end. History stays valid at its own times.
    let last = authority_without_ci(&authority(), NOW + 25 * DAY);
    catalog.commit(last.envelope()).unwrap();
    let all: Vec<_> = releases.iter().collect();
    let truth = view(&catalog, &["image", "tools"], &all);
    let ends: Vec<_> = (0..6u8)
        .map(|n| {
            catalog
                .root_reference(root(n))
                .unwrap()
                .until
                .min(Some(NOW + 25 * DAY))
        })
        .collect();
    drop(catalog);

    let later = NOW + 25 * DAY + 5;
    world.set(later);
    let rebuilt = world.rebuilt("rebuilt");
    let result = rebuilt.reconcile().unwrap();
    assert_eq!((result.commits, result.imported), (15, 15));
    assert_eq!(view(&rebuilt, &["image", "tools"], &all), truth);
    let same: Vec<_> = (0..6u8)
        .map(|n| {
            rebuilt
                .root_reference(root(n))
                .unwrap()
                .until
                .min(Some(NOW + 25 * DAY))
        })
        .collect();
    assert_eq!(same, ends);
    assert_eq!(
        rebuilt
            .receipt(intent("image", 5, 5, NOW + 25 * DAY).id())
            .unwrap(),
        None
    );
    assert!(rebuilt.root_reference(root(0)).unwrap().recovery_hold >= later + DAY);
}

#[test]
fn a_narrower_policy_does_not_reject_history() {
    let (world, catalog, a, head) = with_head();
    drop(catalog);
    let narrow = Policy {
        max_retention: DAY,
        max_head_lifetime: DAY,
        ..Policy::default()
    };
    let state = world.dir.path().join("narrow");
    std::fs::create_dir(&state).unwrap();
    let config = Config {
        policy: narrow,
        ..world.config(&state)
    };
    let catalog = Catalog::open(config).unwrap();
    assert_eq!(catalog.reconcile().unwrap().commits, 3);
    refused(
        catalog.commit(next_head(&head, &a, NOW).envelope()),
        VerifyError::LifetimeTooLong,
    );
    drop(catalog);
    let config = Config {
        history_policy: narrow,
        ..world.config(&state)
    };
    assert!(matches!(Catalog::open(config), Err(Error::Config(_))));
}

// --- damaged journals ----------------------------------------------------------------------------

#[track_caller]
fn quarantined(catalog: &Catalog, expected: Quarantine) {
    match catalog.reconcile() {
        Err(Error::Unready(Unready::Quarantined(found))) => assert_eq!(found, expected),
        other => panic!("expected {expected:?}, got {other:?}"),
    }
    assert!(matches!(
        catalog.resolve(&name("image")),
        Err(ReadError::Unavailable(_))
    ));
    assert!(catalog.commit(authority().envelope()).is_err());
}

#[test]
fn damaged_journals_are_quarantined() {
    type Damage = fn(&World) -> Quarantine;
    fn edit(world: &World, n: u64, change: impl Fn(&mut Marker)) {
        let path = world.store.path(&commit_key(ns(), n)).unwrap();
        let mut marker = Marker::decode(&std::fs::read(&path).unwrap()).unwrap();
        change(&mut marker);
        std::fs::write(path, marker.encode()).unwrap();
    }
    fn envelope_of(world: &World, n: u64) -> std::path::PathBuf {
        let path = world.store.path(&commit_key(ns(), n)).unwrap();
        let marker = Marker::decode(&std::fs::read(path).unwrap()).unwrap();
        world
            .store
            .path(&envelope_key(ns(), marker.envelope))
            .unwrap()
    }
    let cases: [(&str, Damage); 12] = [
        ("gap", |w| {
            std::fs::remove_file(w.store.path(&commit_key(ns(), 2)).unwrap()).unwrap();
            Quarantine::Gap(2)
        }),
        ("foreign key", |w| {
            let first = w.store.path(&commit_key(ns(), 1)).unwrap();
            std::fs::write(first.with_file_name("zzz"), b"x").unwrap();
            Quarantine::ForeignKey
        }),
        ("junk marker", |w| {
            std::fs::write(w.store.path(&commit_key(ns(), 2)).unwrap(), b"junk").unwrap();
            Quarantine::BadMarker(2)
        }),
        ("oversized marker", |w| {
            std::fs::write(w.store.path(&commit_key(ns(), 2)).unwrap(), [0; 600]).unwrap();
            Quarantine::ConflictingContent
        }),
        ("broken link", |w| {
            edit(w, 2, |m| m.prev = Some(root(9)));
            Quarantine::BadMarker(2)
        }),
        ("wrong authority", |w| {
            edit(w, 3, |m| m.authority = RecordId::from_bytes([9; 32]));
            Quarantine::BadMarker(3)
        }),
        ("time runs backward", |w| {
            edit(w, 3, |m| m.accepted = NOW - 1);
            Quarantine::BadMarker(3)
        }),
        ("wrong record", |w| {
            edit(w, 3, |m| m.record = RecordId::from_bytes([9; 32]));
            Quarantine::BadEnvelope(3)
        }),
        ("no envelope", |w| {
            std::fs::remove_file(envelope_of(w, 3)).unwrap();
            Quarantine::MissingEnvelope(3)
        }),
        ("changed envelope", |w| {
            std::fs::write(envelope_of(w, 3), b"junk").unwrap();
            Quarantine::BadEnvelope(3)
        }),
        ("signer had no right", |w| {
            // A head by a stranger, committed as if it were fine.
            let a = release("image", 1, &[1]);
            let bad = sign(first_head(&a).record(), &key(9));
            let digest = BlobRoot::from_bytes(*blake3::hash(bad.envelope()).as_bytes());
            let path = w.store.path(&envelope_key(ns(), digest)).unwrap();
            std::fs::write(path, bad.envelope()).unwrap();
            edit(w, 3, |m| m.envelope = digest);
            Quarantine::InvalidHistory {
                index: 3,
                refusal: VerifyError::NotDelegated.into(),
            }
        }),
        ("signer was already expired", |w| {
            edit(w, 3, |m| m.accepted = NOW + 300 * DAY);
            w.set(NOW + 300 * DAY);
            Quarantine::InvalidHistory {
                index: 3,
                refusal: VerifyError::DelegateExpired.into(),
            }
        }),
    ];
    for (what, damage) in cases {
        eprintln!("{what}");
        let (world, catalog, ..) = with_head();
        drop(catalog);
        let expected = damage(&world);
        quarantined(&world.rebuilt("rebuilt"), expected);
    }
}

#[test]
fn the_local_checkpoint_detects_rollback_and_replacement() {
    let (world, catalog, ..) = with_head();
    drop(catalog);
    let third = world.store.path(&commit_key(ns(), 3)).unwrap();
    let original = std::fs::read(&third).unwrap();
    std::fs::remove_file(&third).unwrap();
    let catalog = world.open();
    quarantined(&catalog, Quarantine::Rollback { local: 3, found: 2 });

    let mut marker = Marker::decode(&original).unwrap();
    marker.accepted += 1;
    std::fs::write(&third, marker.encode()).unwrap();
    quarantined(&catalog, Quarantine::Diverged(3));

    // After an operator repairs the bucket, the same process can go on.
    std::fs::write(&third, original).unwrap();
    catalog.reconcile().unwrap();
    assert!(catalog.resolve(&name("image")).is_ok());
}

// --- writers and clocks ----------------------------------------------------------------------------

#[test]
fn one_state_directory_has_one_writer() {
    let (world, catalog) = World::published();
    let again = Catalog::open(world.config(&world.state()));
    assert!(matches!(again, Err(Error::Locked)));
    drop(catalog);
    world.ready();

    let other = Config {
        namespace: public(&ci()).namespace(),
        ..world.config(&world.state())
    };
    assert!(matches!(Catalog::open(other), Err(Error::WrongNamespace)));
}

#[test]
fn a_second_host_fences_the_first() {
    let (world, first, a, head) = with_head();
    let second = world.rebuilt("second");
    second.reconcile().unwrap();

    let next = next_head(&head, &a, NOW);
    let result = first.commit(next.envelope());
    assert!(
        matches!(result, Err(Error::Unready(Unready::Fenced))),
        "{result:?}"
    );
    // It may have missed a withdrawal, so it stops reading too, for good.
    assert!(first.resolve(&name("image")).is_err());
    assert!(matches!(
        first.reconcile(),
        Err(Error::Unready(Unready::Fenced))
    ));
    assert_eq!(
        second.commit(next.envelope()).unwrap().outcome,
        Outcome::New
    );
}

#[test]
fn an_uncertain_writer_does_not_take_the_journal_back() {
    let (world, first, a, head) = with_head();
    let next = next_head(&head, &a, NOW);
    world.store.inject(Call::Create, "commits", Fault::Delay);
    assert!(first.commit(next.envelope()).is_err());
    let second = world.rebuilt("second");
    second.reconcile().unwrap();

    assert!(matches!(
        first.reconcile(),
        Err(Error::Unready(Unready::Fenced))
    ));
    assert_eq!(world.store.land_delayed(), [Err(StoreError::Fenced)]);
    second.commit(withdrawal(&a, NOW).envelope()).unwrap();
}

#[test]
fn a_clock_far_behind_history_keeps_the_catalog_closed() {
    let (world, catalog, ..) = with_head();
    drop(catalog);
    world.set(1000);
    for catalog in [world.open(), world.rebuilt("rebuilt")] {
        assert!(matches!(catalog.reconcile(), Err(Error::ClockBehind)));
        assert!(catalog.resolve(&name("image")).is_err());
        world.set(NOW - 60);
        catalog.reconcile().unwrap();
        assert!(catalog.resolve(&name("image")).is_ok());
        world.set(1000);
    }
}
