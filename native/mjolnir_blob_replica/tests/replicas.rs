// SPDX-License-Identifier: AGPL-3.0-or-later

//! Simulated nodes only: directories in one process on one machine.

mod common;

use std::cell::Cell;
use std::rc::Rc;

use common::*;
use mjolnir_blob_replica::*;

/// Lab, canonical source and a fleet of fresh nodes.
fn build<'a>(
    lab: &'a Lab,
    authority: &'a dyn Authority,
    clock: &'a dyn Fn() -> u64,
    nodes: u8,
    source: &Shared,
) -> Fleet<'a> {
    let mut fleet = Fleet::new(authority, clock, fleet_limits()).unwrap();
    for n in 1..=nodes {
        fleet.attach(lab.create(n)).unwrap();
    }
    fleet.add_source(source.boxed()).unwrap();
    fleet
}

#[test]
fn copies_land_in_independent_domains_and_count_once_per_domain() {
    let lab = Lab::new(&["rack-a", "rack-a", "rack-b"]);
    let data = bytes(300_000, 1);
    let pin = pin_of(&data);
    let source = Shared::new(CANON, &[&data]);
    let clock = || lab.now.get();
    let fleet = build(&lab, &lab.policy, &clock, 3, &source);

    // Three nodes are only two domains.
    assert!(matches!(lab.policy.pin(pin, 3), Err(Error::TooFewDomains)));
    lab.policy.pin(pin, 2).unwrap();
    assert!(!fleet.status(&pin.root).unwrap().satisfied());

    let out = fleet.reconcile(&pin.root).unwrap();
    assert!(out.coverage.satisfied());
    assert_eq!(out.stored.len(), 2);
    assert_eq!(
        out.coverage.domains.iter().collect::<Vec<_>>(),
        ["rack-a", "rack-b"]
    );
    // The harness runs on one disk, and the report says so.
    assert_eq!(out.coverage.devices, 1);
    assert_eq!(out.coverage.evidence, Evidence::SimulatedDirectories);
    assert!(out.wire_bytes >= 2 * pin.len);

    for r in &out.stored {
        let n = r.node.0[0];
        assert_eq!(std::fs::read(lab.object(n, &pin)).unwrap(), data);
        assert_eq!(files(&lab.dir(n)).len(), 2, "no working files stay");
    }
    // Repeating it stores and fetches nothing.
    let again = fleet.reconcile(&pin.root).unwrap();
    assert!(again.stored.is_empty());
    assert_eq!(again.wire_bytes, 0);
}

#[test]
fn two_nodes_in_one_domain_never_satisfy_two_copies() {
    let lab = Lab::new(&["rack-a", "rack-a", "rack-b"]);
    let data = bytes(50_000, 2);
    let pin = pin_of(&data);
    let source = Shared::new(CANON, &[&data]);
    let clock = || lab.now.get();
    let mut fleet = build(&lab, &lab.policy, &clock, 3, &source);
    lab.policy.pin(pin, 2).unwrap();
    drop(fleet.detach(id(3)));

    let out = fleet.reconcile(&pin.root).unwrap();
    assert!(!out.coverage.satisfied());
    assert_eq!(out.coverage.domains.len(), 1);
    assert_eq!(out.stored.len(), 1, "a second copy in rack-a adds nothing");
}

#[test]
fn sizes_at_group_and_window_edges_survive_a_round_trip() {
    let lab = Lab::new(&["a", "b"]);
    let sizes = [0, 1, 16_383, 16_384, 16_385, 65_536, 65_537, 200_000];
    let all: Vec<_> = sizes.iter().map(|n| bytes(*n, *n as u64)).collect();
    let source = Shared::new(CANON, &all.iter().map(Vec::as_slice).collect::<Vec<_>>());
    let clock = || lab.now.get();
    let fleet = build(&lab, &lab.policy, &clock, 2, &source);
    for data in &all {
        let pin = pin_of(data);
        lab.policy.pin(pin, 2).unwrap();
        let out = fleet.reconcile(&pin.root).unwrap();
        assert!(
            out.coverage.satisfied(),
            "{} {:?}",
            data.len(),
            out.failures
        );
        for n in [1, 2] {
            assert_eq!(
                read_back(fleet.node(id(n)).unwrap(), &pin, 1000).unwrap(),
                *data
            );
        }
    }
    let report = fleet.node(id(1)).unwrap().scrub(100, u64::MAX).unwrap();
    assert_eq!(report.objects, sizes.len() as u64);
    assert!(report.complete && report.damaged.is_empty());
}

