// SPDX-License-Identifier: AGPL-3.0-or-later
//! The durable single-host journal: fencing, restarts, damage and recovery.

mod common;

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Barrier};

use common::*;
use mjolnir_blob_catalog::*;
use mjolnir_blob_publication::*;
use rusqlite::Connection;

struct Host {
    dir: tempfile::TempDir,
}

impl Host {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        for part in ["journal", "state"] {
            std::fs::create_dir(dir.path().join(part)).unwrap();
        }
        Self { dir }
    }

    fn path(&self, part: &str) -> PathBuf {
        self.dir.path().join(part)
    }

    fn fresh(&self, part: &str) -> PathBuf {
        let path = self.path(part);
        std::fs::create_dir(&path).unwrap();
        path
    }

    fn provision(&self) -> Sequencer {
        Sequencer::provision(&self.path("journal"), ns()).unwrap()
    }

    fn open(&self) -> Sequencer {
        Sequencer::open(&self.path("journal"), ns()).unwrap()
    }

    fn catalog(&self, store: Arc<Sequencer>, state: &str) -> Catalog {
        Catalog::open(config(&self.path(state), store, || NOW)).unwrap()
    }
}

fn commit(index: u64) -> String {
    commit_key(ns(), index)
}

fn attested(frontier: Frontier) -> CurrentFrontier {
    CurrentFrontier::attested(frontier)
}

/// Authority, one release and its head, through a catalog.
fn publish(catalog: &Catalog) -> (Signed<Release>, Signed<Head>) {
    catalog.reconcile().unwrap();
    catalog.commit(authority().envelope()).unwrap();
    upload(catalog, "image", 1, NOW).unwrap();
    let a = release("image", 1, &[1]);
    let head = first_head(&a);
    catalog.commit(a.envelope()).unwrap();
    catalog.commit(head.envelope()).unwrap();
    (a, head)
}

// --- the store contract ----------------------------------------------------------

#[test]
fn creates_are_fenced_and_never_replace() {
    let host = Host::new();
    let s = host.provision();
    let nobody = WriterEpoch(0);
    let first = s.claim_writer(None).unwrap();
    assert_eq!(s.create(nobody, &commit(1), b"a"), Err(StoreError::Fenced));
    assert_eq!(s.read(&commit(1), 9), Ok(None));
    assert_eq!(s.create(first, &commit(1), b"a"), Ok(Created::New));
    assert_eq!(s.create(first, &commit(1), b"b"), Ok(Created::Exists));
    assert_eq!(s.read(&commit(1), 9), Ok(Some(b"a".to_vec())));

    let second = s.claim_writer(Some(first)).unwrap();
    assert!(second > first);
    assert_eq!(s.claim_writer(Some(first)), Err(StoreError::Fenced));
    // Fenced even where the key exists, and for an epoch not given out yet.
    let later = WriterEpoch(second.0 + 1);
    for stale in [first, later] {
        assert_eq!(s.create(stale, &commit(1), b"a"), Err(StoreError::Fenced));
        assert_eq!(s.create(stale, &commit(2), b"c"), Err(StoreError::Fenced));
    }
    assert_eq!(s.read(&commit(2), 9), Ok(None));

    drop(s);
    let s = host.open();
    assert_eq!(s.create(first, &commit(2), b"c"), Err(StoreError::Fenced));
    assert!(s.claim_writer(None).unwrap() > second);
    assert_eq!(s.read(&commit(1), 9), Ok(Some(b"a".to_vec())));
}

