//! Behaviour through the public API, on a real filesystem.

mod support;

use std::fs;
use std::io::Cursor;
use std::os::unix::fs::{symlink, FileExt, MetadataExt, PermissionsExt};
use std::path::Path;

use mjolnir_blob_sink::{verify_file, Options, Published, Recovery, SinkError, SparseSink};
use mjolnir_blob_transfer::{decode_range, GroupSink, Interval, Pin, GROUP};
use support::{Object, Temp};

fn open(path: &Path, pin: Pin) -> (SparseSink, Recovery) {
    SparseSink::open(path, pin, Options::default()).unwrap()
}

fn open_err(path: &Path, pin: Pin) -> SinkError {
    match SparseSink::open(path, pin, Options::default()) {
        Ok(_) => panic!("open succeeded"),
        Err(e) => e,
    }
}

fn fetch(sink: &SparseSink, o: &Object, start: u64, end: u64) {
    sink.receive(start, end, Cursor::new(o.body(start, end)))
        .unwrap();
}

fn missing(sink: &SparseSink, len: u64) -> Vec<(u64, u64)> {
    let page = sink.missing(0, len, 100).unwrap();
    assert_eq!(page.next, None);
    page.extents.iter().map(|e| (e.start, e.end)).collect()
}

fn poke(path: &Path, at: u64) {
    let f = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    let mut b = [0];
    f.read_exact_at(&mut b, at).unwrap();
    f.write_all_at(&[b[0] ^ 1], at).unwrap();
}

#[test]
fn fixture_root_is_plain_blake3() {
    for len in [0, 1, GROUP, GROUP + 1, 3 * GROUP + 1, 7 * GROUP - 1] {
        let o = Object::new(len, 1);
        let whole = if len == 0 { vec![] } else { o.bytes(0, len) };
        assert_eq!(o.pin().root, *blake3::hash(&whole).as_bytes(), "{len}");
    }
}

#[test]
fn lengths_round_trip_and_leave_no_working_files() {
    for len in [0, 1, GROUP - 1, GROUP, GROUP + 1, 5 * GROUP + 7] {
        let t = Temp::new();
        let o = Object::new(len, len);
        let dest = t.join("out.img");
        let (sink, _) = open(&dest, o.pin());
        fetch(&sink, &o, 0, len);
        assert!(!dest.exists());
        let done = sink.publish().unwrap();
        assert_eq!(
            done,
            Published {
                journal_removed: true
            }
        );
        assert_eq!(t.names(), ["out.img"]);
        let want = if len == 0 { vec![] } else { o.bytes(0, len) };
        assert_eq!(fs::read(&dest).unwrap(), want);
        assert_eq!(fs::metadata(&dest).unwrap().mode() & 0o777, 0o600);
        assert!(verify_file(&dest, o.pin()).unwrap());
        assert!(matches!(sink.publish(), Err(SinkError::Closed)));
        assert!(matches!(sink.begin(0, len), Err(SinkError::Closed)));
    }
}

#[test]
fn empty_object_needs_the_empty_root() {
    let t = Temp::new();
    let pin = Pin {
        root: [7; 32],
        len: 0,
    };
    let (sink, _) = open(&t.join("out"), pin);
    assert!(matches!(
        sink.receive(0, 0, Cursor::new([])),
        Err(SinkError::Decode(_))
    ));
    assert!(matches!(sink.publish(), Err(SinkError::RootMismatch)));
    assert!(!t.join("out").exists());
}

#[test]
fn resume_keeps_only_committed_windows() {
    let t = Temp::new();
    let len = 10 * GROUP + 3;
    let o = Object::new(len, 2);
    let dest = t.join("out");
    let (sink, first) = open(&dest, o.pin());
    assert_eq!(first, Recovery::default());
    fetch(&sink, &o, 2 * GROUP, 4 * GROUP);
    fetch(&sink, &o, 10 * GROUP, len);
    // The working file has its full length from the start.
    assert_eq!(fs::metadata(t.working(".part")).unwrap().len(), len);
    drop(sink);

    let (sink, again) = open(&dest, o.pin());
    assert_eq!(again.verified, 2 * GROUP + 3);
    assert_eq!(again.discarded, 0);
    assert_eq!(
        missing(&sink, len),
        [(0, 2 * GROUP), (4 * GROUP, 10 * GROUP)]
    );
    // Requested-range completion is not object completion.
    let part = sink.missing(2 * GROUP, 4 * GROUP, 1).unwrap();
    assert!(part.extents.is_empty());
    assert!(matches!(
        sink.publish(),
        Err(SinkError::Incomplete(Interval { start: 0, .. }))
    ));
    fetch(&sink, &o, 0, 2 * GROUP);
    fetch(&sink, &o, 4 * GROUP, 10 * GROUP);
    sink.publish().unwrap();
    assert_eq!(fs::read(dest).unwrap(), o.bytes(0, len));
}