#[test]
fn a_lost_node_is_replaced_from_the_survivor_without_the_canonical_source() {
    let lab = Lab::new(&["a", "b"]);
    let data = bytes(500_000, 3);
    let pin = pin_of(&data);
    let source = Shared::new(CANON, &[&data]);
    let clock = || lab.now.get();
    let mut fleet = build(&lab, &lab.policy, &clock, 2, &source);
    lab.policy.pin(pin, 2).unwrap();
    assert!(fleet.reconcile(&pin.root).unwrap().coverage.satisfied());

    drop(fleet.detach(id(1)));
    std::fs::remove_dir_all(lab.dir(1)).unwrap();
    source.0.fault.set(Fault::Down);
    let calls = source.calls();
    assert!(!fleet.status(&pin.root).unwrap().satisfied());

    // The empty directory cannot come back as the old node.
    std::fs::create_dir(lab.dir(1)).unwrap();
    assert!(matches!(
        Node::open(lab.dir(1), id(1), roomy()),
        Err(Error::Uninitialized)
    ));
    lab.policy.revoke(id(1)).unwrap();
    lab.policy.approve(id(9), Kind::Node, "a").unwrap();
    fleet.attach(lab.create(9)).unwrap();

    let out = fleet.reconcile(&pin.root).unwrap();
    assert!(out.coverage.satisfied());
    assert_eq!(out.stored[0].node, id(9));
    assert_eq!(source.calls(), calls, "a held copy is asked first");
    assert_eq!(std::fs::read(lab.object(9, &pin)).unwrap(), data);
}

#[test]
fn reopened_nodes_keep_receipts_and_serve_only_after_renewal() {
    let lab = Lab::new(&["a", "b"]);
    let data = bytes(100_000, 4);
    let pin = pin_of(&data);
    let source = Shared::new(CANON, &[&data]);
    let clock = || lab.now.get();
    lab.policy.pin(pin, 2).unwrap();
    let before = {
        let fleet = build(&lab, &lab.policy, &clock, 2, &source);
        fleet.reconcile(&pin.root).unwrap().coverage.receipts
    };

    let node = lab.open(1);
    assert_eq!(node.receipt(&pin.root).unwrap(), Some(before[0]));
    let all = Interval {
        start: 0,
        end: 65_536,
    };
    assert!(matches!(
        node.proof_body(&pin, all, 1000),
        Err(Error::Stale)
    ));
    node.renew(&lab.policy, 1000).unwrap();
    assert_eq!(read_back(&node, &pin, 1000).unwrap(), data);

    // One owner at a time, and the right disk.
    assert!(Node::open(lab.dir(1), id(1), roomy()).is_err());
    assert!(matches!(
        Node::open(lab.dir(2), id(1), roomy()),
        Err(Error::WrongNode)
    ));
}

#[test]
fn scrub_withdraws_the_receipt_and_repair_fetches_only_bad_windows() {
    let lab = Lab::new(&["a", "b"]);
    let data = bytes(640_000, 5);
    let pin = pin_of(&data);
    let source = Shared::new(CANON, &[&data]);
    let clock = || lab.now.get();
    let fleet = build(&lab, &lab.policy, &clock, 2, &source);
    lab.policy.pin(pin, 2).unwrap();
    let _ = fleet.reconcile(&pin.root).unwrap();

    flip(&lab.object(1, &pin), 300_000);
    // Status reads no object bytes. Only a scrub can notice.
    assert!(fleet.status(&pin.root).unwrap().satisfied());
    let node = fleet.node(id(1)).unwrap();
    assert_eq!(node.scrub(10, u64::MAX).unwrap().damaged, [pin.root]);
    assert_eq!(node.receipt(&pin.root).unwrap(), None);
    assert!(!fleet.status(&pin.root).unwrap().satisfied());
    let charged = node.usage().unwrap();

    let out = fleet.reconcile(&pin.root).unwrap();
    assert!(out.coverage.satisfied());
    assert!(out.wire_bytes < 2 * WINDOW, "{}", out.wire_bytes);
    assert_eq!(std::fs::read(lab.object(1, &pin)).unwrap(), data);
    assert_eq!(
        node.usage().unwrap(),
        charged,
        "repair needs no extra quota"
    );
    assert!(node.scrub(10, u64::MAX).unwrap().damaged.is_empty());
}

#[test]
fn every_kind_of_local_damage_is_found_and_repaired() {
    type Damage = fn(&std::path::Path, &std::path::Path);
    let cases: [(&str, Damage); 8] = [
        ("index bit", |_, i| flip(i, 100)),
        ("index gone", |_, i| std::fs::remove_file(i).unwrap()),
        ("index longer", |_, i| {
            let mut b = std::fs::read(i).unwrap();
            b.push(0);
            std::fs::write(i, b).unwrap()
        }),
        ("object gone", |o, _| std::fs::remove_file(o).unwrap()),
        ("object short", |o, _| {
            let b = std::fs::read(o).unwrap();
            std::fs::write(o, &b[..70_000]).unwrap()
        }),
        ("object longer", |o, _| {
            let mut b = std::fs::read(o).unwrap();
            b.push(0);
            std::fs::write(o, b).unwrap()
        }),
        ("both", |o, i| {
            flip(o, 0);
            std::fs::remove_file(i).unwrap()
        }),
        ("symlink", |o, _| {
            let real = o.with_extension("moved");
            std::fs::rename(o, &real).unwrap();
            std::os::unix::fs::symlink(&real, o).unwrap()
        }),
    ];
    for (what, damage) in cases {
        let lab = Lab::new(&["a", "b"]);
        let data = bytes(200_000, 6);
        let pin = pin_of(&data);
        let source = Shared::new(CANON, &[&data]);
        let clock = || lab.now.get();
        let fleet = build(&lab, &lab.policy, &clock, 2, &source);
        lab.policy.pin(pin, 2).unwrap();
        let _ = fleet.reconcile(&pin.root).unwrap();

        damage(&lab.object(1, &pin), &lab.index(1, &pin));
        let node = fleet.node(id(1)).unwrap();
        assert_eq!(
            node.scrub(9, u64::MAX).unwrap().damaged,
            [pin.root],
            "{what}"
        );
        let out = fleet.reconcile(&pin.root).unwrap();
        assert!(out.coverage.satisfied(), "{what}: {:?}", out.failures);
        if what.starts_with("index") {
            assert_eq!(out.wire_bytes, 0, "{what}: good data is enough");
        }
        let object = lab.object(1, &pin);
        assert!(object.symlink_metadata().unwrap().is_file(), "{what}");
        assert_eq!(std::fs::read(object).unwrap(), data, "{what}");
        assert!(
            node.scrub(9, u64::MAX).unwrap().damaged.is_empty(),
            "{what}"
        );
    }
}

