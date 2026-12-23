//! Faults that need a hook under the file operations.

#[path = "../tests/support/mod.rs"]
mod support;

use std::io::Cursor;
use std::path::Path;
use std::process::Command;

use mjolnir_blob_transfer::GROUP;

use crate::disk::{Disk, Fault, Step};
use crate::{verify_file, Options, Recovery, SinkError, SparseSink};
use support::{Object, Temp};

const ENOSPC: i32 = 28;
const EIO: i32 = 5;

fn open(path: &Path, o: &Object, disk: &Disk) -> Result<(SparseSink, Recovery), SinkError> {
    // The undo log holds duplicate handles, which would keep the old lock.
    disk.power_cut(|_| false);
    SparseSink::open_on(path, o.pin(), Options::default(), disk.clone())
}

fn fetch(s: &SparseSink, o: &Object, a: u64, b: u64) -> Result<(), SinkError> {
    s.receive(a, b, Cursor::new(o.body(a, b))).map(|_| ())
}

fn missing(s: &SparseSink, o: &Object) -> Vec<(u64, u64)> {
    let page = s.missing(0, o.len, 1000).unwrap();
    page.extents.iter().map(|e| (e.start, e.end)).collect()
}

/// Everything the sink calls verified must equal the object.
fn check_claims(s: &SparseSink, o: &Object) {
    for g in 0..o.groups() {
        let (a, b) = (g * GROUP, ((g + 1) * GROUP).min(o.len));
        if s.missing(a, b, 1).unwrap().extents.is_empty() {
            let mut out = Vec::new();
            s.read_range(a, b, &mut out).unwrap();
            assert_eq!(out, o.bytes(a, b));
        }
    }
}

#[test]
fn data_is_synced_before_records_and_rename_comes_last() {
    let t = Temp::new();
    let o = Object::new(2 * GROUP, 1);
    let disk = Disk::default();
    let (s, _) = open(&t.join("out"), &o, &disk).unwrap();
    disk.take_trace();
    fetch(&s, &o, 0, o.len).unwrap();
    use Step::*;
    assert_eq!(
        disk.take_trace(),
        [DataWrite, DataSync, JournalWrite, JournalSync]
    );
    s.publish().unwrap();
    assert_eq!(
        disk.take_trace(),
        [PartSync, Rename, DirSync, JournalUnlink]
    );
}

#[test]
fn a_failed_step_confirms_nothing_and_can_be_retried() {
    let o = Object::new(8 * GROUP, 2);
    for errno in [ENOSPC, EIO] {
        for (step, fault) in [
            (Step::DataWrite, Fault::Error(errno)),
            (Step::DataWrite, Fault::Torn(errno)),
            (Step::DataSync, Fault::Error(errno)),
            (Step::JournalWrite, Fault::Error(errno)),
            (Step::JournalWrite, Fault::Torn(errno)),
            (Step::JournalSync, Fault::Error(errno)),
        ] {
            let t = Temp::new();
            let dest = t.join("out");
            let disk = Disk::default();
            let (s, _) = open(&dest, &o, &disk).unwrap();
            fetch(&s, &o, 0, 2 * GROUP).unwrap();
            disk.arm(step, 0, fault);
            // Overlaps the good window, which has to survive.
            let e = fetch(&s, &o, GROUP, 6 * GROUP).unwrap_err();
            match e {
                SinkError::Io(_, e) => assert_eq!(e.raw_os_error(), Some(errno)),
                e => panic!("{e}"),
            }
            assert_eq!(missing(&s, &o), [(2 * GROUP, o.len)], "{step:?}");
            check_claims(&s, &o);
            drop(s);
            let (s, r) = open(&dest, &o, &disk).unwrap();
            assert_eq!((r.verified, r.discarded), (2 * GROUP, 0), "{step:?}");
            fetch(&s, &o, 2 * GROUP, o.len).unwrap();
            s.publish().unwrap();
            assert!(verify_file(&dest, o.pin()).unwrap());
        }
    }
}