#[test]
fn missing_pages() {
    let t = Temp::new();
    let o = Object::new(6 * GROUP, 3);
    let (sink, _) = open(&t.join("out"), o.pin());
    fetch(&sink, &o, GROUP, 2 * GROUP);
    fetch(&sink, &o, 3 * GROUP, 4 * GROUP);
    let page = sink.missing(0, o.len, 2).unwrap();
    assert_eq!(page.extents.len(), 2);
    assert_eq!(page.next, Some(4 * GROUP));
    let page = sink.missing(page.next.unwrap(), o.len, 2).unwrap();
    assert_eq!(page.extents[0].end, 6 * GROUP);
    assert_eq!(page.next, None);
}

#[test]
fn failed_or_abandoned_windows_record_nothing() {
    let t = Temp::new();
    let len = 4 * GROUP;
    let o = Object::new(len, 4);
    let (sink, _) = open(&t.join("out"), o.pin());
    let good = o.body(0, len);

    let mut trailing = good.clone();
    trailing.push(0);
    let mut flipped = good.clone();
    *flipped.last_mut().unwrap() ^= 1;
    for bad in [&trailing[..], &flipped, &good[..good.len() - 1]] {
        let e = sink.receive(0, len, Cursor::new(bad)).unwrap_err();
        assert!(matches!(e, SinkError::Decode(_)), "{e}");
    }
    // Decoded but never finished.
    let mut w = sink.begin(0, len).unwrap();
    decode_range(&o.pin(), 0, len, Cursor::new(&good), &mut w).unwrap();
    drop(w);

    assert_eq!(missing(&sink, len), [(0, len)]);
    // The rejected bytes never reached the file either.
    let part = fs::read(t.working(".part")).unwrap();
    assert!(part.iter().all(|b| *b == 0));
}

#[test]
fn a_wrong_confirmation_cannot_hide_a_gap() {
    let t = Temp::new();
    let o = Object::new(4 * GROUP, 5);
    let (sink, _) = open(&t.join("out"), o.pin());

    let mut short = sink.begin(0, 2 * GROUP).unwrap();
    short.write_group(0, &o.group(0)).unwrap();
    assert!(matches!(
        short.finish(Ok(())),
        Err(SinkError::Coverage { reached: GROUP, .. })
    ));

    // Skipped, repeated, oversized, undersized, past the end.
    let cases: [(u64, usize); 4] = [
        (GROUP, GROUP as usize),
        (0, 100),
        (0, GROUP as usize + 1),
        (2 * GROUP, GROUP as usize),
    ];
    for (offset, n) in cases {
        let mut w = sink.begin(0, 2 * GROUP).unwrap();
        assert!(w.write_group(offset, &vec![0; n]).is_err());
        // A refusal sticks even if the groups after it are right.
        assert!(w.write_group(0, &o.group(0)).is_err());
        assert!(matches!(w.finish(Ok(())), Err(SinkError::Coverage { .. })));
    }
    let mut full = sink.begin(0, GROUP).unwrap();
    full.write_group(0, &o.group(0)).unwrap();
    assert!(full.write_group(GROUP, &o.group(1)).is_err());
    drop(full);
    assert_eq!(missing(&sink, o.len), [(0, o.len)]);
}

#[test]
fn mutation_between_runs_is_refetched() {
    let t = Temp::new();
    let len = 8 * GROUP;
    let o = Object::new(len, 6);
    let dest = t.join("out");
    let (sink, _) = open(&dest, o.pin());
    fetch(&sink, &o, 0, len);
    drop(sink);

    // One bit of data, and one record.
    poke(&t.working(".part"), 3 * GROUP + 9);
    poke(&t.working(".journal"), 4096 + 6 * 32);
    let (sink, r) = open(&dest, o.pin());
    assert_eq!(r.discarded, 2);
    assert_eq!(r.verified, 6 * GROUP);
    assert_eq!(
        missing(&sink, len),
        [(3 * GROUP, 4 * GROUP), (6 * GROUP, 7 * GROUP)]
    );
    fetch(&sink, &o, 3 * GROUP, 7 * GROUP);
    sink.publish().unwrap();
    assert_eq!(fs::read(dest).unwrap(), o.bytes(0, len));
}

