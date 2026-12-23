// SPDX-License-Identifier: AGPL-3.0-or-later
//! What may commit, and what readers then see. No faults.

mod common;

use common::*;
use mjolnir_blob_catalog::*;
use mjolnir_blob_publication::*;

#[test]
fn publish_resolve_and_pin() {
    let (_world, catalog) = World::published();
    let image = name("image");
    assert!(matches!(catalog.resolve(&image), Err(ReadError::NotFound)));
    let a = release("image", 1, &[1, 2]);
    refused(catalog.commit(a.envelope()), Refusal::NoReceipt);
    upload(&catalog, "image", 1, NOW).unwrap();
    refused(catalog.commit(a.envelope()), Refusal::NoReceipt);
    assert_eq!(catalog.live_root(root(1)).unwrap(), None);
    upload(&catalog, "image", 2, NOW).unwrap();
    assert_eq!(catalog.commit(a.envelope()).unwrap().outcome, Outcome::New);

    let head = first_head(&a);
    catalog.commit(head.envelope()).unwrap();
    let snapshot = catalog.resolve(&image).unwrap();
    assert_eq!(snapshot.release, a);

    // The body is what D14 fixes: 0x83 and three byte strings.
    let mut body = vec![0x83];
    for envelope in [authority().envelope(), head.envelope(), a.envelope()] {
        body.push(0x59);
        body.extend((envelope.len() as u16).to_be_bytes());
        body.extend(envelope);
    }
    assert_eq!(snapshot.to_body(), body);

    let pinned = catalog.pinned(&image, a.id()).unwrap();
    assert_eq!(pinned.by_root(root(1)).unwrap().length, LENGTH);
    assert_eq!(pinned.by_root(root(9)), None);
    let file = FileName::new("file-2.bin").unwrap();
    assert_eq!(pinned.by_filename(&file).unwrap().root, root(2));
    assert!(matches!(
        catalog.pinned(&name("tools"), a.id()),
        Err(ReadError::NotFound)
    ));
}

#[test]
fn receipts_bind_every_field() {
    let (_world, catalog) = World::published();
    let intent = intent("image", 1, 1, NOW);
    let good = evidence(&intent, 1, NOW);
    let admission = catalog.admit(&intent).unwrap();
    refused(catalog.admit(&intent).map(|_| ()), Refusal::IntentUsed);

    let other_ns = public(&ci()).namespace();
    let bad = [
        ReceiptEvidence {
            issuer: public(&owner()),
            ..good.clone()
        },
        ReceiptEvidence {
            namespace: other_ns,
            ..good.clone()
        },
        ReceiptEvidence {
            name: name("tools"),
            ..good.clone()
        },
        ReceiptEvidence {
            root: root(2),
            ..good.clone()
        },
        ReceiptEvidence {
            length: LENGTH - 1,
            ..good.clone()
        },
        ReceiptEvidence {
            proof: ProofReady::confirmed(root(2), LENGTH),
            ..good.clone()
        },
        ReceiptEvidence {
            proof: ProofReady::confirmed(root(1), 0),
            ..good.clone()
        },
    ];
    for bad in bad {
        refused(
            catalog.record_receipt(&intent, &bad, &admission),
            Refusal::EvidenceMismatch,
        );
    }
    for expires in [0, NOW, NOW + DAY + 1] {
        let bad = ReceiptEvidence {
            expires,
            ..good.clone()
        };
        refused(
            catalog.record_receipt(&intent, &bad, &admission),
            Refusal::ReceiptLifetime,
        );
    }
    assert_eq!(catalog.receipt(intent.id()).unwrap(), None);

    let receipt = catalog.record_receipt(&intent, &good, &admission).unwrap();
    assert_eq!(
        catalog.record_receipt(&intent, &good, &admission).unwrap(),
        receipt
    );
    let replaced = ReceiptEvidence {
        sha256: sha(7),
        ..good
    };
    refused(
        catalog.record_receipt(&intent, &replaced, &admission),
        Refusal::IntentUsed,
    );
    assert_eq!(catalog.receipt(intent.id()).unwrap(), Some(receipt.clone()));
    drop(admission);
    refused(catalog.admit(&intent).map(|_| ()), Refusal::IntentUsed);
    assert!(!format!("{receipt:?}").contains(&intent.id().to_string()));
}