#[test]
fn a_read_that_hits_damage_withdraws_the_receipt() {
    let lab = Lab::new(&["a", "b"]);
    let data = bytes(200_000, 7);
    let pin = pin_of(&data);
    let source = Shared::new(CANON, &[&data]);
    let clock = || lab.now.get();
    let fleet = build(&lab, &lab.policy, &clock, 2, &source);
    lab.policy.pin(pin, 1).unwrap();
    let _ = fleet.reconcile(&pin.root).unwrap();
    flip(&lab.object(1, &pin), 10);
    let node = fleet.node(id(1)).unwrap();
    assert!(matches!(read_back(node, &pin, 1000), Err(Error::Damaged)));
    assert_eq!(node.state(&pin.root).unwrap(), Some(State::Damaged));
}

#[test]
fn copies_damaged_in_different_windows_repair_each_other() {
    let lab = Lab::new(&["a", "b"]);
    let data = bytes(400_000, 8);
    let pin = pin_of(&data);
    let source = Shared::new(CANON, &[&data]);
    let clock = || lab.now.get();
    let fleet = build(&lab, &lab.policy, &clock, 2, &source);
    lab.policy.pin(pin, 2).unwrap();
    let _ = fleet.reconcile(&pin.root).unwrap();
    source.0.fault.set(Fault::Down);
    flip(&lab.object(1, &pin), 1);
    flip(&lab.object(2, &pin), 390_000);
    for n in [1, 2] {
        let _ = fleet.node(id(n)).unwrap().scrub(9, u64::MAX).unwrap();
    }
    assert!(fleet.status(&pin.root).unwrap().domains.is_empty());

    let out = fleet.reconcile(&pin.root).unwrap();
    assert!(out.coverage.satisfied(), "{:?}", out.failures);
    for n in [1, 2] {
        assert_eq!(std::fs::read(lab.object(n, &pin)).unwrap(), data);
    }

    // The same window lost everywhere is lost. It must not look repaired.
    for n in [1, 2] {
        flip(&lab.object(n, &pin), 1);
        let _ = fleet.node(id(n)).unwrap().scrub(9, u64::MAX).unwrap();
    }
    let out = fleet.reconcile(&pin.root).unwrap();
    assert!(out.coverage.domains.is_empty());
    assert!(out
        .failures
        .iter()
        .all(|f| matches!(f.error, Error::Unavailable(_))));
    assert_eq!(out.failures.len(), 2);
}

#[test]
fn bad_sources_are_charged_reported_and_replaced() {
    for fault in [Fault::Corrupt, Fault::Short, Fault::Endless] {
        let lab = Lab::new(&["a"]);
        let data = bytes(400_000, 9);
        let pin = pin_of(&data);
        // Sorts before the good source, so it is asked first.
        let bad = Shared::new(id(100), &[&data]);
        bad.0.fault.set(fault);
        let good = Shared::new(CANON, &[&data]);
        lab.policy.approve(id(100), Kind::Source, "mirror").unwrap();
        let clock = || lab.now.get();
        let mut fleet = build(&lab, &lab.policy, &clock, 1, &good);
        fleet.add_source(bad.boxed()).unwrap();
        lab.policy.pin(pin, 1).unwrap();

        let out = fleet.reconcile(&pin.root).unwrap();
        assert!(out.coverage.satisfied());
        assert_eq!(bad.calls(), 1, "{fault:?}: one strike moves it to the end");
        assert_eq!(
            out.bad_sources,
            [BadSource {
                member: id(100),
                windows: 1
            }]
        );
        // A clean run costs the object and under 8 KiB of proofs.
        assert!(
            out.wire_bytes > pin.len + 30_000,
            "failed bytes are charged"
        );
        assert_eq!(std::fs::read(lab.object(1, &pin)).unwrap(), data);
    }
}