#[test]
fn only_bounded_keys_of_this_namespace_are_accepted() {
    let host = Host::new();
    let s = host.provision();
    let epoch = s.claim_writer(None).unwrap();
    let other = NamespaceId::from_bytes([9; 32]);
    let envelope = envelope_key(ns(), root(1));
    let refused = Err(StoreError::NotWritten);
    for key in [
        String::new(),
        commit_key(other, 1),
        envelope_key(other, root(1)),
        commit_prefix(ns()),
        commit(1).to_uppercase(),
        format!("{}1", commit(1)),
        format!("{}x", &commit(1)[..commit(1).len() - 1]),
        format!("{envelope}/x"),
        envelope[..envelope.len() - 1].to_owned(),
    ] {
        assert_eq!(s.create(epoch, &key, b"a"), refused, "{key}");
        assert_eq!(s.read(&key, 9), Err(StoreError::NotWritten), "{key}");
    }
    let long = vec![0; MAX_MARKER_BYTES + 1];
    assert_eq!(s.create(epoch, &commit(1), &long), refused);
    let long = vec![0; MAX_ENVELOPE_BYTES + 1];
    assert_eq!(s.create(epoch, &envelope, &long), refused);
    let full = &long[1..];
    assert_eq!(s.create(epoch, &envelope, full), Ok(Created::New));
    let too_long = s.read(&envelope, full.len() - 1);
    assert_eq!(too_long, Err(StoreError::Conflicting));
    assert_eq!(s.read(&envelope, full.len()).unwrap().unwrap(), full);
    for prefix in ["", "publication/v1/", &commit_prefix(other)] {
        assert_eq!(s.list(prefix, None, 9), Err(StoreError::NotWritten));
    }
}

#[test]
fn listing_pages_through_every_key_in_order() {
    let host = Host::new();
    let s = host.provision();
    let epoch = s.claim_writer(None).unwrap();
    let prefix = commit_prefix(ns());
    assert_eq!(s.list(&prefix, None, 3), Ok(vec![]));
    for index in [11, 2, 7, 1, 10, 3, 9] {
        s.create(epoch, &commit(index), b"a").unwrap();
        s.create(epoch, &envelope_key(ns(), root(index as u8)), b"a")
            .unwrap();
    }
    let mut pages = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let page = s.list(&prefix, after.as_deref(), 3).unwrap();
        let Some(last) = page.last() else { break };
        after = Some(last.clone());
        pages.push(page);
    }
    assert_eq!(pages.iter().map(Vec::len).collect::<Vec<_>>(), [3, 3, 1]);
    assert_eq!(pages.concat(), [1, 2, 3, 7, 9, 10, 11].map(commit));
}

#[test]
fn racing_creates_have_one_winner_and_none_lands_after_a_claim() {
    let host = Host::new();
    let s = host.provision();
    let mut epoch = s.claim_writer(None).unwrap();
    for index in 1..=20 {
        let start = Barrier::new(5);
        let (results, next, seen) = std::thread::scope(|scope| {
            let writers: Vec<_> = (0..4u8)
                .map(|writer| {
                    let (s, start) = (&s, &start);
                    scope.spawn(move || {
                        start.wait();
                        s.create(epoch, &commit(index), &[writer])
                    })
                })
                .collect();
            start.wait();
            let next = s.claim_writer(Some(epoch)).unwrap();
            // Whatever the claim's owner sees now is final.
            let seen = s.read(&commit(index), 9).unwrap();
            let results: Vec<_> = writers.into_iter().map(|w| w.join().unwrap()).collect();
            (results, next, seen)
        });
        assert_eq!(s.read(&commit(index), 9).unwrap(), seen);
        let winners: Vec<_> = (0..4u8)
            .filter(|w| results[usize::from(*w)] == Ok(Created::New))
            .collect();
        assert_eq!(seen.into_iter().flatten().collect::<Vec<_>>(), winners);
        for result in results {
            assert!(
                matches!(result, Ok(_) | Err(StoreError::Fenced)),
                "{result:?}"
            );
        }
        epoch = next;
    }
}

// --- provisioning and ownership ----------------------------------------------------

#[test]
fn a_journal_is_only_created_on_request_and_only_once() {
    let host = Host::new();
    let dir = host.path("journal");
    let open = |ns| Sequencer::open(&dir, ns).err();
    let provision = || Sequencer::provision(&dir, ns()).err();
    assert!(matches!(open(ns()), Some(SequencerError::Absent)));
    assert!(!dir.join("journal.sqlite").exists());

    // An attempt that died early does not get in the way.
    std::fs::write(dir.join("journal.sqlite.partial"), b"half").unwrap();
    drop(host.provision());
    assert!(matches!(
        provision(),
        Some(SequencerError::AlreadyProvisioned)
    ));
    let other = NamespaceId::from_bytes([9; 32]);
    assert!(matches!(open(other), Some(SequencerError::WrongNamespace)));
    drop(host.open());

    // A lost journal is not replaced by an empty one.
    std::fs::remove_file(dir.join("journal.sqlite")).unwrap();
    assert!(matches!(open(ns()), Some(SequencerError::Absent)));
    assert!(matches!(
        provision(),
        Some(SequencerError::AlreadyProvisioned)
    ));
}