#[test]
fn truncated_replaced_or_missing_working_files_lose_progress_only() {
    let len = 8 * GROUP;
    let o = Object::new(len, 7);
    for case in 0..5 {
        let t = Temp::new();
        let dest = t.join("out");
        let (sink, _) = open(&dest, o.pin());
        fetch(&sink, &o, 0, len);
        drop(sink);
        let (part, journal) = (t.working(".part"), t.working(".journal"));
        let grow = |p: &Path, n| {
            let f = fs::OpenOptions::new().write(true).open(p).unwrap();
            f.set_len(n).unwrap();
        };
        let kept = match case {
            0 => (grow(&part, 2 * GROUP), 2).1,
            1 => (fs::remove_file(&part).unwrap(), 0).1,
            2 => (fs::remove_file(&journal).unwrap(), 0).1,
            3 => (poke(&journal, 20), 0).1,
            _ => (grow(&journal, 4096 + 3 * 32 + 5), 3).1,
        };
        let (sink, r) = open(&dest, o.pin());
        assert_eq!(r.verified, kept * GROUP, "case {case}");
        assert_eq!(missing(&sink, len), [(kept * GROUP, len)], "case {case}");
        fetch(&sink, &o, kept * GROUP, len);
        sink.publish().unwrap();
        assert_eq!(fs::read(dest).unwrap(), o.bytes(0, len));
    }
}

#[test]
fn full_length_alone_is_not_progress() {
    let t = Temp::new();
    let o = Object::new(3 * GROUP, 8);
    let (sink, _) = open(&t.join("out"), o.pin());
    // The right bytes, put there by someone else.
    fs::write(t.working(".part"), o.bytes(0, o.len)).unwrap();
    assert_eq!(missing(&sink, o.len), [(0, o.len)]);
    assert!(matches!(sink.publish(), Err(SinkError::Incomplete(_))));
}

#[test]
fn mutation_while_open_blocks_publish_and_reads() {
    let t = Temp::new();
    let len = 6 * GROUP;
    let o = Object::new(len, 9);
    let dest = t.join("out");
    let (sink, _) = open(&dest, o.pin());
    fetch(&sink, &o, 0, len);
    poke(&t.working(".part"), GROUP);
    assert!(matches!(
        sink.publish(),
        Err(SinkError::Mutated { discarded: 1 })
    ));
    assert!(!dest.exists());
    assert_eq!(missing(&sink, len), [(GROUP, 2 * GROUP)]);
    fetch(&sink, &o, GROUP, 2 * GROUP);

    poke(&t.working(".part"), 4 * GROUP);
    let mut out = Vec::new();
    let e = sink.read_range(3 * GROUP + 5, len, &mut out).unwrap_err();
    assert!(matches!(e, SinkError::Mutated { .. }));
    assert_eq!(out, o.bytes(3 * GROUP + 5, 4 * GROUP));
    assert_eq!(missing(&sink, len), [(4 * GROUP, 5 * GROUP)]);
    fetch(&sink, &o, 4 * GROUP, 5 * GROUP);
    sink.publish().unwrap();
}

#[test]
fn consistent_records_under_a_wrong_root_never_publish() {
    let t = Temp::new();
    let o = Object::new(3 * GROUP, 10);
    let mut pin = o.pin();
    pin.root[0] ^= 1;
    let dest = t.join("out");
    let (sink, _) = open(&dest, pin);
    // A caller that confirms without having decoded.
    let mut w = sink.begin(0, o.len).unwrap();
    for g in 0..3 {
        w.write_group(g * GROUP, &o.group(g)).unwrap();
    }
    w.finish(Ok(())).unwrap();
    assert!(matches!(sink.publish(), Err(SinkError::RootMismatch)));
    assert!(!dest.exists());
    assert_eq!(missing(&sink, o.len), [(0, o.len)]);
}