#[test]
fn only_approved_sources_are_contacted() {
    let lab = Lab::new(&["a"]);
    let data = bytes(100_000, 10);
    let pin = pin_of(&data);
    let source = Shared::new(CANON, &[&data]);
    let stranger = Shared::new(id(101), &[&data]);
    let revoked = Shared::new(id(102), &[&data]);
    // Approved, but as a node. That role does not make it a source.
    let confused = Shared::new(id(103), &[&data]);
    lab.policy.approve(id(102), Kind::Source, "x").unwrap();
    lab.policy.revoke(id(102)).unwrap();
    lab.policy.approve(id(103), Kind::Node, "y").unwrap();
    source.0.fault.set(Fault::Down);
    let clock = || lab.now.get();
    let mut fleet = build(&lab, &lab.policy, &clock, 1, &source);
    for s in [&stranger, &revoked, &confused] {
        fleet.add_source(s.boxed()).unwrap();
    }
    lab.policy.pin(pin, 1).unwrap();
    let out = fleet.reconcile(&pin.root).unwrap();
    assert!(!out.coverage.satisfied());
    assert!(source.calls() > 0);
    assert_eq!(stranger.calls() + revoked.calls() + confused.calls(), 0);
}

#[test]
fn revoking_a_source_between_windows_stops_it() {
    let lab = Rc::new(Lab::new(&["a"]));
    let data = bytes(400_000, 11);
    let pin = pin_of(&data);
    let source = Shared::new(CANON, &[&data]);
    let revoker = lab.clone();
    *source.0.before.borrow_mut() = Some(Box::new(move |call| {
        if call == 2 {
            revoker.policy.revoke(CANON).unwrap();
        }
    }));
    let clock = || lab.now.get();
    let fleet = build(&lab, &lab.policy, &clock, 1, &source);
    lab.policy.pin(pin, 1).unwrap();
    let out = fleet.reconcile(&pin.root).unwrap();
    assert!(!out.coverage.satisfied());
    assert_eq!(source.calls(), 2, "no window after the revocation");
}

#[test]
fn revoked_node_is_refused_after_reconnect() {
    let lab = Lab::new(&["a", "b", "c"]);
    let data = bytes(200_000, 12);
    let pin = pin_of(&data);
    let source = Shared::new(CANON, &[&data]);
    let clock = || lab.now.get();
    let mut fleet = build(&lab, &lab.policy, &clock, 3, &source);
    lab.policy.pin(pin, 2).unwrap();
    let out = fleet.reconcile(&pin.root).unwrap();
    let gone = out.stored[0].node;
    let stays = out.stored[1].node;

    let node = fleet.detach(gone).unwrap();
    lab.policy.revoke(gone).unwrap();
    // Out of contact, it may finish its lease and no more.
    assert!(read_back(&node, &pin, 1000).is_ok());
    assert!(matches!(
        read_back(&node, &pin, 1000 + LEASE_SECS),
        Err(Error::Stale)
    ));

    fleet.attach(node).unwrap();
    lab.now.set(2000);
    source.0.fault.set(Fault::Down);
    let status = fleet.status(&pin.root).unwrap();
    assert_eq!(status.receipts.len(), 1, "its receipt no longer counts");
    let back = fleet.node(gone).unwrap();
    assert!(matches!(back.renew(&lab.policy, 2000), Err(Error::Revoked)));
    assert!(matches!(read_back(back, &pin, 2000), Err(Error::Stale)));

    let out = fleet.reconcile(&pin.root).unwrap();
    assert!(out.coverage.satisfied());
    assert!(out.coverage.receipts.iter().all(|r| r.node != gone));
    assert!(out.coverage.receipts.iter().any(|r| r.node == stays));
    assert!(out
        .failures
        .iter()
        .any(|f| f.node == gone && matches!(f.error, Error::Revoked)));
    assert!(matches!(
        lab.policy.approve(gone, Kind::Node, "a"),
        Err(Error::Revoked)
    ));
}

#[test]
fn without_the_authority_a_node_keeps_bytes_and_stops_serving() {
    let lab = Lab::new(&["a", "b"]);
    let data = bytes(100_000, 13);
    let pin = pin_of(&data);
    let source = Shared::new(CANON, &[&data]);
    let link = Link::new(&lab.policy);
    let clock = || lab.now.get();
    let fleet = build(&lab, &link, &clock, 2, &source);
    lab.policy.pin(pin, 2).unwrap();
    let _ = fleet.reconcile(&pin.root).unwrap();
    let node = fleet.node(id(1)).unwrap();

    link.up.set(false);
    assert!(matches!(node.renew(&link, 1001), Err(Error::Authority(_))));
    assert!(read_back(node, &pin, 1000 + LEASE_SECS - 1).is_ok());
    assert!(matches!(
        read_back(node, &pin, 1000 + LEASE_SECS),
        Err(Error::Stale)
    ));
    assert!(matches!(read_back(node, &pin, 999), Err(Error::Stale)));
    assert!(matches!(fleet.status(&pin.root), Err(Error::Authority(_))));
    assert!(matches!(
        fleet.reconcile(&pin.root),
        Err(Error::Authority(_))
    ));
    // Local checks go on.
    assert_eq!(node.scrub(9, u64::MAX).unwrap().objects, 1);
    assert_eq!(node.state(&pin.root).unwrap(), Some(State::Held));

    link.up.set(true);
    lab.now.set(5000);
    assert!(fleet.status(&pin.root).unwrap().satisfied());
    assert!(read_back(node, &pin, 5000).is_ok());
}

