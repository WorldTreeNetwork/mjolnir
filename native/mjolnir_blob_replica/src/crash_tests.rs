// SPDX-License-Identifier: AGPL-3.0-or-later

//! Kill a child process at each step, then continue in this one. An abort keeps
//! the page cache, so this covers process death and not power loss.

use std::io::{Cursor, Read};
use std::path::Path;
use std::process::Command;

use mjolnir_blob_transfer::{Interval, Pin, GROUP};

use crate::step::{arm, Step};
use crate::*;

const DIR: &str = "MJ_REPLICA_CRASH_DIR";
const STEP: &str = "MJ_REPLICA_CRASH_STEP";
const AUTHORITY: AuthorityId = AuthorityId([1; 32]);
const NODE: MemberId = MemberId([1; 32]);
const SOURCE: MemberId = MemberId([2; 32]);
const LEN: usize = 100_000;
const FILL: [Step; 5] = [
    Step::Reserved,
    Step::WindowStored,
    Step::Published,
    Step::IndexRenamed,
    Step::Sealed,
];
const ERASE: [Step; 3] = [Step::DeleteMarked, Step::ObjectUnlinked, Step::Erased];

fn data() -> Vec<u8> {
    (0..LEN).map(|i| (i * i / 7 % 251) as u8).collect()
}

fn pin() -> Pin {
    Pin {
        root: *blake3::hash(&data()).as_bytes(),
        len: LEN as u64,
    }
}

const CONFIG: NodeConfig = NodeConfig {
    quota_bytes: 1 << 20,
    min_free_bytes: 0,
};
const LIMITS: PolicyLimits = PolicyLimits {
    max_object_bytes: 1 << 20,
    max_objects: 10,
    max_pinned_bytes: 1 << 20,
};

/// A second node's worth of proof bodies without a second node.
struct Canonical;

impl Source for Canonical {
    fn id(&self) -> MemberId {
        SOURCE
    }
    fn proof_body<'a>(
        &'a self,
        pin: &Pin,
        at: Interval,
    ) -> Result<Box<dyn Read + 'a>, SourceError> {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("o"), data()).unwrap();
        let object = std::fs::File::open(dir.path().join("o")).unwrap();
        let index = std::fs::File::create(dir.path().join("i")).unwrap();
        assert!(proof::build(&object, pin, &index).unwrap());
        let object = std::fs::File::open(dir.path().join("o")).unwrap();
        let index = std::fs::File::open(dir.path().join("i")).unwrap();
        let body = proof::body(&object, &index, pin, at).unwrap().unwrap();
        Ok(Box::new(Cursor::new(body)))
    }
}

fn setup(dir: &Path) {
    let policy = PolicyStore::create(dir.join("policy.db"), AUTHORITY, LIMITS).unwrap();
    policy.approve(NODE, Kind::Node, "a").unwrap();
    policy.approve(SOURCE, Kind::Source, "s").unwrap();
    policy.pin(pin(), 1).unwrap();
    drop(Node::create(dir.join("node"), NODE, AUTHORITY, CONFIG).unwrap());
}

/// One reconcile over whatever the directory holds. `Err` once deleted.
fn run(dir: &Path) -> Result<Outcome, Error> {
    let policy = PolicyStore::open(dir.join("policy.db"), LIMITS).unwrap();
    let clock = || 0;
    let limits = FleetLimits {
        window_bytes: GROUP,
        ..FleetLimits::default()
    };
    let mut fleet = Fleet::new(&policy, &clock, limits).unwrap();
    fleet.attach(open(dir)).unwrap();
    fleet.add_source(Box::new(Canonical)).unwrap();
    fleet.reconcile(&pin().root)
}

fn open(dir: &Path) -> Node {
    Node::open(dir.join("node"), NODE, CONFIG).unwrap()
}

/// Entry point of the child. Does nothing in a normal test run.
#[test]
fn child() {
    let (Some(dir), Ok(step)) = (std::env::var_os(DIR), std::env::var(STEP)) else {
        return;
    };
    let all = FILL.into_iter().chain(ERASE).chain([Step::WindowHealed]);
    arm(all.into_iter().find(|s| format!("{s:?}") == step).unwrap());
    let _ = run(Path::new(&dir));
}