#[test]
fn receipts_are_checked_against_the_release() {
    let (world, catalog) = World::published();
    upload(&catalog, "image", 1, NOW).unwrap();

    // Another name under the same owner earns nothing.
    refused(
        catalog.commit(release("tools", 1, &[1]).envelope()),
        Refusal::NoReceipt,
    );

    let mut record = release_record("image", 1, &[1], NOW + DAY);
    record.artifacts[0].sha256 = sha(9);
    refused(
        catalog.commit(sign(&record, &ci()).envelope()),
        Refusal::EvidenceMismatch,
    );
    record.artifacts[0] = Artifact {
        length: LENGTH + 1,
        ..artifact(1)
    };
    refused(
        catalog.commit(sign(&record, &ci()).envelope()),
        Refusal::EvidenceMismatch,
    );

    // The receipt ends at exactly its expiry.
    let a = release("image", 1, &[1]);
    world.set(NOW + DAY);
    refused(catalog.commit(a.envelope()), Refusal::NoReceipt);
    world.set(NOW + DAY - 1);
    // Time never runs backward inside a catalog.
    refused(catalog.commit(a.envelope()), Refusal::NoReceipt);
}

#[test]
fn a_live_release_is_evidence_for_its_own_name_only() {
    let (world, catalog) = World::published();
    upload(&catalog, "image", 1, NOW).unwrap();
    let a = release("image", 1, &[1]);
    catalog.commit(a.envelope()).unwrap();
    world.set(NOW + 2 * DAY);
    catalog
        .commit(release("image", 2, &[1]).envelope())
        .unwrap();
    refused(
        catalog.commit(release("tools", 2, &[1]).envelope()),
        Refusal::NoReceipt,
    );
    // Both releases end, so the evidence does too.
    world.set(NOW + 60 * DAY);
    let late = sign(&release_record("image", 3, &[1], NOW + 90 * DAY), &ci());
    refused(catalog.commit(late.envelope()), Refusal::NoReceipt);
}

#[test]
fn a_removed_signer_earns_nothing_new() {
    let (_world, catalog) = World::published();
    upload(&catalog, "image", 1, NOW).unwrap();
    let a = release("image", 1, &[1]);
    catalog.commit(a.envelope()).unwrap();
    let head = first_head(&a);
    catalog.commit(head.envelope()).unwrap();
    let late = intent("image", 2, 2, NOW);
    let admission = catalog.admit(&late).unwrap();

    let second = authority_without_ci(&authority(), NOW);
    catalog.commit(second.envelope()).unwrap();
    refused(
        catalog.record_receipt(&late, &evidence(&late, 2, NOW), &admission),
        VerifyError::NotDelegated,
    );
    refused(
        catalog.admit(&intent("image", 3, 3, NOW)).map(|_| ()),
        VerifyError::NotDelegated,
    );
    refused(
        catalog.commit(release("image", 2, &[1]).envelope()),
        VerifyError::NotDelegated,
    );
    refused(
        catalog.commit(next_head(&head, &a, NOW).envelope()),
        VerifyError::NotDelegated,
    );
    // Its head is no longer current, but the release stays addressable.
    let image = name("image");
    assert!(matches!(
        catalog.resolve(&image),
        Err(ReadError::NotCurrent(VerifyError::NotDelegated))
    ));
    assert!(catalog.pinned(&image, a.id()).is_ok());
    // A replay of committed bytes succeeds and restores no right.
    for envelope in [a.envelope(), head.envelope()] {
        assert_eq!(
            catalog.commit(envelope).unwrap().outcome,
            Outcome::Unchanged
        );
    }
    assert!(matches!(
        catalog.resolve(&image),
        Err(ReadError::NotCurrent(_))
    ));

    let record = Head::following(&head, &a, NOW, NOW + DAY).unwrap();
    catalog.commit(sign(&record, &owner()).envelope()).unwrap();
    assert_eq!(catalog.resolve(&image).unwrap().release, a);
}

#[test]
fn one_id_never_gets_a_second_signature() {
    let (_world, catalog) = World::published();
    upload(&catalog, "image", 1, NOW).unwrap();
    let a = release("image", 1, &[1]);
    let head = first_head(&a);
    catalog.commit(a.envelope()).unwrap();
    catalog.commit(head.envelope()).unwrap();

    // The owner may sign both, so only the replacement rule stops this.
    let release_again = sign(a.record(), &owner());
    let head_again = sign(head.record(), &owner());
    assert_eq!((release_again.id(), head_again.id()), (a.id(), head.id()));
    for envelope in [release_again.envelope(), head_again.envelope()] {
        refused(catalog.commit(envelope), VerifyError::ReplacementSignature);
    }
    let gone = withdrawal(&a, NOW);
    catalog.commit(gone.envelope()).unwrap();
    assert_eq!(
        catalog.commit(gone.envelope()).unwrap().outcome,
        Outcome::Unchanged
    );
    refused(
        catalog.commit(release_again.envelope()),
        VerifyError::ReplacementSignature,
    );
}