#[test]
fn deletion_reaches_a_node_that_was_away_and_is_final() {
    let lab = Lab::new(&["a", "b"]);
    let (gone, kept) = (bytes(150_000, 14), bytes(90_000, 15));
    let (pin, other) = (pin_of(&gone), pin_of(&kept));
    let source = Shared::new(CANON, &[&gone, &kept]);
    let clock = || lab.now.get();
    let mut fleet = build(&lab, &lab.policy, &clock, 2, &source);
    for p in [pin, other] {
        lab.policy.pin(p, 2).unwrap();
        let _ = fleet.reconcile(&p.root).unwrap();
    }
    let away = fleet.detach(id(2)).unwrap();
    let epoch = lab.policy.delete(&pin.root).unwrap();
    assert!(fleet.renew().is_empty());
    let node = fleet.node(id(1)).unwrap();
    assert_eq!(node.erased(&pin.root).unwrap(), Some(epoch));
    assert_eq!(node.usage().unwrap().charged, footprint(other.len).unwrap());
    assert_eq!(files(&lab.dir(1)).len(), 2, "object and index of the other");

    // The absent node still has the bytes. Nobody may claim otherwise.
    assert_eq!(away.state(&pin.root).unwrap(), Some(State::Held));
    assert!(lab.object(2, &pin).exists());
    fleet.attach(away).unwrap();
    assert!(matches!(fleet.reconcile(&pin.root), Err(Error::Deleted)));
    assert!(!lab.object(2, &pin).exists());
    assert_eq!(
        fleet.node(id(2)).unwrap().erased(&pin.root).unwrap(),
        Some(epoch)
    );

    assert!(matches!(lab.policy.pin(pin, 1), Err(Error::Deleted)));
    assert!(fleet.status(&other.root).unwrap().satisfied());
    assert_eq!(lab.policy.delete(&pin.root).unwrap(), epoch, "idempotent");
}

#[test]
fn a_node_that_cannot_finish_erasing_does_not_count_or_serve() {
    let lab = Lab::new(&["a", "b"]);
    let (gone, kept) = (bytes(50_000, 23), bytes(50_000, 24));
    let (pin, other) = (pin_of(&gone), pin_of(&kept));
    let source = Shared::new(CANON, &[&gone, &kept]);
    let clock = || lab.now.get();
    let fleet = build(&lab, &lab.policy, &clock, 2, &source);
    for p in [pin, other] {
        lab.policy.pin(p, 2).unwrap();
        let _ = fleet.reconcile(&p.root).unwrap();
    }
    // A directory in the object's place cannot be unlinked as a file.
    let object = lab.object(1, &pin);
    std::fs::remove_file(&object).unwrap();
    std::fs::create_dir(&object).unwrap();
    lab.policy.delete(&pin.root).unwrap();

    let status = fleet.status(&other.root).unwrap();
    assert_eq!(status.receipts.len(), 1, "only the node that obeyed");
    let node = fleet.node(id(1)).unwrap();
    assert_eq!(node.state(&pin.root).unwrap(), Some(State::Deleting));
    assert!(node.erased(&pin.root).unwrap().is_none());
    assert!(matches!(read_back(node, &other, 1000), Err(Error::Stale)));

    std::fs::remove_dir(&object).unwrap();
    assert!(fleet.status(&other.root).unwrap().satisfied());
    assert!(node.erased(&pin.root).unwrap().is_some());
}

#[test]
fn a_diverged_authority_cannot_bring_an_erased_object_back() {
    let lab = Lab::new(&["a"]);
    let data = bytes(1000, 25);
    let pin = pin_of(&data);
    let source = Shared::new(CANON, &[&data]);
    let clock = || lab.now.get();
    let mut fleet = build(&lab, &lab.policy, &clock, 1, &source);
    lab.policy.pin(pin, 1).unwrap();
    let _ = fleet.reconcile(&pin.root).unwrap();
    lab.policy.delete(&pin.root).unwrap();
    assert!(fleet.renew().is_empty());
    let node = fleet.detach(id(1)).unwrap();

    // A backup that lost the deletion and then moved past the node's epoch.
    let path = lab.tmp.path().join("diverged.db");
    let other = PolicyStore::create(path, AUTHORITY, policy_limits()).unwrap();
    other.approve(id(1), Kind::Node, "a").unwrap();
    other.approve(CANON, Kind::Source, "canonical").unwrap();
    other.pin(pin, 1).unwrap();
    for n in 50..60 {
        other.approve(id(n), Kind::Node, "z").unwrap();
    }
    let mut fleet = Fleet::new(&other, &clock, fleet_limits()).unwrap();
    fleet.attach(node).unwrap();
    fleet.add_source(source.boxed()).unwrap();
    let out = fleet.reconcile(&pin.root).unwrap();
    assert!(!out.coverage.satisfied());
    assert!(matches!(out.failures[0].error, Error::Deleted));
}