fn crash(dir: &Path, step: Step) {
    use std::os::unix::process::ExitStatusExt;
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "crash_tests::child", "--test-threads=1"])
        .env(DIR, dir)
        .env(STEP, format!("{step:?}"))
        .output()
        .unwrap();
    // SIGABRT. An exit would mean the step was never reached.
    assert_eq!(out.status.signal(), Some(6), "{step:?}: {out:?}");
}

fn node_files(dir: &Path) -> usize {
    ["blob/b3", "proof/b3"]
        .iter()
        .map(|d| std::fs::read_dir(dir.join("node").join(d)).unwrap().count())
        .sum()
}

#[test]
fn a_fill_killed_at_any_step_has_no_early_receipt_and_completes() {
    for step in FILL {
        let tmp = tempfile::tempdir().unwrap();
        setup(tmp.path());
        crash(tmp.path(), step);
        let node = open(tmp.path());
        let receipt = node.receipt(&pin().root).unwrap();
        assert_eq!(receipt.is_some(), step == Step::Sealed, "{step:?}");
        // The reservation outlives the process, so quota cannot be oversold.
        assert_eq!(
            node.usage().unwrap().charged,
            footprint(LEN as u64).unwrap(),
            "{step:?}"
        );
        drop(node);

        let out = run(tmp.path()).unwrap();
        assert!(out.coverage.satisfied(), "{step:?}: {:?}", out.failures);
        match step {
            Step::WindowStored => assert!(out.wire_bytes < LEN as u64, "resumes"),
            Step::Reserved => {}
            _ => assert_eq!(out.wire_bytes, 0, "{step:?}: nothing to fetch"),
        }
        assert_eq!(node_files(tmp.path()), 2, "{step:?}");
        let report = open(tmp.path()).scrub(9, u64::MAX).unwrap();
        assert!(report.objects == 1 && report.damaged.is_empty());
    }
}

#[test]
fn an_erase_killed_at_any_step_finishes_and_stays_final() {
    for step in ERASE {
        let tmp = tempfile::tempdir().unwrap();
        setup(tmp.path());
        assert!(run(tmp.path()).unwrap().coverage.satisfied());
        let policy = PolicyStore::open(tmp.path().join("policy.db"), LIMITS).unwrap();
        policy.delete(&pin().root).unwrap();
        drop(policy);
        crash(tmp.path(), step);

        // Opening is enough. No authority is needed to finish what it ordered.
        let node = open(tmp.path());
        assert_eq!(node.state(&pin().root).unwrap(), None, "{step:?}");
        assert!(node.erased(&pin().root).unwrap().is_some(), "{step:?}");
        assert_eq!(node_files(tmp.path()), 0, "{step:?}");
        drop(node);
        assert!(matches!(run(tmp.path()), Err(Error::Deleted)));
    }
}

#[test]
fn a_repair_killed_between_windows_keeps_what_it_fixed() {
    let tmp = tempfile::tempdir().unwrap();
    setup(tmp.path());
    assert!(run(tmp.path()).unwrap().coverage.satisfied());
    let object = tmp
        .path()
        .join("node/blob/b3")
        .join(bs58::encode(pin().root).into_string());
    let mut bad = data();
    bad[0] ^= 1;
    bad[LEN - 1] ^= 1;
    std::fs::write(&object, bad).unwrap();
    assert_eq!(
        open(tmp.path()).scrub(9, u64::MAX).unwrap().damaged.len(),
        1
    );

    crash(tmp.path(), Step::WindowHealed);
    assert_eq!(open(tmp.path()).receipt(&pin().root).unwrap(), None);
    let out = run(tmp.path()).unwrap();
    assert!(out.coverage.satisfied());
    assert!(out.wire_bytes < 2 * GROUP, "only the second bad window");
    assert_eq!(std::fs::read(object).unwrap(), data());
}