#[test]
fn a_failed_rollback_still_makes_no_false_claim() {
    for keep in [Fault::Error(EIO), Fault::Torn(EIO)] {
        let t = Temp::new();
        let dest = t.join("out");
        let o = Object::new(8 * GROUP, 3);
        let disk = Disk::default();
        let (s, _) = open(&dest, &o, &disk).unwrap();
        disk.arm(Step::JournalWrite, 0, Fault::Torn(ENOSPC));
        disk.arm(Step::JournalWrite, 0, keep);
        assert!(fetch(&s, &o, 0, o.len).is_err());
        drop(s);
        let (s, _) = open(&dest, &o, &disk).unwrap();
        check_claims(&s, &o);
        for (a, b) in missing(&s, &o) {
            fetch(&s, &o, a, b).unwrap();
        }
        s.publish().unwrap();
    }
}

#[test]
fn open_and_publish_faults() {
    let o = Object::new(3 * GROUP, 4);
    for step in [
        Step::HeaderWrite,
        Step::HeaderSync,
        Step::PartSync,
        Step::DirSync,
    ] {
        let t = Temp::new();
        let disk = Disk::default();
        disk.arm(step, 0, Fault::Torn(ENOSPC));
        assert!(open(&t.join("out"), &o, &disk).is_err(), "{step:?}");
        let (s, _) = open(&t.join("out"), &o, &disk).unwrap();
        fetch(&s, &o, 0, o.len).unwrap();
        s.publish().unwrap();
    }
    for step in [Step::PartSync, Step::Rename] {
        let t = Temp::new();
        let disk = Disk::default();
        let (s, _) = open(&t.join("out"), &o, &disk).unwrap();
        fetch(&s, &o, 0, o.len).unwrap();
        disk.arm(step, 0, Fault::Error(EIO));
        assert!(matches!(s.publish(), Err(SinkError::Io(..))));
        assert!(!t.join("out").exists());
        s.publish().unwrap();
    }
    let t = Temp::new();
    let disk = Disk::default();
    let (s, _) = open(&t.join("out"), &o, &disk).unwrap();
    fetch(&s, &o, 0, o.len).unwrap();
    disk.arm(Step::DirSync, 0, Fault::Error(EIO));
    assert!(matches!(
        s.publish(),
        Err(SinkError::PublishedNotDurable(_))
    ));
    assert!(verify_file(t.join("out"), o.pin()).unwrap());
    drop(s);
    // The next attempt reports the file and removes the stale journal.
    assert!(matches!(
        open(&t.join("out"), &o, &disk),
        Err(SinkError::DestinationExists)
    ));
    assert_eq!(t.names(), ["out"]);
}

/// Cut power at every step of a second commit, losing every subset of the
/// writes that were not synced. The first commit had returned `Ok`.
#[test]
fn power_cut_keeps_confirmed_windows() {
    let o = Object::new(8 * GROUP, 5);
    let steps = [
        (Step::DataWrite, Fault::Torn(EIO)),
        (Step::DataSync, Fault::Error(EIO)),
        (Step::JournalWrite, Fault::Torn(EIO)),
        (Step::JournalSync, Fault::Error(EIO)),
    ];
    for (step, fault) in steps {
        // Bit i set: unsynced write i is lost. The rollback is write 1 or 2.
        for lost in 0..8usize {
            let t = Temp::new();
            let dest = t.join("out");
            let disk = Disk::default();
            let (s, _) = open(&dest, &o, &disk).unwrap();
            fetch(&s, &o, 0, 3 * GROUP).unwrap();
            disk.arm(step, 0, fault);
            assert!(fetch(&s, &o, 3 * GROUP, o.len).is_err());
            drop(s);
            disk.power_cut(|i| lost >> i & 1 == 1);
            let (s, r) = open(&dest, &o, &disk).unwrap();
            assert!(r.verified >= 3 * GROUP, "{step:?} {lost}");
            let first = s.missing(0, 3 * GROUP, 1).unwrap();
            assert!(first.extents.is_empty(), "{step:?} {lost}");
            check_claims(&s, &o);
            for (a, b) in missing(&s, &o) {
                fetch(&s, &o, a, b).unwrap();
            }
            s.publish().unwrap();
        }
    }
}