#[test]
fn heads_advance_by_one() {
    let (_world, catalog) = World::published();
    for byte in [1, 2] {
        upload(&catalog, "image", byte, NOW).unwrap();
    }
    let (a, b) = (release("image", 1, &[1]), release("image", 2, &[2]));
    refused(
        catalog.commit(first_head(&a).envelope()),
        Refusal::UnknownRelease,
    );
    catalog.commit(a.envelope()).unwrap();
    catalog.commit(b.envelope()).unwrap();
    let one = first_head(&a);
    let two = next_head(&one, &b, NOW);
    refused(catalog.commit(two.envelope()), VerifyError::NotFirst);
    catalog.commit(one.envelope()).unwrap();
    catalog.commit(two.envelope()).unwrap();

    let conflict = VerifyError::SequenceConflict {
        current_seq: 2,
        current_id: two.id(),
    };
    refused(catalog.commit(one.envelope()), conflict);
    refused(
        catalog.commit(next_head(&one, &a, NOW).envelope()),
        conflict,
    );
    let three = next_head(&two, &a, NOW);
    refused(
        catalog.commit(next_head(&three, &a, NOW).envelope()),
        conflict,
    );
    let wrong_link = Head {
        prev: Some(one.id()),
        ..three.record().clone()
    };
    refused(
        catalog.commit(sign(&wrong_link, &ci()).envelope()),
        VerifyError::WrongPredecessor,
    );
    // Rollback is a higher sequence, with nothing uploaded again.
    catalog.commit(three.envelope()).unwrap();
    assert_eq!(catalog.resolve(&name("image")).unwrap().release, a);
}

#[test]
fn racing_publishers_get_one_winner() {
    let (_world, catalog) = World::published();
    upload(&catalog, "image", 1, NOW).unwrap();
    let a = release("image", 1, &[1]);
    catalog.commit(a.envelope()).unwrap();
    let heads: Vec<_> = (1..=8)
        .map(|n| sign(&Head::first(&a, NOW, NOW + n * DAY), &ci()))
        .collect();
    let start = std::sync::Barrier::new(heads.len());
    let won: Vec<bool> = std::thread::scope(|scope| {
        let threads: Vec<_> = heads
            .iter()
            .map(|head| {
                scope.spawn(|| {
                    start.wait();
                    match catalog.commit(head.envelope()) {
                        Ok(_) => true,
                        Err(Error::Refused(Refusal::Verify(VerifyError::SequenceConflict {
                            current_seq: 1,
                            ..
                        }))) => false,
                        Err(error) => panic!("{error:?}"),
                    }
                })
            })
            .collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    });
    assert_eq!(won.iter().filter(|won| **won).count(), 1);
    let winner = won.iter().position(|won| *won).unwrap();
    assert_eq!(catalog.resolve(&name("image")).unwrap().head, heads[winner]);
}

#[test]
fn withdrawal_is_permanent_and_separate() {
    let (_world, catalog) = World::published();
    let image = name("image");
    upload(&catalog, "image", 1, NOW).unwrap();
    let (a, b) = (release("image", 1, &[1]), release("image", 2, &[1]));
    let head = first_head(&a);
    let second = next_head(&head, &b, NOW);
    for envelope in [
        a.envelope(),
        b.envelope(),
        head.envelope(),
        second.envelope(),
    ] {
        catalog.commit(envelope).unwrap();
    }
    let by_ci = Withdrawal {
        ..withdrawal(&b, NOW).record().clone()
    };
    refused(
        catalog.commit(sign(&by_ci, &ci()).envelope()),
        VerifyError::OperationNotGranted(Operation::Withdraw),
    );

    catalog.commit(withdrawal(&b, NOW).envelope()).unwrap();
    assert!(matches!(catalog.resolve(&image), Err(ReadError::Withdrawn)));
    assert!(matches!(
        catalog.pinned(&image, b.id()),
        Err(ReadError::Withdrawn)
    ));
    // A shares the object and is untouched.
    assert!(catalog.pinned(&image, a.id()).is_ok());
    assert_eq!(catalog.live_root(root(1)).unwrap(), Some(LENGTH));

    assert_eq!(
        catalog.commit(b.envelope()).unwrap().outcome,
        Outcome::Unchanged
    );
    assert!(matches!(
        catalog.pinned(&image, b.id()),
        Err(ReadError::Withdrawn)
    ));
    refused(
        catalog.commit(next_head(&second, &b, NOW).envelope()),
        Refusal::Withdrawn,
    );
    refused(
        catalog.commit(withdrawal(&b, NOW - 1).envelope()),
        Refusal::Withdrawn,
    );

    let third = next_head(&second, &a, NOW);
    catalog.commit(third.envelope()).unwrap();
    assert_eq!(catalog.resolve(&image).unwrap().release, a);
    catalog.commit(withdrawal(&a, NOW).envelope()).unwrap();
    assert_eq!(catalog.live_root(root(1)).unwrap(), None);
}