#[test]
fn many_tombstones_apply_in_pages() {
    let lab = Lab::new(&["a"]);
    let all: Vec<_> = (0..150).map(|i| bytes(100, 1000 + i)).collect();
    let source = Shared::new(CANON, &all.iter().map(Vec::as_slice).collect::<Vec<_>>());
    let clock = || lab.now.get();
    let mut fleet = build(&lab, &lab.policy, &clock, 1, &source);
    for data in &all {
        lab.policy.pin(pin_of(data), 1).unwrap();
        let _ = fleet.reconcile(&pin_of(data).root).unwrap();
    }
    let node = fleet.detach(id(1)).unwrap();
    for data in &all[1..] {
        lab.policy.delete(&pin_of(data).root).unwrap();
    }
    node.renew(&lab.policy, 1000).unwrap();
    assert_eq!(files(&lab.dir(1)).len(), 2);
    assert_eq!(node.epoch().unwrap(), lab.policy.epoch().unwrap());
    assert_eq!(lab.policy.live_after(None, 9).unwrap(), [pin_of(&all[0])]);
}

#[test]
fn deletion_during_a_fill_stops_it_and_leaves_nothing() {
    let lab = Rc::new(Lab::new(&["a"]));
    let data = bytes(400_000, 16);
    let pin = pin_of(&data);
    let source = Shared::new(CANON, &[&data]);
    let other = lab.clone();
    *source.0.before.borrow_mut() = Some(Box::new(move |call| {
        if call == 3 {
            other.policy.delete(&pin.root).unwrap();
        }
    }));
    let clock = || lab.now.get();
    let fleet = build(&lab, &lab.policy, &clock, 1, &source);
    lab.policy.pin(pin, 1).unwrap();
    assert!(matches!(fleet.reconcile(&pin.root), Err(Error::Deleted)));
    assert_eq!(source.calls(), 3);
    assert_eq!(files(&lab.dir(1)), Vec::<String>::new());
    assert_eq!(fleet.node(id(1)).unwrap().usage().unwrap().charged, 0);
}

#[test]
fn an_older_or_foreign_authority_is_refused() {
    let lab = Lab::new(&["a"]);
    let node = lab.create(1);
    node.renew(&lab.policy, 1000).unwrap();
    let seen = node.epoch().unwrap();

    let make = |name: &str, authority| {
        let p = PolicyStore::create(lab.tmp.path().join(name), authority, policy_limits()).unwrap();
        p.approve(id(1), Kind::Node, "a").unwrap();
        p
    };
    // The same history restored from an earlier backup.
    let old = make("old.db", AUTHORITY);
    assert!(old.epoch().unwrap() < seen);
    assert!(matches!(
        node.renew(&old, 1000),
        Err(Error::RolledBack { .. })
    ));
    let foreign = make("foreign.db", AuthorityId([8; 32]));
    assert!(matches!(
        node.renew(&foreign, 1000),
        Err(Error::WrongAuthority)
    ));
    let pin = pin_of(b"x");
    let at = Interval { start: 0, end: 1 };
    assert!(matches!(
        node.proof_body(&pin, at, 1000),
        Err(Error::NotHeld)
    ));
    assert_eq!(node.epoch().unwrap(), seen);
}

#[test]
fn quota_and_disk_pressure_refuse_before_any_byte_moves() {
    let lab = Lab::new(&["a"]);
    let (first, second) = (bytes(100_000, 17), bytes(100_000, 18));
    let (p1, p2) = (pin_of(&first), pin_of(&second));
    let source = Shared::new(CANON, &[&first, &second]);
    let clock = || lab.now.get();
    let one = footprint(100_000).unwrap();
    let tight = NodeConfig {
        quota_bytes: 2 * one - 1,
        min_free_bytes: 0,
    };
    let mut fleet = Fleet::new(&lab.policy, &clock, fleet_limits()).unwrap();
    fleet.add_source(source.boxed()).unwrap();
    fleet
        .attach(Node::create(lab.dir(1), id(1), AUTHORITY, tight).unwrap())
        .unwrap();
    for p in [p1, p2] {
        lab.policy.pin(p, 1).unwrap();
    }
    assert!(fleet.reconcile(&p1.root).unwrap().coverage.satisfied());
    let calls = source.calls();
    let out = fleet.reconcile(&p2.root).unwrap();
    assert!(!out.coverage.satisfied());
    assert!(matches!(out.failures[0].error, Error::Quota { .. }));
    assert_eq!(source.calls(), calls);

    // Room by quota, none on the disk.
    drop(fleet.detach(id(1)));
    let full = NodeConfig {
        quota_bytes: 1 << 40,
        min_free_bytes: u64::MAX,
    };
    fleet
        .attach(Node::open(lab.dir(1), id(1), full).unwrap())
        .unwrap();
    let out = fleet.reconcile(&p2.root).unwrap();
    assert!(matches!(out.failures[0].error, Error::DiskPressure { .. }));
    assert_eq!(source.calls(), calls);
    // Existing copies are never evicted to make room.
    assert!(fleet.status(&p1.root).unwrap().satisfied());

    // Deleting the first makes room for the second.
    drop(fleet.detach(id(1)));
    fleet
        .attach(Node::open(lab.dir(1), id(1), tight).unwrap())
        .unwrap();
    lab.policy.delete(&p1.root).unwrap();
    assert!(fleet.reconcile(&p2.root).unwrap().coverage.satisfied());
}