const CHILD: &str = "MJ_SINK_CRASH_CHILD";
const CRASHES: [Step; 8] = [
    Step::HeaderWrite,
    Step::DataWrite,
    Step::DataSync,
    Step::JournalWrite,
    Step::JournalSync,
    Step::Rename,
    Step::DirSync,
    Step::JournalUnlink,
];

/// Not a test on its own: the process that `killed_process` kills.
#[test]
fn crash_child() {
    let Ok(job) = std::env::var(CHILD) else {
        return;
    };
    let (step, dest) = job.split_once(':').unwrap();
    let step = CRASHES[step.parse::<usize>().unwrap()];
    let o = Object::new(8 * GROUP, 6);
    let disk = Disk::default();
    if step == Step::HeaderWrite {
        disk.arm(step, 0, Fault::Abort);
    }
    let (s, _) = open(Path::new(dest), &o, &disk).unwrap();
    fetch(&s, &o, 0, 3 * GROUP).unwrap();
    disk.arm(step, 0, Fault::Abort);
    fetch(&s, &o, 3 * GROUP, o.len).unwrap();
    let _ = s.publish();
    unreachable!("fault did not fire");
}

#[test]
fn killed_process() {
    let o = Object::new(8 * GROUP, 6);
    for (i, step) in CRASHES.iter().enumerate() {
        let t = Temp::new();
        let dest = t.join("out");
        let run = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tests::crash_child"])
            .env(CHILD, format!("{i}:{}", dest.display()))
            .output()
            .unwrap();
        use std::os::unix::process::ExitStatusExt;
        // SIGABRT, not a panic's exit code.
        assert_eq!(run.status.signal(), Some(6), "{step:?}: {run:?}");

        let disk = Disk::default();
        if matches!(step, Step::DirSync | Step::JournalUnlink) {
            // Past the rename: complete, and only the journal is left over.
            assert!(verify_file(&dest, o.pin()).unwrap());
            assert!(matches!(
                open(&dest, &o, &disk),
                Err(SinkError::DestinationExists)
            ));
            assert_eq!(t.names(), ["out"]);
            continue;
        }
        assert!(!dest.exists(), "{step:?}");
        let (s, r) = open(&dest, &o, &disk).unwrap();
        // A process kill keeps the page cache, so a torn record write leaves
        // whole records for bytes that were already synced.
        let want = match step {
            Step::HeaderWrite => 0..=0,
            Step::DataWrite | Step::DataSync => 3..=3,
            Step::JournalWrite => 3..=7,
            _ => 8..=8,
        };
        assert!(want.contains(&(r.verified / GROUP)), "{step:?} {r:?}");
        check_claims(&s, &o);
        for (a, b) in missing(&s, &o) {
            fetch(&s, &o, a, b).unwrap();
        }
        s.publish().unwrap();
        assert!(verify_file(&dest, o.pin()).unwrap());
    }
}

/// The link fallback can stop with both names on one inode.
#[test]
fn interrupted_link_publish_is_tidied() {
    let t = Temp::new();
    let o = Object::new(GROUP, 7);
    let disk = Disk::default();
    let (s, _) = open(&t.join("out"), &o, &disk).unwrap();
    fetch(&s, &o, 0, o.len).unwrap();
    drop(s);
    std::fs::hard_link(t.working(".part"), t.join("out")).unwrap();
    assert!(matches!(
        open(&t.join("out"), &o, &disk),
        Err(SinkError::DestinationExists)
    ));
    assert_eq!(t.names(), ["out"]);
    assert!(verify_file(t.join("out"), o.pin()).unwrap());
}