#[test]
fn unacceptable_records_are_refused() {
    let (world, catalog) = World::published();
    upload(&catalog, "image", 1, NOW).unwrap();
    refused(
        catalog.commit(intent("image", 1, 9, NOW).envelope()),
        Refusal::NotARecord,
    );
    assert!(matches!(
        catalog.commit(b"junk"),
        Err(Error::Refused(Refusal::Envelope(_)))
    ));
    let too_long = release_record("image", 1, &[1], NOW + 401 * DAY);
    refused(
        catalog.commit(sign(&too_long, &ci()).envelope()),
        VerifyError::RetentionTooLong,
    );
    let mut restricted = release_record("image", 1, &[1], NOW + DAY);
    restricted.visibility = Visibility::Restricted;
    restricted.artifacts[0].encryption = Some(Encryption {
        scheme: EncryptionScheme::new("recrypt/v1").unwrap(),
        params: None,
    });
    refused(
        catalog.commit(sign(&restricted, &ci()).envelope()),
        Refusal::Restricted,
    );
    world.set(NOW + 10);
    let over = release_record("image", 1, &[1], NOW + 10);
    refused(
        catalog.commit(sign(&over, &ci()).envelope()),
        Refusal::RetentionElapsed,
    );
    // Another namespace's own valid records.
    let foreign = Authority::first(&public(&ci()), NOW, NOW + DAY, vec![]);
    refused(
        catalog.commit(sign(&foreign, &ci()).envelope()),
        VerifyError::NamespaceMismatch,
    );

    let empty = World::new();
    let catalog = empty.ready();
    refused(
        catalog.commit(release("image", 1, &[1]).envelope()),
        Refusal::NoAuthority,
    );
}

#[test]
fn quotas_cover_uploads_receipts_and_releases() {
    let world = World::new();
    let catalog = Catalog::open(Config {
        limits: Limits {
            namespace_bytes: 2 * LENGTH,
            live_releases_per_name: 2,
            names: 1,
        },
        ..world.config(&world.state())
    })
    .unwrap();
    catalog.reconcile().unwrap();
    catalog.commit(authority().envelope()).unwrap();

    let running = catalog.admit(&intent("image", 1, 1, NOW)).unwrap();
    assert!(catalog.root_reference(root(1)).unwrap().in_progress);
    upload(&catalog, "image", 2, NOW).unwrap();
    refused(upload(&catalog, "image", 3, NOW), Refusal::ByteQuota);
    // The same object again costs nothing.
    let again = intent("image", 2, 20, NOW);
    drop(catalog.admit(&again).unwrap());
    drop(running);
    assert!(!catalog.root_reference(root(1)).unwrap().in_progress);
    upload(&catalog, "image", 3, NOW).unwrap();

    catalog
        .commit(release("image", 1, &[2]).envelope())
        .unwrap();
    catalog
        .commit(release("image", 2, &[3]).envelope())
        .unwrap();
    refused(
        catalog.commit(release("image", 3, &[3]).envelope()),
        Refusal::ReleaseQuota,
    );
    let tools = intent("tools", 3, 30, NOW);
    let admission = catalog.admit(&tools).unwrap();
    catalog
        .record_receipt(&tools, &evidence(&tools, 3, NOW), &admission)
        .unwrap();
    refused(
        catalog.commit(release("tools", 1, &[3]).envelope()),
        Refusal::NameQuota,
    );

    // Pins keep the bytes after the receipts end, until the releases end.
    world.set(NOW + 2 * DAY);
    refused(
        upload(&catalog, "image", 4, NOW + 2 * DAY),
        Refusal::ByteQuota,
    );
    world.set(NOW + 60 * DAY);
    upload(&catalog, "image", 4, NOW + 60 * DAY).unwrap();
}