#[test]
fn a_full_node_passes_the_copy_to_its_neighbour() {
    let lab = Lab::new(&["a", "a"]);
    let data = bytes(100_000, 19);
    let pin = pin_of(&data);
    let source = Shared::new(CANON, &[&data]);
    let clock = || lab.now.get();
    let mut fleet = Fleet::new(&lab.policy, &clock, fleet_limits()).unwrap();
    fleet.add_source(source.boxed()).unwrap();
    // More free quota, so it is asked first, and no disk.
    let config = NodeConfig {
        quota_bytes: 1 << 50,
        min_free_bytes: u64::MAX,
    };
    fleet
        .attach(Node::create(lab.dir(1), id(1), AUTHORITY, config).unwrap())
        .unwrap();
    fleet.attach(lab.create(2)).unwrap();
    lab.policy.pin(pin, 1).unwrap();
    let out = fleet.reconcile(&pin.root).unwrap();
    assert!(out.coverage.satisfied());
    assert_eq!(out.stored[0].node, id(2));
    assert_eq!(out.failures[0].node, id(1));
}

#[test]
fn policy_admission_limits_hold() {
    let tmp = tempfile::tempdir().unwrap();
    let limits = PolicyLimits {
        max_object_bytes: 100,
        max_objects: 2,
        max_pinned_bytes: 250,
    };
    let path = tmp.path().join("p.db");
    let p = PolicyStore::create(&path, AUTHORITY, limits).unwrap();
    let pin = |n: u8, len| Pin { root: [n; 32], len };
    assert!(matches!(p.pin(pin(1, 1), 1), Err(Error::TooFewDomains)));
    p.approve(id(1), Kind::Node, "a").unwrap();
    p.approve(id(2), Kind::Node, "b").unwrap();
    assert!(matches!(
        p.approve(id(1), Kind::Node, "b"),
        Err(Error::Invalid(_))
    ));
    for bad in ["", "A", "a ", "a/b"] {
        assert!(matches!(
            p.approve(id(3), Kind::Node, bad),
            Err(Error::Invalid(_))
        ));
    }
    assert!(matches!(p.pin(pin(1, 101), 1), Err(Error::TooLarge)));
    let epoch = p.pin(pin(1, 100), 2).unwrap();
    assert_eq!(p.pin(pin(1, 100), 2).unwrap(), epoch, "idempotent");
    assert!(matches!(p.pin(pin(1, 99), 2), Err(Error::LengthConflict)));
    assert!(matches!(
        p.pin(pin(2, 60), 1),
        Err(Error::Quota {
            needed: 60,
            available: 50
        })
    ));
    p.pin(pin(1, 100), 1).unwrap();
    p.pin(pin(2, 60), 1).unwrap();
    assert!(matches!(p.pin(pin(3, 1), 1), Err(Error::TooMany)));
    assert!(matches!(p.delete(&[9; 32]), Err(Error::NotPinned)));
    p.delete(&[1; 32]).unwrap();

    let epoch = p.epoch().unwrap();
    drop(p);
    let p = PolicyStore::open(&path, limits).unwrap();
    assert_eq!(p.epoch().unwrap(), epoch);
    assert_eq!(p.object(&[1; 32]).unwrap(), ObjectRule::Deleted);
    assert_eq!(
        p.object(&[2; 32]).unwrap(),
        ObjectRule::Live { len: 60, copies: 1 }
    );
    p.pin(pin(3, 1), 1).unwrap();
}

#[test]
fn an_exhausted_wire_budget_resumes_in_the_next_call() {
    let lab = Lab::new(&["a"]);
    let data = bytes(400_000, 20);
    let pin = pin_of(&data);
    let source = Shared::new(CANON, &[&data]);
    let clock = || lab.now.get();
    let limits = FleetLimits {
        wire_bytes: 3 * WINDOW,
        ..fleet_limits()
    };
    let mut fleet = Fleet::new(&lab.policy, &clock, limits).unwrap();
    fleet.attach(lab.create(1)).unwrap();
    fleet.add_source(source.boxed()).unwrap();
    lab.policy.pin(pin, 1).unwrap();
    let mut rounds = 0;
    loop {
        let out = fleet.reconcile(&pin.root).unwrap();
        assert!(out.wire_bytes <= limits.wire_bytes);
        rounds += 1;
        if out.coverage.satisfied() {
            break;
        }
        assert!(matches!(out.failures[0].error, Error::Budget(_)));
        assert!(rounds < 10);
    }
    assert_eq!(source.calls(), 7, "each window was fetched once");
    assert_eq!(std::fs::read(lab.object(1, &pin)).unwrap(), data);
}