#[test]
fn read_range_is_exact() {
    let t = Temp::new();
    let o = Object::new(5 * GROUP + 11, 11);
    let (sink, _) = open(&t.join("out"), o.pin());
    fetch(&sink, &o, GROUP, 3 * GROUP);
    for (a, b) in [
        (GROUP, GROUP),
        (GROUP + 1, GROUP + 2),
        (GROUP + 9, 3 * GROUP),
    ] {
        let mut out = Vec::new();
        sink.read_range(a, b, &mut out).unwrap();
        assert_eq!(out, o.bytes(a, b));
    }
    let e = sink.read_range(2 * GROUP, 3 * GROUP + 1, Vec::new());
    assert!(matches!(e, Err(SinkError::Incomplete(_))));
    assert!(sink.read_range(0, o.len + 1, Vec::new()).is_err());
}

#[test]
fn never_replaces_a_destination() {
    let o = Object::new(2 * GROUP, 12);
    let t = Temp::new();
    let dest = t.join("out");
    fs::write(&dest, b"mine").unwrap();
    assert!(matches!(
        open_err(&dest, o.pin()),
        SinkError::DestinationExists
    ));
    assert_eq!(t.names(), ["out"]);
    assert!(!verify_file(&dest, o.pin()).unwrap());
    fs::remove_file(&dest).unwrap();

    // It appears during the download. A dangling symlink counts.
    let (sink, _) = open(&dest, o.pin());
    fetch(&sink, &o, 0, o.len);
    symlink(t.join("nowhere"), &dest).unwrap();
    assert!(matches!(sink.publish(), Err(SinkError::DestinationExists)));
    assert!(!t.join("nowhere").exists());
    drop(sink);
    assert!(matches!(
        open_err(&dest, o.pin()),
        SinkError::DestinationExists
    ));
    // Progress survives, and the name can be freed.
    fs::remove_file(&dest).unwrap();
    let (sink, r) = open(&dest, o.pin());
    assert_eq!(r.verified, o.len);
    sink.publish().unwrap();
}

#[test]
fn unsafe_working_files_are_refused_untouched() {
    let o = Object::new(2 * GROUP, 13);
    for suffix in [".part", ".journal"] {
        for case in 0..4 {
            let t = Temp::new();
            let dest = t.join("out");
            drop(open(&dest, o.pin()));
            let file = t.working(suffix);
            let victim = t.join("victim");
            fs::write(&victim, b"precious").unwrap();
            if case < 3 {
                fs::remove_file(&file).unwrap();
            }
            match case {
                0 => symlink(&victim, &file).unwrap(),
                1 => fs::hard_link(&victim, &file).unwrap(),
                2 => fs::create_dir(&file).unwrap(),
                _ => fs::set_permissions(&file, fs::Permissions::from_mode(0o622)).unwrap(),
            }
            let e = open_err(&dest, o.pin());
            assert!(
                matches!(e, SinkError::UnsafeFile(_)),
                "{suffix} {case}: {e}"
            );
            assert_eq!(fs::read(&victim).unwrap(), b"precious");
        }
    }
}

#[test]
fn bad_destinations_and_options() {
    let t = Temp::new();
    let pin = Object::new(1, 0).pin();
    for bad in ["", "/", "..", "a/..", "a/", "a/."] {
        let path = format!("{}/{bad}", t.0.display());
        assert!(matches!(
            open_err(Path::new(&path), pin),
            SinkError::InvalidDestination
        ));
    }
    let huge = Pin {
        root: [0; 32],
        len: u64::MAX,
    };
    assert!(matches!(open_err(&t.join("a"), huge), SinkError::TooLarge));
    let d = Options::default();
    for opts in [
        Options { max_window: 1, ..d },
        Options {
            max_window: d.max_window + 1,
            ..d
        },
        Options {
            max_windows: 0,
            ..d
        },
        Options {
            publish_mode: 0o4755,
            ..d
        },
        Options {
            publish_mode: 0o666,
            ..d
        },
    ] {
        assert!(matches!(
            SparseSink::open(t.join("a"), pin, opts),
            Err(SinkError::InvalidOptions)
        ));
    }
    assert!(t.names().is_empty());
}

#[test]
fn a_moved_parent_symlink_does_not_redirect() {
    let t = Temp::new();
    fs::create_dir(t.join("real")).unwrap();
    fs::create_dir(t.join("evil")).unwrap();
    symlink(t.join("real"), t.join("dir")).unwrap();
    let o = Object::new(GROUP, 14);
    let (sink, _) = open(&t.join("dir/out"), o.pin());
    fs::remove_file(t.join("dir")).unwrap();
    symlink(t.join("evil"), t.join("dir")).unwrap();
    fetch(&sink, &o, 0, o.len);
    sink.publish().unwrap();
    assert!(t.join("real/out").exists());
    assert!(!t.join("evil/out").exists());
}

