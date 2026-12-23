// SPDX-License-Identifier: AGPL-3.0-or-later
//! Overlapping owners and races. Catalog cases call `root_reference`.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use mjolnir_blob_catalog::local::LocalStore;
use mjolnir_blob_catalog::{Catalog, Config, Limits, RootReference};
use mjolnir_blob_publication::{BlobRoot, NamespaceId, Policy, Signer};
use mjolnir_blob_reclaim::{
    plan_catalogs, plan_holds, Block, Decision, Evidence, Inventory, LateWrites, LeaseHold,
    LiveReceipt, NamespaceHold, Plan, PrivateHold, ReceiptScan, Target, GRACE_SECONDS,
    REMAINING_B2_GATES,
};

const AT: u64 = 1_800_000_000;

fn ns(byte: u8) -> NamespaceId {
    NamespaceId::from_bytes([byte; 32])
}

fn root(byte: u8) -> BlobRoot {
    BlobRoot::from_bytes([byte; 32])
}

fn hold(byte: u8, reference: RootReference) -> NamespaceHold {
    NamespaceHold {
        namespace: ns(byte),
        reference,
    }
}

fn ref_at(in_progress: bool, until: Option<u64>, recovery_hold: u64) -> RootReference {
    RootReference {
        in_progress,
        until,
        recovery_hold,
    }
}

fn clear_evidence(namespaces: usize) -> Evidence {
    Evidence {
        inventory: Some(Inventory::Complete {
            namespaces: (1..=namespaces).map(|n| ns(n as u8)).collect(),
        }),
        receipt_scan: Some(ReceiptScan::Fresh {
            observed_at: AT,
            live: vec![],
        }),
        private_resources: Some(vec![]),
        leases: Some(vec![]),
        late_writes: Some(LateWrites::NoneSeen { through: AT }),
    }
}

fn blocks(plan: &Plan) -> &[Block] {
    match &plan.decision {
        Decision::Blocked(blocks) => blocks,
        Decision::DryRunEligible => panic!("expected blocks"),
    }
}

#[test]
fn overlapping_owners_keep_a_shared_root() {
    let object = Target::Object(root(7));
    let ended = AT - GRACE_SECONDS - 1;
    let holds = [
        hold(1, ref_at(false, Some(AT + 86_400), AT - 1)),
        hold(2, ref_at(false, Some(ended), AT - 1)),
    ];
    let plan = plan_holds(AT, object, &holds, &clear_evidence(2));
    assert!(blocks(&plan).contains(&Block::Pin {
        namespace: ns(1),
        until: AT + 86_400,
    }));
    assert!(!plan.is_dry_run_eligible());
}

#[test]
fn admission_and_late_write_race() {
    let object = Target::Object(root(7));
    let holds = [
        hold(1, ref_at(true, None, AT - 1)),
        hold(2, ref_at(false, None, AT - 1)),
    ];
    let mut evidence = clear_evidence(2);
    evidence.late_writes = Some(LateWrites::Seen);
    let plan = plan_holds(AT, object, &holds, &evidence);
    let found = blocks(&plan);
    assert!(found.contains(&Block::ActiveAdmission { namespace: ns(1) }));
    assert!(found.contains(&Block::LateWrite));
}

#[test]
fn grace_recovery_private_and_lease_are_distinct() {
    let object = Target::Object(root(7));
    let ended = AT - 86_400;
    let holds = [hold(1, ref_at(false, Some(ended), AT + 10))];
    let mut evidence = clear_evidence(1);
    evidence.private_resources = Some(vec![PrivateHold {
        root: root(7),
        until: Some(AT + 1),
    }]);
    evidence.leases = Some(vec![LeaseHold {
        root: root(7),
        until: None,
    }]);
    let plan = plan_holds(AT, object, &holds, &evidence);
    let found = blocks(&plan);
    assert!(found.contains(&Block::Grace {
        eligible_at: ended + GRACE_SECONDS,
    }));
    assert!(found.contains(&Block::RecoveryHold { until: AT + 10 }));
    assert!(found.contains(&Block::PrivateResource));
    assert!(found.contains(&Block::Lease));
    assert!(!found.iter().any(|block| matches!(block, Block::Pin { .. })));
}

#[test]
fn stale_receipt_scan_and_live_receipt() {
    let object = Target::Object(root(7));
    let holds = [hold(1, ref_at(false, Some(AT + 50), AT - 1))];
    let mut evidence = clear_evidence(1);
    evidence.receipt_scan = Some(ReceiptScan::Stale {
        observed_at: AT - 1,
    });
    let stale = plan_holds(AT, object, &holds, &evidence);
    assert!(blocks(&stale).contains(&Block::StaleReceipts));
    assert!(!blocks(&stale)
        .iter()
        .any(|block| matches!(block, Block::Pin { .. })));

    evidence.receipt_scan = Some(ReceiptScan::Fresh {
        observed_at: AT,
        live: vec![LiveReceipt {
            namespace: ns(1),
            root: root(7),
            expires: AT + 50,
        }],
    });
    let live = plan_holds(AT, object, &holds, &evidence);
    assert!(blocks(&live).contains(&Block::LiveReceipt {
        namespace: ns(1),
        expires: AT + 50,
    }));
    assert!(!blocks(&live)
        .iter()
        .any(|block| matches!(block, Block::Pin { .. })));
}