#[test]
fn nothing_takes_over_while_a_catalog_can_serve() {
    let host = Host::new();
    host.fresh("other");
    let store = Arc::new(host.provision());
    let catalog = host.catalog(store.clone(), "state");
    let (_, head) = publish(&catalog);

    // Another service, on the same journal.
    let dir = host.path("journal");
    let second = Sequencer::open(&dir, ns());
    assert!(matches!(second.err(), Some(SequencerError::Locked)));
    // Another catalog in this service. It is the one that loses.
    let intruder = host.catalog(store.clone(), "other");
    assert!(matches!(
        intruder.reconcile(),
        Err(Error::Unready(Unready::Fenced))
    ));
    drop(intruder);
    drop(store);
    assert_eq!(catalog.resolve(&name("image")).unwrap().head, head);
    catalog.reconcile().unwrap();

    // The catalog alone keeps the journal, even if the file is moved away.
    std::fs::rename(dir.join("journal.sqlite"), host.path("moved")).unwrap();
    let digest = root(0);
    let current = attested(Frontier {
        namespace: ns(),
        journal: [0; 32],
        epoch: WriterEpoch(1),
        entries: 0,
        chain: root(0),
    });
    let restored = Sequencer::restore(&dir, ns(), &host.path("moved"), digest, current);
    assert!(matches!(restored.err(), Some(SequencerError::Locked)));
    std::fs::rename(host.path("moved"), dir.join("journal.sqlite")).unwrap();

    drop(catalog);
    let catalog = host.catalog(Arc::new(host.open()), "state");
    catalog.reconcile().unwrap();
    assert_eq!(catalog.resolve(&name("image")).unwrap().head, head);
}

// --- process death -----------------------------------------------------------------

/// Not tests by themselves: the tests below run them in child processes.
#[test]
fn child_that_writes() {
    let Ok(dir) = std::env::var("SEQUENCER_WRITE_DIR") else {
        return;
    };
    let s = Sequencer::open(Path::new(&dir), ns()).unwrap();
    let epoch = s.claim_writer(None).unwrap();
    for index in 1.. {
        s.create(epoch, &commit(index), &index.to_be_bytes())
            .unwrap();
        println!("\ndurable {index}");
    }
}

#[test]
fn child_that_commits() {
    let Ok(dir) = std::env::var("SEQUENCER_COMMIT_DIR") else {
        return;
    };
    let dir = PathBuf::from(dir);
    let kill_at = std::env::var("SEQUENCER_KILL_STEP").unwrap();
    let store = Sequencer::open(&dir.join("journal"), ns()).unwrap();
    let catalog = Catalog::open(Config {
        on_step: Some(Arc::new(move |step| {
            if format!("{step:?}") == kill_at {
                std::process::abort();
            }
        })),
        ..config(&dir.join("state"), Arc::new(store), || NOW)
    })
    .unwrap();
    catalog.reconcile().unwrap();
    let _ = catalog.commit(&std::fs::read(dir.join("envelope")).unwrap());
    unreachable!("the commit passes every step");
}

fn child(test: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["--exact", test, "--nocapture"]);
    command
}

#[test]
fn a_killed_writer_loses_nothing_it_acknowledged() {
    let host = Host::new();
    drop(host.provision());
    let mut writer = child("child_that_writes")
        .env("SEQUENCER_WRITE_DIR", host.path("journal"))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let acknowledged = |line: String| line.strip_prefix("durable ")?.parse::<u64>().ok();
    let mut lines = BufReader::new(writer.stdout.take().unwrap())
        .lines()
        .map_while(Result::ok);
    let seen = lines.by_ref().filter_map(acknowledged).nth(9).unwrap();
    // The lock holds between processes, and ends with the process.
    let second = Sequencer::open(&host.path("journal"), ns());
    assert!(matches!(second.err(), Some(SequencerError::Locked)));
    writer.kill().unwrap();
    writer.wait().unwrap();
    let last = lines.filter_map(acknowledged).last().unwrap_or(seen);

    let s = host.open();
    let entries = s.frontier().unwrap().entries;
    assert!(entries == last || entries == last + 1, "{entries} {last}");
    for index in 1..=last {
        let bytes = s.read(&commit(index), 9).unwrap();
        assert_eq!(bytes, Some(index.to_be_bytes().to_vec()));
    }
}