#[test]
fn one_sink_per_download_and_separate_keys_do_not_mix() {
    let t = Temp::new();
    let a = Object::new(2 * GROUP, 15);
    let b = Object::new(2 * GROUP, 16);
    let dest = t.join("out");
    let (sink, _) = open(&dest, a.pin());
    assert!(matches!(open_err(&dest, a.pin()), SinkError::Busy));
    // Another object, and another name, have their own files.
    let (other, _) = open(&dest, b.pin());
    let (copy, _) = open(&t.join("copy"), a.pin());
    fetch(&sink, &a, 0, a.len);
    assert_eq!(missing(&other, b.len), [(0, b.len)]);
    assert_eq!(missing(&copy, a.len), [(0, a.len)]);
    fetch(&other, &b, 0, b.len);
    other.publish().unwrap();
    assert!(matches!(sink.publish(), Err(SinkError::DestinationExists)));
    assert_eq!(fs::read(&dest).unwrap(), b.bytes(0, b.len));

    // A live window keeps the lock after the sink is dropped.
    let w = copy.begin(0, GROUP).unwrap();
    drop(copy);
    assert!(matches!(
        open_err(&t.join("copy"), a.pin()),
        SinkError::Busy
    ));
    drop(w);
    drop(open(&t.join("copy"), a.pin()));
}

#[test]
fn racing_opens_and_publishes_have_one_winner() {
    let o = Object::new(4 * GROUP, 17);
    for _ in 0..20 {
        let t = Temp::new();
        let dest = t.join("out");
        let wins: usize = std::thread::scope(|s| {
            let run = || {
                for _ in 0..2000 {
                    match SparseSink::open(&dest, o.pin(), Options::default()) {
                        Ok((sink, _)) => {
                            fetch(&sink, &o, 0, o.len);
                            sink.publish().unwrap();
                            return 1;
                        }
                        Err(SinkError::DestinationExists) => return 0,
                        Err(SinkError::Busy) => std::thread::yield_now(),
                        Err(e) => panic!("{e}"),
                    }
                }
                0
            };
            let all: Vec<_> = (0..6).map(|_| s.spawn(run)).collect();
            all.into_iter().map(|h| h.join().unwrap()).sum()
        });
        assert_eq!(wins, 1);
        assert_eq!(t.names(), ["out"]);
        assert!(verify_file(&dest, o.pin()).unwrap());
    }
}

#[test]
fn concurrent_windows() {
    let t = Temp::new();
    let len = 64 * GROUP + 1;
    let o = Object::new(len, 18);
    let opts = Options {
        max_window: 4 * GROUP,
        max_windows: 4,
        publish_mode: 0o644,
    };
    let (sink, _) = SparseSink::open(t.join("out"), o.pin(), opts).unwrap();
    assert!(matches!(
        sink.begin(0, 5 * GROUP),
        Err(SinkError::WindowTooLarge)
    ));
    assert!(matches!(sink.begin(1, GROUP), Err(SinkError::Plan(_))));
    {
        let held: Vec<_> = (0..4)
            .map(|i| sink.begin(i * GROUP, (i + 1) * GROUP).unwrap())
            .collect();
        assert!(matches!(
            sink.begin(3 * GROUP, 5 * GROUP),
            Err(SinkError::WindowOverlap)
        ));
        assert!(matches!(
            sink.begin(9 * GROUP, 10 * GROUP),
            Err(SinkError::TooManyWindows)
        ));
        assert!(matches!(sink.publish(), Err(SinkError::WindowsActive)));
        drop(held);
    }
    std::thread::scope(|s| {
        for t in 0..4u64 {
            let (sink, o) = (&sink, &o);
            s.spawn(move || {
                for w in (t..17).step_by(4) {
                    let start = w * 4 * GROUP;
                    fetch(sink, o, start, (start + 4 * GROUP).min(len));
                }
            });
        }
    });
    sink.publish().unwrap();
    assert_eq!(fs::read(t.join("out")).unwrap(), o.bytes(0, len));
    assert_eq!(fs::metadata(t.join("out")).unwrap().mode() & 0o777, 0o644);
}