#[test]
fn an_unfinished_fill_is_dropped_once_its_domain_is_served() {
    let lab = Lab::new(&["a", "a"]);
    let data = bytes(400_000, 21);
    let pin = pin_of(&data);
    let source = Shared::new(CANON, &[&data]);
    let cut = Rc::new(Cell::new(true));
    let (flag, memory) = (cut.clone(), Rc::downgrade(&source.0));
    *source.0.before.borrow_mut() = Some(Box::new(move |call| {
        if call == 3 && flag.get() {
            memory.upgrade().unwrap().fault.set(Fault::Down);
        }
    }));
    let clock = || lab.now.get();
    let mut fleet = build(&lab, &lab.policy, &clock, 1, &source);
    lab.policy.pin(pin, 1).unwrap();
    assert!(!fleet.reconcile(&pin.root).unwrap().coverage.satisfied());
    let partial = fleet.detach(id(1)).unwrap();
    assert_eq!(partial.state(&pin.root).unwrap(), Some(State::Filling));

    cut.set(false);
    source.0.fault.set(Fault::None);
    fleet.attach(lab.create(2)).unwrap();
    assert!(fleet.reconcile(&pin.root).unwrap().coverage.satisfied());
    fleet.attach(partial).unwrap();
    assert!(fleet.reconcile(&pin.root).unwrap().coverage.satisfied());
    let node = fleet.node(id(1)).unwrap();
    assert_eq!(node.usage().unwrap().charged, 0);
    assert_eq!(files(&lab.dir(1)), Vec::<String>::new());
}

#[test]
fn scrub_continues_where_the_last_pass_stopped() {
    let lab = Lab::new(&["a"]);
    let all: Vec<_> = (0..5).map(|i| bytes(20_000, 50 + i)).collect();
    let source = Shared::new(CANON, &all.iter().map(Vec::as_slice).collect::<Vec<_>>());
    let clock = || lab.now.get();
    let fleet = build(&lab, &lab.policy, &clock, 1, &source);
    for d in &all {
        lab.policy.pin(pin_of(d), 1).unwrap();
        let _ = fleet.reconcile(&pin_of(d).root).unwrap();
    }
    flip(&lab.object(1, &pin_of(&all[4])), 5);
    let node = fleet.node(id(1)).unwrap();
    let first = node.scrub(100, 40_000).unwrap();
    assert_eq!((first.objects, first.complete), (2, false));
    let second = node.scrub(2, u64::MAX).unwrap();
    assert_eq!((second.objects, second.damaged.len()), (2, 0));
    let third = node.scrub(1, u64::MAX).unwrap();
    assert_eq!(third.damaged, [pin_of(&all[4]).root]);
}

/// Real disk exhaustion. Point the variable at a small, otherwise empty
/// filesystem. Unlike the other tests this one crosses devices.
#[test]
#[ignore = "needs MJ_REPLICA_SMALL_FS"]
fn a_disk_that_fills_mid_copy_yields_no_receipt_and_recovers() {
    let small = std::path::PathBuf::from(std::env::var_os("MJ_REPLICA_SMALL_FS").unwrap());
    let lab = Lab::new(&["a", "b"]);
    let data = bytes(2 << 20, 22);
    let pin = pin_of(&data);
    let source = Shared::new(CANON, &[&data]);
    let clock = || lab.now.get();
    let mut fleet = Fleet::new(&lab.policy, &clock, fleet_limits()).unwrap();
    fleet.add_source(source.boxed()).unwrap();
    let dir = small.join("node");
    fleet
        .attach(Node::create(&dir, id(1), AUTHORITY, roomy()).unwrap())
        .unwrap();
    fleet.attach(lab.create(2)).unwrap();
    lab.policy.pin(pin, 2).unwrap();

    // Another writer takes the space after admission passed.
    let ballast = small.join("ballast");
    let path = ballast.clone();
    *source.0.before.borrow_mut() = Some(Box::new(move |_| {
        use std::io::Write;
        if !path.exists() {
            let mut f = std::fs::File::create(&path).unwrap();
            while f.write_all(&[1; 65_536]).is_ok() {}
        }
    }));
    let out = fleet.reconcile(&pin.root).unwrap();
    assert_eq!(out.coverage.domains.len(), 1, "{:?}", out.failures);
    assert!(
        out.failures.iter().any(|f| f.node == id(1)),
        "{:?}",
        out.failures
    );
    *source.0.before.borrow_mut() = None;
    std::fs::remove_file(ballast).unwrap();
    let out = fleet.reconcile(&pin.root).unwrap();
    assert!(out.coverage.satisfied(), "{:?}", out.failures);
    assert_eq!(out.coverage.devices, 2);
    drop(fleet);
    std::fs::remove_dir_all(dir).unwrap();
}