#[test]
fn a_catalog_killed_at_any_step_recovers_from_the_journal() {
    for (step, committed) in [
        ("Reserved", false),
        ("EnvelopeWritten", false),
        ("MarkerStaged", true),
        ("MarkerWritten", true),
        ("Applied", true),
    ] {
        let host = Host::new();
        let catalog = host.catalog(Arc::new(host.provision()), "state");
        let (a, _) = publish(&catalog);
        drop(catalog);
        let gone = withdrawal(&a, NOW);
        std::fs::write(host.path("envelope"), gone.envelope()).unwrap();
        let output = child("child_that_commits")
            .env("SEQUENCER_COMMIT_DIR", host.dir.path())
            .env("SEQUENCER_KILL_STEP", step)
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && !log.contains("panicked"),
            "{log}"
        );

        let catalog = host.catalog(Arc::new(host.open()), "state");
        catalog.reconcile().unwrap();
        let withdrawn = matches!(
            catalog.pinned(&name("image"), a.id()),
            Err(ReadError::Withdrawn)
        );
        assert_eq!(withdrawn, committed, "{step}");
        catalog.commit(gone.envelope()).unwrap();
        drop(catalog);

        // The journal alone rebuilds a lost catalog database.
        host.fresh("rebuilt");
        let rebuilt = host.catalog(Arc::new(host.open()), "rebuilt");
        assert_eq!(rebuilt.reconcile().unwrap().commits, 4, "{step}");
        assert!(matches!(
            rebuilt.pinned(&name("image"), a.id()),
            Err(ReadError::Withdrawn)
        ));
    }
}

// --- snapshots and recovery ----------------------------------------------------------

#[test]
fn a_complete_snapshot_restores_and_a_stale_one_never_does() {
    let host = Host::new();
    let store = Arc::new(host.provision());
    let catalog = host.catalog(store.clone(), "state");
    let (a, head) = publish(&catalog);
    let stale = store.export_snapshot(&host.path("stale")).unwrap();
    assert_eq!(stale.frontier, store.frontier().unwrap());
    let bytes = std::fs::read(host.path("stale")).unwrap();
    assert_eq!(stale.length, bytes.len() as u64);
    assert_eq!(stale.digest.as_bytes(), blake3::hash(&bytes).as_bytes());

    // The export did not disturb the service, which then withdraws the release.
    assert_eq!(catalog.resolve(&name("image")).unwrap().head, head);
    catalog.commit(withdrawal(&a, NOW).envelope()).unwrap();
    let last = store.export_snapshot(&host.path("last")).unwrap();
    let current = attested(store.frontier().unwrap());
    drop((catalog, store));

    // The host is lost.
    let dir = host.fresh("replacement");
    let restore = |file: &str, digest, current| {
        Sequencer::restore(&dir, ns(), &host.path(file), digest, current)
    };
    let Err(SequencerError::FrontierMismatch {
        snapshot,
        attested: wanted,
    }) = restore("stale", stale.digest, current)
    else {
        panic!("a stale snapshot must be refused");
    };
    assert_eq!((*snapshot, attested(*wanted)), (stale.frontier, current));
    assert!(matches!(
        restore("stale", last.digest, current),
        Err(SequencerError::DigestMismatch)
    ));
    // One claim after the snapshot is enough: that writer may have committed.
    let claimed = Frontier {
        epoch: WriterEpoch(last.frontier.epoch.0 + 1),
        ..last.frontier
    };
    assert!(matches!(
        restore("last", last.digest, attested(claimed)),
        Err(SequencerError::FrontierMismatch { .. })
    ));
    // Every refusal leaves the directory without a journal.
    let absent = Sequencer::open(&dir, ns());
    assert!(matches!(absent.err(), Some(SequencerError::Absent)));

    let restored = restore("last", last.digest, current).unwrap();
    assert_eq!(attested(restored.frontier().unwrap()), current);
    host.fresh("new-state");
    let catalog = host.catalog(Arc::new(restored), "new-state");
    assert_eq!(catalog.reconcile().unwrap().commits, 4);
    assert!(matches!(
        catalog.pinned(&name("image"), a.id()),
        Err(ReadError::Withdrawn)
    ));
    drop(catalog);
    assert!(matches!(
        restore("last", last.digest, current),
        Err(SequencerError::AlreadyProvisioned)
    ));
}