#[test]
fn missing_sections_and_short_inventory_fail_closed() {
    let object = Target::Object(root(1));
    let holds = [hold(1, ref_at(false, None, AT - 1))];
    let mut evidence = clear_evidence(1);
    evidence.leases = None;
    evidence.inventory = Some(Inventory::Incomplete);
    let plan = plan_holds(AT, object, &holds, &evidence);
    let found = blocks(&plan);
    assert!(found.contains(&Block::EvidenceMissing { what: "leases" }));
    assert!(found.contains(&Block::InventoryIncomplete));
}

#[test]
fn quiet_root_is_only_a_dry_run() {
    let object = Target::Object(root(9));
    let holds = [
        hold(1, ref_at(false, None, AT - 1)),
        hold(2, ref_at(false, Some(AT - GRACE_SECONDS), AT - 1)),
    ];
    let plan = plan_holds(AT, object, &holds, &clear_evidence(2));
    assert_eq!(plan.decision, Decision::DryRunEligible);
    assert!(!REMAINING_B2_GATES.is_empty());
    let _not_a_delete = plan;
}

#[test]
fn witness_that_stops_early_is_a_late_write() {
    let object = Target::Object(root(9));
    let holds = [hold(1, ref_at(false, None, AT - 1))];
    let mut evidence = clear_evidence(1);
    evidence.late_writes = Some(LateWrites::NoneSeen { through: AT - 1 });
    let plan = plan_holds(AT, object, &holds, &evidence);
    assert!(blocks(&plan).contains(&Block::LateWrite));
}

fn open_catalog(dir: &Path, seed: u8, now: &Arc<AtomicU64>) -> Catalog {
    let signer = mjolnir_blob_publication::SoftwareSigner::from_ed25519_seed([seed; 32]);
    let namespace =
        mjolnir_blob_publication::PublicKey::from_identikey(&signer.classical_public_key())
            .unwrap()
            .namespace();
    std::fs::create_dir_all(dir.join("state")).unwrap();
    let store = Arc::new(LocalStore::open(dir.join("bucket")).unwrap());
    let clock = Arc::clone(now);
    let catalog = Catalog::open(Config {
        state_dir: dir.join("state"),
        namespace,
        policy: Policy::default(),
        history_policy: Policy::default(),
        limits: Limits::with_bytes(1_000_000),
        store,
        clock: Arc::new(move || clock.load(Ordering::SeqCst)),
        on_step: None,
    })
    .unwrap();
    catalog.reconcile().unwrap();
    catalog
}

#[test]
fn real_catalog_root_reference_blocks_then_dry_runs() {
    let dir = tempfile::tempdir().unwrap();
    let now = Arc::new(AtomicU64::new(AT));
    let catalog = open_catalog(dir.path(), 9, &now);
    let object = root(4);
    let reference = catalog.root_reference(object).unwrap();
    assert!(!reference.in_progress);
    assert_eq!(reference.until, None);
    assert_eq!(reference.recovery_hold, AT + 86_400);

    let early = plan_catalogs(AT, Target::Object(object), &[&catalog], &clear_evidence(1));
    assert!(blocks(&early).contains(&Block::RecoveryHold { until: AT + 86_400 }));

    let later = AT + 86_400;
    now.store(later, Ordering::SeqCst);
    let mut evidence = clear_evidence(1);
    evidence.inventory = Some(Inventory::Complete {
        namespaces: vec![catalog.namespace()],
    });
    evidence.receipt_scan = Some(ReceiptScan::Fresh {
        observed_at: later,
        live: vec![],
    });
    evidence.late_writes = Some(LateWrites::NoneSeen { through: later });
    let plan = plan_catalogs(later, Target::Object(object), &[&catalog], &evidence);
    assert_eq!(plan.decision, Decision::DryRunEligible);
}