#[test]
fn discard_removes_working_files() {
    let t = Temp::new();
    let o = Object::new(GROUP, 19);
    let (sink, _) = open(&t.join("out"), o.pin());
    fetch(&sink, &o, 0, o.len);
    sink.discard().unwrap();
    assert!(t.names().is_empty());
}

#[test]
fn offsets_past_one_tib() {
    const TIB: u64 = 1 << 40;
    let t = Temp::new();
    let len = 3 * TIB + 5 * GROUP + 77;
    let groups = len.div_ceil(GROUP);
    let far = TIB / GROUP + 1;
    let o = Object::sparse(len, 20, vec![0..1, far..far + 8, groups - 2..groups]);
    let dest = t.join("huge");
    let (sink, _) = open(&dest, o.pin());
    let (a, b) = (far * GROUP, (far + 8) * GROUP);
    let tail = (groups - 2) * GROUP;
    fetch(&sink, &o, a, b);
    fetch(&sink, &o, tail, len);
    let want = [(0, a), (b, tail)];
    assert_eq!(missing(&sink, len), want);
    drop(sink);

    let (sink, r) = open(&dest, o.pin());
    assert_eq!(r.verified, 9 * GROUP + 77);
    assert_eq!(r.discarded, 0);
    assert_eq!(missing(&sink, len), want);
    let mut out = Vec::new();
    sink.read_range(tail + 1, len, &mut out).unwrap();
    assert_eq!(out, o.bytes(tail + 1, len));
    // Not aliased at the offset modulo 4 GiB.
    assert!(sink.read_range(0, 1, Vec::new()).is_err());
    assert!(matches!(sink.publish(), Err(SinkError::Incomplete(_))));

    // Holes on disk, not zeros. 512-byte blocks.
    for suffix in [".part", ".journal"] {
        let used = fs::metadata(t.working(suffix)).unwrap().blocks() * 512;
        assert!(used < 64 << 20, "{suffix} uses {used}");
    }
    drop(sink);
    poke(&t.working(".part"), a + GROUP);
    let (sink, r) = open(&dest, o.pin());
    assert_eq!(r.discarded, 1);
    assert_eq!(sink.missing(a, b, 9).unwrap().extents[0].start, a + GROUP);
}

/// Real `ENOSPC`. Set `MJ_SINK_SMALL_FS` to an empty filesystem of about
/// 24 MiB. It is filled by a second file, then freed.
#[test]
#[ignore = "needs a small filesystem in MJ_SINK_SMALL_FS"]
fn real_disk_full() {
    let root = std::path::PathBuf::from(std::env::var_os("MJ_SINK_SMALL_FS").unwrap());
    let len = 768 * GROUP; // 12 MiB
    let o = Object::new(len, 21);
    let dest = root.join("out");
    let filler = root.join("filler");
    let (sink, _) = open(&dest, o.pin());
    fetch(&sink, &o, 0, 64 * GROUP);

    let mut f = fs::File::create(&filler).unwrap();
    let block = vec![0xa5u8; 256 * 1024];
    let mut n = 0u64;
    while std::io::Write::write_all(&mut f, &block).is_ok() && f.sync_all().is_ok() {
        n += 1;
        assert!(n < 4096, "MJ_SINK_SMALL_FS is not small");
    }
    let mut at = 64 * GROUP;
    let mut full = None;
    while at < len {
        let end = (at + 64 * GROUP).min(len);
        match sink.receive(at, end, Cursor::new(o.body(at, end))) {
            Ok(_) => at = end,
            Err(e) => {
                full = Some(e);
                break;
            }
        }
    }
    let Some(SinkError::Io(step, e)) = full else {
        panic!("expected a disk error, got {full:?}");
    };
    println!("{step}: {e}, after {at} bytes");
    assert_eq!(e.raw_os_error(), Some(28));
    assert_eq!(missing(&sink, len), [(at, len)]);
    drop(sink);
    drop(f);
    fs::remove_file(&filler).unwrap();

    let (sink, r) = open(&dest, o.pin());
    assert_eq!((r.verified, r.discarded), (at, 0));
    for (a, b) in missing(&sink, len) {
        fetch(&sink, &o, a, b);
    }
    sink.publish().unwrap();
    assert!(verify_file(&dest, o.pin()).unwrap());
    fs::remove_file(&dest).unwrap();
}