#[test]
fn a_snapshot_never_overwrites_a_file() {
    let host = Host::new();
    let s = host.provision();
    std::fs::write(host.path("file"), b"").unwrap();
    assert!(matches!(
        s.export_snapshot(&host.path("file")),
        Err(SequencerError::Io(_))
    ));
    assert!(host.path("file").exists());
}

#[test]
fn snapshots_during_writes_are_consistent() {
    let host = Host::new();
    let s = host.provision();
    let epoch = s.claim_writer(None).unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for index in 1..=100 {
                s.create(epoch, &commit(index), b"a").unwrap();
            }
        });
        for n in 0..5 {
            // The export checks its own copy against the frontier.
            let file = host.path(&format!("copy-{n}"));
            let manifest = s.export_snapshot(&file).unwrap();
            let dir = host.fresh(&format!("restored-{n}"));
            let current = attested(manifest.frontier);
            let copy = Sequencer::restore(&dir, ns(), &file, manifest.digest, current).unwrap();
            assert_eq!(copy.frontier().unwrap(), manifest.frontier);
        }
    });
}

#[test]
fn a_damaged_journal_does_not_open() {
    let trigger = "CREATE TRIGGER entries_are_permanent BEFORE DELETE ON entries
BEGIN SELECT RAISE(ABORT, 'entries are permanent'); END";
    let without =
        |change: &str| format!("DROP TRIGGER entries_are_permanent; {change}; {trigger};");
    for damage in [
        // Tail, middle and only the protection.
        without("DELETE FROM entries WHERE seq = 3"),
        without("DELETE FROM entries WHERE seq = 2"),
        "DROP TRIGGER entries_are_permanent".to_owned(),
        without("INSERT OR REPLACE INTO entries SELECT seq, key, digest, x'00' FROM entries WHERE seq = 2"),
        "UPDATE sequencer SET chain = zeroblob(32)".to_owned(),
        "PRAGMA user_version = 2".to_owned(),
        "PRAGMA application_id = 2".to_owned(),
    ] {
        let host = Host::new();
        let s = host.provision();
        let epoch = s.claim_writer(None).unwrap();
        for index in 1..=3 {
            s.create(epoch, &commit(index), b"a").unwrap();
        }
        drop(s);
        let file = host.path("journal").join("journal.sqlite");
        Connection::open(&file).unwrap().execute_batch(&damage).unwrap();
        let opened = Sequencer::open(&host.path("journal"), ns());
        assert!(
            matches!(
                opened.err(),
                Some(SequencerError::Corrupt(_) | SequencerError::UnsupportedSchema(2))
            ),
            "{damage}"
        );
    }
}

#[test]
fn the_stored_history_cannot_be_edited_in_place() {
    let host = Host::new();
    let s = host.provision();
    let epoch = s.claim_writer(None).unwrap();
    s.create(epoch, &commit(1), b"a").unwrap();
    drop(s);
    let file = host.path("journal").join("journal.sqlite");
    let conn = Connection::open(file).unwrap();
    for edit in [
        "UPDATE entries SET bytes = x'00'",
        "DELETE FROM entries",
        "UPDATE sequencer SET epoch = 0",
        "UPDATE sequencer SET ns = zeroblob(32)",
        "DELETE FROM sequencer",
    ] {
        assert!(conn.execute_batch(edit).is_err(), "{edit}");
    }
}

#[test]
fn audit_only_returns_committed_history() {
    let host = Host::new();
    let catalog = host.catalog(Arc::new(host.provision()), "state");
    assert!(catalog.audit_record(1).is_err());
    let (release, _) = publish(&catalog);
    assert_eq!(
        catalog.audit_record(2).unwrap(),
        AnySigned::Release(release)
    );
    assert!(catalog.audit_record(4).is_err());
}