#[test]
fn two_catalogs_are_an_incomplete_inventory_when_one_is_omitted() {
    let left = tempfile::tempdir().unwrap();
    let right = tempfile::tempdir().unwrap();
    let now = Arc::new(AtomicU64::new(AT));
    let a = open_catalog(left.path(), 1, &now);
    let b = open_catalog(right.path(), 2, &now);
    assert_ne!(a.namespace(), b.namespace());
    let at = AT + 86_400;
    now.store(at, Ordering::SeqCst);
    let mut evidence = clear_evidence(2);
    evidence.receipt_scan = Some(ReceiptScan::Fresh {
        observed_at: at,
        live: vec![],
    });
    evidence.late_writes = Some(LateWrites::NoneSeen { through: at });
    let short = plan_catalogs(at, Target::Object(root(1)), &[&a], &evidence);
    assert!(blocks(&short).contains(&Block::InventoryIncomplete));

    evidence.inventory = Some(Inventory::Complete {
        namespaces: vec![a.namespace(), b.namespace()],
    });
    let both = plan_catalogs(at, Target::Object(root(1)), &[&a, &b], &evidence);
    assert_eq!(both.decision, Decision::DryRunEligible);
}

#[test]
fn matching_count_with_wrong_owner_blocks() {
    let plan = plan_holds(
        AT,
        Target::Object(root(7)),
        &[hold(8, ref_at(false, None, 0))],
        &clear_evidence(1),
    );
    assert!(blocks(&plan).contains(&Block::InventoryIncomplete));
}

#[test]
fn a_recently_ended_lease_keeps_the_grace_period() {
    let mut evidence = clear_evidence(1);
    evidence.leases = Some(vec![LeaseHold {
        root: root(7),
        until: Some(AT - 1),
    }]);
    let plan = plan_holds(
        AT,
        Target::Object(root(7)),
        &[hold(1, ref_at(false, None, 0))],
        &evidence,
    );
    assert!(blocks(&plan).contains(&Block::Grace {
        eligible_at: AT - 1 + GRACE_SECONDS
    }));
}

#[test]
fn one_of_two_real_owners_still_pins_the_root() {
    use mjolnir_blob_catalog::{ProofReady, ReceiptEvidence};
    use mjolnir_blob_publication::{
        Artifact, Authority, Nonce, PublicKey, Release, Sha256Digest, Signed, SoftwareSigner,
        UploadIntent, Visibility,
    };
    let now = Arc::new(AtomicU64::new(AT));
    let dir = tempfile::tempdir().unwrap();
    let a = open_catalog(&dir.path().join("a"), 1, &now);
    let b = open_catalog(&dir.path().join("b"), 2, &now);
    let object = root(7);
    let sha = Sha256Digest::from_bytes([8; 32]);
    for (catalog, seed, days) in [(&a, 1, 1), (&b, 2, 20)] {
        let signer = SoftwareSigner::from_ed25519_seed([seed; 32]);
        let owner = PublicKey::from_identikey(&signer.classical_public_key()).unwrap();
        let auth = Signed::sign(
            &Authority::first(&owner, AT, AT + 90 * 86400, vec![]),
            &signer,
        )
        .unwrap();
        catalog.commit(auth.envelope()).unwrap();
        let ns = catalog.namespace();
        let intent = Signed::sign(
            &UploadIntent {
                ns,
                name: "image".parse().unwrap(),
                aud: "fixture".parse().unwrap(),
                nonce: Nonce::from_bytes([seed; 32]),
                root: object,
                length: 9,
                expires: AT + 60,
            },
            &signer,
        )
        .unwrap();
        let admission = catalog.admit(&intent).unwrap();
        catalog
            .record_receipt(
                &intent,
                &ReceiptEvidence {
                    issuer: owner,
                    namespace: ns,
                    name: "image".parse().unwrap(),
                    root: object,
                    length: 9,
                    sha256: sha,
                    expires: AT + 100,
                    proof: ProofReady::confirmed(object, 9),
                },
                &admission,
            )
            .unwrap();
        drop(admission);
        let release = Signed::sign(
            &Release {
                ns,
                name: "image".parse().unwrap(),
                version: "1".parse().unwrap(),
                build: 1,
                created: AT,
                commit: None,
                visibility: Visibility::Public,
                retain_until: AT + days * 86400,
                artifacts: vec![Artifact {
                    role: "image".parse().unwrap(),
                    root: object,
                    length: 9,
                    sha256: sha,
                    media: "application/octet-stream".parse().unwrap(),
                    filename: "image.bin".parse().unwrap(),
                    encryption: None,
                }],
            },
            &signer,
        )
        .unwrap();
        catalog.commit(release.envelope()).unwrap();
    }
    for days in [10, 21, 27] {
        let at = AT + days * 86400;
        now.store(at, Ordering::SeqCst);
        let evidence = Evidence {
            inventory: Some(Inventory::Complete {
                namespaces: vec![a.namespace(), b.namespace()],
            }),
            receipt_scan: Some(ReceiptScan::Fresh {
                observed_at: at,
                live: vec![],
            }),
            late_writes: Some(LateWrites::NoneSeen { through: at }),
            ..clear_evidence(2)
        };
        let plan = plan_catalogs(at, Target::Object(object), &[&a, &b], &evidence);
        assert_eq!(plan.is_dry_run_eligible(), days == 27, "{plan:?}");
    }
}