/// Heads move A, B, C, D, E one day apart. No `retain_until` helps.
fn five_targets() -> (World, Catalog, Vec<Signed<Release>>, Vec<Signed<Head>>) {
    let (world, catalog) = World::published();
    let mut releases = Vec::new();
    let mut heads: Vec<Signed<Head>> = Vec::new();
    for n in 0..5u8 {
        let now = NOW + u64::from(n) * DAY;
        world.set(now);
        upload(&catalog, "image", n + 1, now).unwrap();
        let record = release_record("image", u64::from(n), &[n + 1], now + 60);
        let next = sign(&record, &ci());
        let head = match heads.last() {
            None => first_head(&next),
            Some(last) => next_head(last, &next, now),
        };
        catalog.commit(next.envelope()).unwrap();
        catalog.commit(head.envelope()).unwrap();
        releases.push(next);
        heads.push(head);
    }
    (world, catalog, releases, heads)
}

#[test]
fn the_last_three_targets_stay_for_thirty_days() {
    let (world, catalog, releases, heads) = five_targets();
    let image = name("image");
    let live = |catalog: &Catalog| -> Vec<bool> {
        let pinned = releases.iter().map(|r| catalog.pinned(&image, r.id()));
        pinned.map(|r| r.is_ok()).collect()
    };
    assert_eq!(live(&catalog), [false, true, true, true, true]);
    let four_days = NOW + 4 * DAY;
    // A lost its place when E's head committed.
    assert_eq!(
        catalog.root_reference(root(1)).unwrap().until,
        Some(four_days)
    );
    refused(
        catalog.commit(next_head(&heads[4], &releases[0], four_days).envelope()),
        Refusal::NotLive,
    );

    // Withdrawing C leaves its place taken, so A does not return.
    catalog
        .commit(withdrawal(&releases[2], four_days).envelope())
        .unwrap();
    assert_eq!(live(&catalog), [false, true, false, true, true]);

    // B was superseded on day 2 and ends at exactly day 32.
    world.set(NOW + 32 * DAY - 1);
    assert_eq!(live(&catalog), [false, true, false, true, true]);
    world.set(NOW + 32 * DAY);
    assert_eq!(live(&catalog), [false, false, false, true, true]);
    // E's head expires on day 34, and D ended on that same day.
    world.set(NOW + 34 * DAY);
    assert_eq!(live(&catalog), [false; 5]);
    assert!(matches!(
        catalog.resolve(&image),
        Err(ReadError::NotCurrent(VerifyError::Expired))
    ));
}

#[test]
fn a_dead_release_never_comes_back() {
    let (world, catalog) = World::published();
    let image = name("image");
    upload(&catalog, "image", 1, NOW).unwrap();
    let a = sign(&release_record("image", 1, &[1], NOW + 60), &ci());
    let head = first_head(&a);
    catalog.commit(a.envelope()).unwrap();
    catalog.commit(head.envelope()).unwrap();

    // The head expires, so nothing pins A. Then B supersedes that head.
    let later = NOW + 31 * DAY;
    world.set(later);
    assert!(matches!(
        catalog.pinned(&image, a.id()),
        Err(ReadError::Ended)
    ));
    upload(&catalog, "image", 2, later).unwrap();
    let b = release("image", 2, &[2]);
    catalog.commit(b.envelope()).unwrap();
    catalog
        .commit(next_head(&head, &b, later).envelope())
        .unwrap();
    assert_eq!(catalog.resolve(&image).unwrap().release, b);
    assert!(matches!(
        catalog.pinned(&image, a.id()),
        Err(ReadError::Ended)
    ));
    assert_eq!(
        catalog.root_reference(root(1)).unwrap().until,
        Some(NOW + 30 * DAY)
    );
}

#[test]
fn an_expired_head_can_roll_back_to_a_retained_release() {
    let (world, catalog) = World::published();
    for byte in [1, 2] {
        upload(&catalog, "image", byte, NOW).unwrap();
    }
    let (a, b) = (release("image", 1, &[1]), release("image", 2, &[2]));
    let one = first_head(&a);
    let two = next_head(&one, &b, NOW);
    for envelope in [a.envelope(), b.envelope(), one.envelope(), two.envelope()] {
        catalog.commit(envelope).unwrap();
    }
    let later = NOW + 40 * DAY;
    world.set(later);
    assert!(matches!(
        catalog.resolve(&name("image")),
        Err(ReadError::NotCurrent(_))
    ));
    catalog
        .commit(next_head(&two, &a, later).envelope())
        .unwrap();
    assert_eq!(catalog.resolve(&name("image")).unwrap().release, a);
}
