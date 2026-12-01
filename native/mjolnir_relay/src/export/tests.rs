use super::*;
use crate::owner_book::{RootBytes, RootOpen, Totals};
use std::os::fd::{FromRawFd, OwnedFd};
use std::time::Instant as StdInstant;

fn owner_bytes(n: u32) -> [u8; 32] {
    let mut owner = [7u8; 32];
    owner[..4].copy_from_slice(&n.to_be_bytes());
    owner
}

fn book(cap: usize) -> OwnerBook {
    let book = OwnerBook::with_owner_cap(cap, 42).unwrap();
    book.set_enforcing(true).unwrap();
    book
}

fn assemble(snapshot: &Snapshot) -> Assembled {
    let mut assembler = Assembler::default();
    let mut done = None;
    for line in snapshot.lines() {
        assert!(line.len() <= BATCH_MAX, "batch {} bytes", line.len());
        if let Some(whole) = assembler.push(line).expect("valid batch") {
            done = Some(whole);
        }
    }
    done.expect("complete snapshot")
}

fn limits(owners: &'static str) -> crate::admission::Limits {
    crate::admission::Limits::owner_book_from(&[
        ("MJOLNIR_RELAY_MINT_PER_MIN", "120"),
        ("MJOLNIR_RELAY_MINT_FAIL_PER_MIN", "60"),
        ("MJOLNIR_RELAY_MINT_FAIL_BURST", "10"),
        ("MJOLNIR_RELAY_MINT_INFLIGHT", "4"),
        ("MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL", "32"),
        ("MJOLNIR_RELAY_MAX_OWNERS", owners),
        ("MJOLNIR_RELAY_MAX_SESSIONS", "64"),
        ("MJOLNIR_RELAY_MAX_PULLS", "48"),
        ("MJOLNIR_RELAY_INGRESS_BPS", "32000000"),
        ("MJOLNIR_RELAY_EGRESS_BPS", "64000000"),
        ("MJOLNIR_RELAY_BURST_MS", "2000"),
        ("MJOLNIR_RELAY_ROOM_BREAKOUT", "64"),
    ])
}

/// An enforcer with `owners` admitted rows: enough for several batches.
fn enforcer_with(owners: u32) -> Arc<crate::enforce::Enforcer> {
    let enforcer = crate::enforce::Enforcer::start_with_generation(&limits("4096"), 5).unwrap();
    for o in 0..owners {
        enforcer.book().admit(&owner_bytes(o)).unwrap();
    }
    enforcer
}

/// A test sink: keeps lines, may wait per line, may fail at line `fail_at`.
struct Collect {
    lines: Arc<Mutex<Vec<Vec<u8>>>>,
    delay: Duration,
    fail_at: Option<usize>,
}

fn collect(delay: Duration, fail_at: Option<usize>) -> (Box<dyn Sink>, Arc<Mutex<Vec<Vec<u8>>>>) {
    let lines = Arc::new(Mutex::new(Vec::new()));
    (Box::new(Collect { lines: Arc::clone(&lines), delay, fail_at }), lines)
}

impl Sink for Collect {
    fn write_line(&mut self, line: &[u8]) -> io::Result<()> {
        std::thread::sleep(self.delay);
        let mut lines = self.lines.lock().unwrap();
        if Some(lines.len()) == self.fail_at {
            return Err(io::Error::other("refused"));
        }
        lines.push(line.to_vec());
        Ok(())
    }
}

/// Strip the prefix and newline and assemble every complete snapshot. Every
/// line must be a valid batch.
fn assemble_framed(lines: &[Vec<u8>]) -> Vec<Assembled> {
    let mut assembler = Assembler::default();
    let mut out = Vec::new();
    for framed in lines {
        let body = framed.strip_prefix(LINE_PREFIX.as_bytes()).expect("prefix");
        let body = body.strip_suffix(b"\n").expect("newline");
        if let Some(whole) = assembler.push(body).expect("valid batch") {
            out.push(whole);
        }
    }
    out
}

/// Like [`assemble_framed`], but a partial snapshot (abandoned mid-way) may be
/// followed by the next one: that rejection restarts at the new line.
fn assemble_tolerant(lines: &[Vec<u8>]) -> (Vec<Assembled>, usize) {
    let mut assembler = Assembler::default();
    let (mut out, mut partial) = (Vec::new(), 0);
    for framed in lines {
        let body = framed.strip_prefix(LINE_PREFIX.as_bytes()).expect("prefix");
        let body = body.strip_suffix(b"\n").expect("newline");
        match assembler.push(body) {
            Ok(Some(whole)) => out.push(whole),
            Ok(None) => {}
            Err(Reject::Mixed) => {
                partial += 1;
                if let Some(whole) = assembler.push(body).expect("restart") {
                    out.push(whole);
                }
            }
            Err(other) => panic!("bad line: {other:?}"),
        }
    }
    (out, partial)
}

fn pipe() -> (OwnedFd, OwnedFd) {
    let mut fds = [0; 2];
    // SAFETY: `fds` has room for two descriptors.
    assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
    // SAFETY: both descriptors were just created and are owned here.
    unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) }
}

#[test]
fn owner_summary_fits_its_fixed_reserve_at_maximum_width() {
    let max = FlowBytes { settled: u64::MAX, released: u64::MAX, parked: u64::MAX };
    let wide = OwnerCopy {
        owner: [0xff; 32],
        account: u64::MAX,
        totals: Totals {
            reserved: u64::MAX,
            settled: u64::MAX,
            terminally_released: u64::MAX,
            live_outstanding: u64::MAX,
            parked_debt: u64::MAX,
        },
        live_receipts: u32::MAX,
        parked_receipts: u32::MAX,
        ingress_residue: u64::MAX,
        egress_residue: u64::MAX,
        rooms_collapsed: u64::MAX,
        retained: RootBytes { ingress: max, egress: max },
        sessions: u32::MAX,
        rooms: u32::MAX,
    };
    let len = item_len(|w| write_owner(w, &wide)).unwrap();
    assert!(len <= OWNER_ENC_MAX, "{len} > {OWNER_ENC_MAX}");
}

/// 4096 owners x 64 occupied roots of control characters: every owner summary
/// present, room detail stops at the budget, the real capacities of the copy
/// and the completed buffer stay inside 16 MiB, and the book is unchanged.
#[test]
fn maximum_owners_and_rooms_saturate_room_detail_not_summaries() {
    let book = book(MAX_OWNERS);
    let root = |o: u32, r: u32| {
        let mut name = format!("t/{o}/{r}/").into_bytes();
        name.resize(200, 0x01);
        name
    };
    for o in 0..MAX_OWNERS as u32 {
        let account = book.admit(&owner_bytes(o)).unwrap();
        for r in 0..64 {
            assert!(matches!(book.open_root(account, &root(o, r)).unwrap(), RootOpen::Lease(_)));
        }
    }
    let before = book.copy_rows(|_| false).unwrap();
    let started = StdInstant::now();
    let snapshot = construct(&book, 9, 3).unwrap();
    let built = started.elapsed();
    assert!(snapshot.peak_accounted <= BUDGET, "peak {}", snapshot.peak_accounted);
    assert!(snapshot.allocated() <= ENCODED_MAX + MAX_BATCHES * 4, "allocated {}", snapshot.allocated());
    assert_eq!(snapshot.buf.capacity(), snapshot.buf.len(), "encoded buffer grew");
    let whole = assemble(&snapshot);
    assert_eq!((whole.process_generation, whole.snapshot_id), (42, 9));
    assert_eq!(whole.owner_count(), MAX_OWNERS);
    let included = whole.room_count() as u64;
    let omitted = whole.complete.rooms_omitted;
    assert!(included > 1_000 && omitted > 200_000, "included {included} omitted {omitted}");
    assert_eq!(included + omitted, 64 * MAX_OWNERS as u64);
    assert_eq!(whole.complete.room_bytes_omitted, omitted * 200);
    assert!(whole.complete.owner_table_full);
    assert_eq!(whole.complete.export_failures, 3);
    assert_eq!(book.copy_rows(|_| false).unwrap(), before, "export changed the book");
    eprintln!(
        "SATURATION lines={} encoded={} buffer_capacity={} peak_accounted={} rooms_included={included} rooms_omitted={omitted} built={built:?}",
        snapshot.line_count(),
        snapshot.encoded_len(),
        snapshot.allocated(),
        snapshot.peak_accounted
    );
}

#[test]
fn escaped_utf8_roots_round_trip_exactly() {
    let book = book(4);
    let account = book.admit(&owner_bytes(1)).unwrap();
    let worst: String = std::iter::repeat('\u{1}').take(ROOT_BYTES).collect();
    let names = vec![
        "t/o/\"quoted\"/\\back\\slash".to_string(),
        "t/o/\u{0}\u{1f}\u{7f}/tab\tnl\n".to_string(),
        "t/o/~open/caf\u{e9}/\u{1f600}/\u{4e2d}\u{6587}".to_string(),
        worst,
    ];
    let mut generations = Vec::new();
    for name in &names {
        match book.open_root(account, name.as_bytes()).unwrap() {
            RootOpen::Lease(handle) => generations.push(handle.root_generation),
            RootOpen::Collapsed { .. } => panic!("slot"),
        }
    }
    let snapshot = construct(&book, 1, 0).unwrap();
    let whole = assemble(&snapshot);
    assert_eq!(whole.room_count(), names.len());
    for (name, generation) in names.iter().zip(&generations) {
        let room = whole.rooms().find(|room| &room.root == name).expect("root present");
        assert_eq!(room.generation, *generation);
    }
    assert_eq!(whole.complete.rooms_omitted, 0);
}

/// Owner totals equal rooms plus retained, a live reservation is reported, and
/// export leaves every counter and the live receipt in place.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn owner_room_retained_and_live_totals_agree() {
    use moq_net::stats::{Flow, Reserve};
    let enforcer = crate::enforce::Enforcer::start_with_generation(&limits("8"), 77).unwrap();
    let who = bs58::encode([3u8; 32]).into_string();
    let room = |name: &str| format!("t/{who}/{name}");
    let a = enforcer.open(&room("a")).unwrap();
    let b = enforcer.open(&room("b")).unwrap();
    let (account_a, account_b) = (a.account().unwrap(), b.account().unwrap());
    let mut done = enforcer.reserve(account_a, 0, 100, Flow::Egress).unwrap();
    enforcer.settle(done.notice(40).unwrap());
    enforcer.release(done.notice(35).unwrap());
    enforcer.park(done.notice(25).unwrap());
    let mut ingress = enforcer.reserve(account_b, 0, 30, Flow::Ingress).unwrap();
    enforcer.commit(ingress.notice(30).unwrap());
    drop(b);
    let mut late = enforcer.reserve(account_b, 30, 12, Flow::Ingress).unwrap();
    enforcer.commit(late.notice(12).unwrap());
    let mut live = enforcer.reserve(account_a, 100, 50, Flow::Egress).unwrap();
    enforcer.settle(live.notice(10).unwrap());
    let before = enforcer.owner_view(&who).unwrap();

    let (sink, _) = collect(Duration::ZERO, None);
    let exporter = Exporter::new(Arc::clone(&enforcer), LineOut::spawn(sink).unwrap(), Duration::from_secs(1));
    let snapshot = exporter.build().await.unwrap();
    assert_eq!(snapshot.process_generation, 77);
    let whole = assemble(&snapshot);
    assert_eq!(enforcer.owner_view(&who).unwrap(), before, "export changed counters");
    let owner = whole.owners().next().unwrap();
    let mut sum = [0u64; 3];
    for flows in whole.rooms().flat_map(|r| [r.ingress, r.egress]).chain([owner.retained_ingress, owner.retained_egress]) {
        for k in 0..3 {
            sum[k] += flows[k];
        }
    }
    assert_eq!(sum, [owner.settled, owner.released, owner.parked]);
    assert_eq!((owner.settled, owner.released, owner.parked), (92, 35, 25));
    assert_eq!((owner.live, owner.live_receipts), (40, 1));
    assert_eq!(owner.reserved, owner.settled + owner.released + owner.live + owner.parked);
    assert_eq!(whole.complete.live_bytes, 40);
    assert_eq!(owner.retained_ingress, [12, 0, 0]);
    enforcer.settle(live.notice(40).unwrap());
    assert_eq!(enforcer.owner_view(&who).unwrap().totals.live_outstanding, 0);
    drop(snapshot);
    drop(a);
}

fn snapshot_lines(snapshot: &Snapshot) -> Vec<Vec<u8>> {
    snapshot.lines().map(<[u8]>::to_vec).collect()
}

fn feed(lines: &[Vec<u8>]) -> Result<(), Reject> {
    let mut assembler = Assembler::default();
    let mut last = Ok(None);
    for line in lines {
        last = assembler.push(line);
        if last.is_err() {
            return last.map(|_| ());
        }
    }
    match last {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(Reject::Incomplete),
        Err(err) => Err(err),
    }
}

fn owners_book(generation: u64, owners: u32) -> OwnerBook {
    let book = OwnerBook::with_owner_cap(512, generation).unwrap();
    for o in 0..owners {
        let account = book.admit(&owner_bytes(o)).unwrap();
        if o % 50 == 0 {
            book.open_root(account, format!("t/x/{o}").as_bytes()).unwrap();
        }
    }
    book
}

#[test]
fn assembler_rejects_partial_mixed_duplicate_and_unmarked_sequences() {
    let book = owners_book(42, 400);
    let first = snapshot_lines(&construct(&book, 1, 0).unwrap());
    let second = snapshot_lines(&construct(&book, 2, 0).unwrap());
    let other = snapshot_lines(&construct(&owners_book(43, 400), 1, 0).unwrap());
    let n = first.len();
    assert!(n >= 4, "{n} batches");
    assert_eq!(feed(&first), Ok(()));
    let mut holed = first.clone();
    holed.remove(1);
    assert_eq!(feed(&holed), Err(Reject::Incomplete));
    let mut mixed = first.clone();
    mixed[1] = second[1].clone();
    assert_eq!(feed(&mixed), Err(Reject::Mixed));
    let mut regen = first.clone();
    regen[2] = other[2].clone();
    assert_eq!(feed(&regen), Err(Reject::Mixed));
    let mut dup = first.clone();
    dup.insert(2, first[1].clone());
    assert_eq!(feed(&dup), Err(Reject::Duplicate));
    assert_eq!(feed(&first[..n - 1]), Err(Reject::Incomplete));
    assert_eq!(feed(&first[1..]), Err(Reject::Incomplete));
    let marker = String::from_utf8(first[n - 1].clone()).unwrap();
    let mut tampered = first[..n - 1].to_vec();
    tampered.push(marker.replace("\"owners\":400", "\"owners\":401").into_bytes());
    assert_eq!(feed(&tampered), Err(Reject::Incomplete));
}

fn header(index: u64, total: u64) -> String {
    format!("{{\"format\":1,\"units\":\"bytes\",\"process_generation\":9,\"snapshot_id\":1,\"batch_index\":{index},\"total_batches\":{total}")
}

fn marker(owners: u64, rooms: u64) -> String {
    format!(
        ",\"complete\":{{\"owners\":{owners},\"max_owners\":4096,\"owner_table_full\":false,\"rooms\":{rooms},\"rooms_omitted\":0,\"room_bytes_omitted\":0,\"live_receipts\":0,\"live_bytes\":0,\"parked_receipts\":0,\"parked_bytes\":0,\"export_failures\":0}}}}"
    )
}

/// Review 28bd2d0d R5: malformed shapes never become a complete snapshot.
#[test]
fn assembler_rejects_malformed_shapes_and_fields() {
    let good_owner = format!(
        "{{\"owner\":\"{}\",\"account\":1,\"reserved\":0,\"settled\":0,\"released\":0,\"live\":0,\"live_receipts\":0,\"parked\":0,\"parked_receipts\":0,\"ingress_residue\":0,\"egress_residue\":0,\"rooms_collapsed\":0,\"retained_ingress\":[0,0,0],\"retained_egress\":[0,0,0],\"sessions\":0,\"rooms\":0}}",
        bs58::encode([5u8; 32]).into_string()
    );
    let good_room = "{\"account\":1,\"slot\":0,\"generation\":1,\"root\":\"t/x\",\"ingress\":[0,0,0],\"egress\":[0,0,0],\"sessions\":0}";
    let line = |body: &str| format!("{}{body}", header(0, 2)).into_bytes();
    let end = |owners, rooms| format!("{}{}", header(1, 2), marker(owners, rooms)).into_bytes();
    // Accepted shape, for contrast.
    assert_eq!(feed(&[line(&format!(",\"owners\":[{good_owner}],\"rooms\":[{good_room}]}}")), end(1, 1)]), Ok(()));
    let cases: Vec<(&str, Vec<Vec<u8>>, Reject)> = vec![
        ("owners not an array", vec![line(",\"owners\":\"lost\",\"rooms\":false}"), end(0, 0)], Reject::Schema),
        ("missing rooms", vec![line(",\"owners\":[1]}"), end(0, 0)], Reject::Schema),
        ("missing rooms with valid owner", vec![line(&format!(",\"owners\":[{good_owner}]}}")), end(1, 0)], Reject::Schema),
        ("empty batch", vec![line(",\"owners\":[],\"rooms\":[]}"), end(0, 0)], Reject::Shape),
        ("non-object entries", vec![line(",\"owners\":[1,2,3],\"rooms\":[]}"), end(3, 0)], Reject::Schema),
        ("extra field", vec![line(&format!(",\"owners\":[{good_owner}],\"rooms\":[],\"extra\":1}}")), end(1, 0)], Reject::Schema),
        ("duplicate field", vec![line(&format!(",\"owners\":[{good_owner}],\"owners\":[],\"rooms\":[]}}")), end(1, 0)], Reject::Schema),
        (
            "row extra field",
            vec![line(&format!(",\"owners\":[{}],\"rooms\":[]}}", good_owner.replace("\"rooms\":0}", "\"rooms\":0,\"x\":1}"))), end(1, 0)],
            Reject::Schema,
        ),
        (
            "bad owner id",
            vec![line(&format!(",\"owners\":[{}],\"rooms\":[]}}", good_owner.replace(&bs58::encode([5u8; 32]).into_string(), "abc"))), end(1, 0)],
            Reject::Shape,
        ),
        ("empty root", vec![line(&format!(",\"owners\":[],\"rooms\":[{}]}}", good_room.replace("t/x", ""))), end(0, 1)], Reject::Shape),
        (
            "payload on the marker",
            vec![line(&format!(",\"owners\":[{good_owner}],\"rooms\":[]}}")), format!("{},\"owners\":[]{}", header(1, 2), marker(1, 0)).into_bytes()],
            Reject::Schema,
        ),
        ("marker early", vec![format!("{}{}", header(0, 2), marker(0, 0)).into_bytes()], Reject::Shape),
        (
            "units",
            vec![line(&format!(",\"owners\":[{good_owner}],\"rooms\":[]}}")).replace_units(), end(1, 0)],
            Reject::Header,
        ),
        (
            "owners after rooms",
            vec![
                format!("{},\"owners\":[],\"rooms\":[{good_room}]}}", header(0, 3)).into_bytes(),
                format!("{},\"owners\":[{good_owner}],\"rooms\":[]}}", header(1, 3)).into_bytes(),
                format!("{}{}", header(2, 3), marker(1, 1)).into_bytes(),
            ],
            Reject::Shape,
        ),
    ];
    for (name, lines, want) in cases {
        assert_eq!(feed(&lines), Err(want), "{name}");
    }
}

trait ReplaceUnits {
    fn replace_units(self) -> Vec<u8>;
}

impl ReplaceUnits for Vec<u8> {
    fn replace_units(self) -> Vec<u8> {
        String::from_utf8(self).unwrap().replace("\"units\":\"bytes\"", "\"units\":\"bits\"").into_bytes()
    }
}

/// Review 28bd2d0d R4: an oversized line is refused before parsing; decoded
/// rows are capped by capacity; a maximal real snapshot stays under the cap.
#[test]
fn assembler_bounds_input_and_decoded_storage() {
    let mut huge = header(0, 2).into_bytes();
    huge.extend_from_slice(b",\"owners\":[");
    for i in 0..1_000_000 {
        if i > 0 {
            huge.push(b',');
        }
        huge.push(b'1');
    }
    huge.extend_from_slice(b"],\"rooms\":[]}");
    assert!(huge.len() > 1_900_000);
    let mut assembler = Assembler::default();
    assert_eq!(assembler.push(&huge), Err(Reject::TooLarge));
    assert_eq!(assembler.retained(), 0);

    let book = book(MAX_OWNERS);
    for o in 0..MAX_OWNERS as u32 {
        let account = book.admit(&owner_bytes(o)).unwrap();
        book.open_root(account, &vec![b'r'; ROOT_BYTES]).unwrap();
    }
    let snapshot = construct(&book, 1, 0).unwrap();
    let mut assembler = Assembler::default();
    let mut peak = 0;
    let mut whole = None;
    for line in snapshot.lines() {
        if let Some(done) = assembler.push(line).unwrap() {
            whole = Some(done);
        }
        peak = peak.max(assembler.retained());
    }
    assert!(peak <= DECODED_MAX, "retained {peak}");
    assert_eq!(whole.unwrap().owner_count(), MAX_OWNERS);
    eprintln!("ASSEMBLER_RETAINED peak={peak} cap={DECODED_MAX}");
}

/// Review 28bd2d0d R3: locked, durable, fail-closed process generations.
#[test]
fn process_generation_is_unique_or_refused() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let record = dir.path().join("owner-book-generation");
    let first = next_process_generation(dir.path()).unwrap();
    let second = next_process_generation(dir.path()).unwrap();
    assert_eq!(second, first + 1);
    assert_eq!(std::fs::read_to_string(&record).unwrap(), format!("{second}\n"));
    assert_eq!(std::fs::metadata(&record).unwrap().permissions().mode() & 0o777, 0o600);

    // Corrupt record: refused, unchanged.
    std::fs::write(&record, "garbage").unwrap();
    assert!(matches!(next_process_generation(dir.path()), Err(GenerationError::Corrupt)));
    assert_eq!(std::fs::read_to_string(&record).unwrap(), "garbage");
    for bad in ["", "\n", "12 ", "+5", "-1", "99999999999999999999999"] {
        std::fs::write(&record, bad).unwrap();
        assert!(matches!(next_process_generation(dir.path()), Err(GenerationError::Corrupt)), "{bad:?}");
    }

    // Exhausted: the last value is refused, never wrapped or reset.
    std::fs::write(&record, format!("{}\n", u64::MAX - 1)).unwrap();
    assert!(matches!(next_process_generation(dir.path()), Err(GenerationError::Exhausted)));
    std::fs::write(&record, format!("{}\n", u64::MAX)).unwrap();
    assert!(matches!(next_process_generation(dir.path()), Err(GenerationError::Exhausted)));

    // Write failure (the reviewer's probe: a directory at the temp path): refused
    // every time, the record unchanged, no repeated value handed out.
    let base = u64::MAX - 1_000;
    std::fs::write(&record, format!("{base}\n")).unwrap();
    let tmp = dir.path().join("owner-book-generation.tmp");
    std::fs::create_dir(&tmp).unwrap();
    assert!(matches!(next_process_generation(dir.path()), Err(GenerationError::Write(_))));
    assert!(matches!(next_process_generation(dir.path()), Err(GenerationError::Write(_))));
    assert_eq!(std::fs::read_to_string(&record).unwrap(), format!("{base}\n"));
    std::fs::remove_dir(&tmp).unwrap();
    assert_eq!(next_process_generation(dir.path()).unwrap(), base + 1);

    // Symlinked or group-writable record: refused.
    let elsewhere = dir.path().join("elsewhere");
    std::fs::write(&elsewhere, "5\n").unwrap();
    std::fs::remove_file(&record).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &record).unwrap();
    assert!(matches!(next_process_generation(dir.path()), Err(GenerationError::Permissions)));
    std::fs::remove_file(&record).unwrap();
    std::fs::write(&record, "5\n").unwrap();
    std::fs::set_permissions(&record, std::fs::Permissions::from_mode(0o660)).unwrap();
    assert!(matches!(next_process_generation(dir.path()), Err(GenerationError::Permissions)));
    std::fs::set_permissions(&record, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(next_process_generation(dir.path()).unwrap(), 6);

    // Read-only directory: refused, not reused (skipped as root, which ignores modes).
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } != 0 {
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
        assert!(next_process_generation(dir.path()).is_err());
        assert!(next_process_generation(dir.path()).is_err());
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(std::fs::read_to_string(&record).unwrap(), "6\n");
    }

    // Concurrent starts in one process (separate descriptions, one flock).
    let values: Vec<u64> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..32).map(|_| scope.spawn(|| next_process_generation(dir.path()).unwrap())).collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let mut sorted = values.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, (7..39).collect::<Vec<u64>>(), "{values:?}");
}

/// Review 28bd2d0d R2: a real OS pipe nobody reads. The single writer blocks on
/// the first line that does not fit; the snapshot fails within its bound; the
/// next snapshot fails without a second writer; draining the pipe finishes that
/// one line whole, and the output is still usable.
#[test]
fn saturated_os_pipe_blocks_one_writer_and_bounds_every_wait() {
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let (read, write) = pipe();
    let enforcer = enforcer_with(600);
    let out = LineOut::spawn(Box::new(FdSink::new(std::os::fd::AsRawFd::as_raw_fd(&write)))).unwrap();
    let exporter = runtime.block_on(async { Exporter::new(enforcer, Arc::clone(&out), Duration::from_millis(100)) });
    let (failed_first, failed_second, waited) = runtime.block_on(async {
        let first = exporter.build().await.unwrap();
        assert!(first.encoded_len() > 128 * 1024, "snapshot {} bytes must overfill the pipe", first.encoded_len());
        let started = StdInstant::now();
        let a = exporter.transmit(first, None).await;
        assert!(exporter.writer_busy(), "the writer should be blocked in write(2)");
        let second = exporter.build().await.unwrap();
        let b = exporter.transmit(second, None).await;
        (a, b, started.elapsed())
    });
    assert!(!failed_first && !failed_second);
    assert!(waited < Duration::from_secs(1), "waited {waited:?}");
    assert_eq!(exporter.export_failures(), 2);
    // Drain the pipe: the blocked line completes whole; nothing else started.
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        std::io::Read::read_to_end(&mut std::fs::File::from(read), &mut out).unwrap();
        out
    });
    let idle = StdInstant::now() + Duration::from_secs(5);
    while exporter.writer_busy() && StdInstant::now() < idle {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!exporter.writer_busy(), "the blocked write never finished");
    drop(write);
    let out = reader.join().unwrap();
    assert!(out.ends_with(b"\n"), "a line was cut");
    let lines: Vec<&[u8]> = out.split(|&b| b == b'\n').filter(|l| !l.is_empty()).collect();
    assert!(lines.len() >= 2);
    for line in &lines {
        assert!(line.starts_with(LINE_PREFIX.as_bytes()));
        let body = &line[LINE_PREFIX.len()..];
        assert!(serde_json::from_slice::<serde_json::Value>(body).is_ok(), "garbled line");
    }
    eprintln!("PIPE_SATURATION lines_written={} bytes={} waited={waited:?}", lines.len(), out.len());
    let started = StdInstant::now();
    drop(runtime);
    assert!(started.elapsed() < Duration::from_millis(500), "runtime drop waited {:?}", started.elapsed());
}

/// Export lines and log lines from several threads, each above `PIPE_BUF`,
/// through one real pipe: every line arrives whole.
#[test]
fn export_and_log_lines_never_interleave() {
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let (read, write) = pipe();
    let fd = std::os::fd::AsRawFd::as_raw_fd(&write);
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        std::io::Read::read_to_end(&mut std::fs::File::from(read), &mut out).unwrap();
        out
    });
    let out = LineOut::spawn(Box::new(FdSink::new(fd))).unwrap();
    let exporter = Exporter::new(enforcer_with(300), Arc::clone(&out), Duration::from_secs(5));
    let log_line = |t: usize| format!("log {t} {}\n", "x".repeat(6000));
    std::thread::scope(|scope| {
        for t in 0..4 {
            let out = Arc::clone(&out);
            scope.spawn(move || {
                let writer = LogWriter::new(out);
                for _ in 0..50 {
                    let mut guard = tracing_subscriber::fmt::MakeWriter::make_writer(&writer);
                    guard.write_all(log_line(t).as_bytes()).unwrap();
                }
            });
        }
        runtime.block_on(async {
            for _ in 0..5 {
                let snapshot = exporter.build().await.unwrap();
                assert!(exporter.transmit(snapshot, None).await);
            }
        });
    });
    assert!(out.flush(Duration::from_secs(5)));
    let dropped = out.dropped();
    drop(exporter);
    drop(runtime);
    drop(write);
    let out = reader.join().unwrap();
    let (mut logs, mut export, mut notes) = (0, Vec::new(), 0u64);
    for line in out.split_inclusive(|&b| b == b'\n') {
        if line.starts_with(b"log ") {
            let t = (line[4] - b'0') as usize;
            assert_eq!(line, log_line(t).as_bytes(), "log line damaged");
            logs += 1;
        } else if let Some(rest) = line.strip_prefix(b"mjolnir-relay: ") {
            let text = std::str::from_utf8(rest).unwrap();
            notes += text.split(' ').next().unwrap().parse::<u64>().unwrap();
        } else {
            export.push(line.to_vec());
        }
    }
    // Every log line arrived whole or was dropped and reported in-band.
    assert_eq!(logs + dropped, 200, "logs {logs} dropped {dropped}");
    assert_eq!(notes, dropped);
    assert_eq!(assemble_framed(&export).len(), 5, "export lines damaged");
}

/// Review 5d82195d R2: with export blocked on a real pipe nobody reads, a
/// running service keeps going. On a one-worker runtime an async heartbeat
/// keeps ticking and ordinary `tracing` events keep returning at once (dropped
/// and counted, never blocking), a second export fails within its bound with
/// no new writer, and shutdown returns by its deadline. Draining the pipe then
/// shows only whole lines and the in-band drop report.
#[test]
fn blocked_export_never_stalls_logging_or_async_workers() {
    let spawned_before = writers_spawned();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let (read, write) = pipe();
    let out = LineOut::spawn(Box::new(FdSink::new(std::os::fd::AsRawFd::as_raw_fd(&write)))).unwrap();
    let subscriber = log_subscriber(Arc::clone(&out));
    let _default = tracing::subscriber::set_default(subscriber);
    let exporter = runtime.block_on(async {
        Exporter::start(enforcer_with(600), Arc::clone(&out), Duration::from_secs(3600), Duration::from_millis(100))
    });
    let report = runtime.block_on(async {
        let first = exporter.build().await.unwrap();
        assert!(!exporter.transmit(first, None).await, "the unread pipe must block export");
        assert!(exporter.writer_busy());
        // The relay keeps running: heartbeat plus ordinary logging, same worker.
        let ticks = Arc::new(AtomicU64::new(0));
        let beat = {
            let ticks = Arc::clone(&ticks);
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                    ticks.fetch_add(1, Ordering::SeqCst);
                }
            })
        };
        let mut slowest = Duration::ZERO;
        for n in 0..12_000u32 {
            let started = StdInstant::now();
            tracing::info!(n, "relay event while the journal is full");
            slowest = slowest.max(started.elapsed());
            if n % 100 == 0 {
                tokio::task::yield_now().await;
            }
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        let beats = ticks.load(Ordering::SeqCst);
        let second = exporter.build().await.unwrap();
        let started = StdInstant::now();
        assert!(!exporter.transmit(second, None).await);
        let second_took = started.elapsed();
        let started = StdInstant::now();
        exporter.shutdown(Duration::from_millis(200)).await;
        let shutdown_took = started.elapsed();
        // The cleanup path after export shutdown logs too, and returns.
        tracing::warn!("could not clear the guest relay locator at exit");
        beat.abort();
        (beats, slowest, second_took, shutdown_took)
    });
    let (beats, slowest, second_took, shutdown_took) = report;
    let dropped = out.dropped();
    eprintln!(
        "LOG_ISOLATION beats={beats} slowest_log={slowest:?} second_export={second_took:?} shutdown={shutdown_took:?} dropped={dropped}"
    );
    assert!(beats >= 30, "heartbeat stalled: {beats}");
    assert!(slowest < Duration::from_millis(20), "a log call blocked for {slowest:?}");
    assert!(second_took < Duration::from_millis(400), "second export took {second_took:?}");
    assert!(shutdown_took < Duration::from_millis(400), "shutdown took {shutdown_took:?}");
    assert!(dropped > 0, "the log queue never filled");
    assert_eq!(writers_spawned() - spawned_before, 1, "a second writer was started");
    // Drain: everything that reached the pipe is whole lines.
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut std::fs::File::from(read), &mut bytes).unwrap();
        bytes
    });
    assert!(out.flush(Duration::from_secs(10)), "the writer did not drain");
    drop(write);
    let bytes = reader.join().unwrap();
    assert!(bytes.ends_with(b"\n"));
    let mut saw_note = false;
    for line in bytes.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
        if let Some(body) = line.strip_prefix(LINE_PREFIX.as_bytes()) {
            assert!(serde_json::from_slice::<serde_json::Value>(body).is_ok(), "garbled export line");
        } else if line.starts_with(b"mjolnir-relay: ") {
            saw_note = true;
        } else {
            let text = std::str::from_utf8(line).expect("utf-8 log line");
            assert!(text.contains("relay event") || text.contains("guest relay locator"), "garbled log line: {text}");
        }
    }
    assert!(saw_note, "drops were not reported in-band");
    drop(runtime);
}

/// A write error mid-snapshot ends that snapshot, marks the output broken, and
/// every later snapshot fails at once; each counts once; counters unchanged.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn partial_write_stops_the_snapshot_and_breaks_the_output() {
    let enforcer = enforcer_with(300);
    let before = enforcer.book().copy_rows(|_| true).unwrap();
    let (sink, lines) = collect(Duration::ZERO, Some(2));
    let exporter = Exporter::new(Arc::clone(&enforcer), LineOut::spawn(sink).unwrap(), Duration::from_secs(2));
    let snapshot = exporter.build().await.unwrap();
    assert!(snapshot.line_count() > 3);
    assert!(!exporter.transmit(snapshot, None).await);
    assert_eq!(lines.lock().unwrap().len(), 2);
    assert!(exporter.output_broken());
    let next = exporter.build().await.unwrap();
    assert!(!exporter.transmit(next, None).await);
    assert_eq!(lines.lock().unwrap().len(), 2);
    assert_eq!(exporter.export_failures(), 2);
    assert_eq!(enforcer.book().copy_rows(|_| true).unwrap(), before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn backpressure_keeps_two_newest_and_counts_each_drop() {
    let (sink, _) = collect(Duration::ZERO, None);
    let exporter = Exporter::new(enforcer_with(10), LineOut::spawn(sink).unwrap(), Duration::from_secs(1));
    for _ in 0..5 {
        let snapshot = exporter.build().await.unwrap();
        exporter.enqueue(snapshot);
    }
    assert_eq!(exporter.pending(), PENDING);
    assert_eq!(exporter.export_failures(), 3);
    let ids: Vec<u64> = std::iter::from_fn(|| exporter.dequeue()).map(|s| s.snapshot_id).collect();
    assert_eq!(ids, vec![4, 5]);
    assert_eq!(exporter.export_failures(), 5, "dequeued and dropped unsent snapshots count");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn snapshot_id_exhaustion_fails_closed() {
    let (sink, _) = collect(Duration::ZERO, None);
    let exporter = Exporter::new(enforcer_with(10), LineOut::spawn(sink).unwrap(), Duration::from_secs(1));
    exporter.set_next_id(Some(u64::MAX));
    let last = exporter.build().await.unwrap();
    assert_eq!(last.snapshot_id, u64::MAX);
    assert!(exporter.build().await.is_none());
    assert!(exporter.build().await.is_none());
    assert_eq!(exporter.export_failures(), 2);
    drop(last);
    assert_eq!(exporter.export_failures(), 3);
}

/// Periodic export into a slow writer, then shutdown with builds and writes in
/// flight: shutdown returns by its deadline, the tasks are joined, and every
/// issued snapshot is either sent or counted exactly once.
#[test]
fn shutdown_quiesces_and_accounts_every_snapshot_once() {
    for (delay, deadline) in [(Duration::from_millis(5), Duration::from_secs(2)), (Duration::from_millis(40), Duration::from_millis(150))] {
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let (sink, lines) = collect(delay, None);
        let exporter = runtime
            .block_on(async {
                Exporter::start(enforcer_with(1_200), LineOut::spawn(sink).unwrap(), Duration::from_millis(20), Duration::from_millis(200))
            });
        let (sent, took) = runtime.block_on(async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            let started = StdInstant::now();
            let sent = exporter.shutdown(deadline).await;
            (sent, started.elapsed())
        });
        assert!(took < deadline + Duration::from_millis(100), "shutdown took {took:?} for {deadline:?}");
        // A build aborted at the deadline finishes on its blocking thread and is
        // dropped there; wait for that, then check the books.
        std::thread::sleep(Duration::from_millis(500));
        let issued = exporter.snapshots_issued();
        assert!(issued >= 3, "issued {issued}");
        assert_eq!(issued, exporter.snapshots_sent() + exporter.export_failures(), "sent {} failed {} sent_final {sent}", exporter.snapshots_sent(), exporter.export_failures());
        let (complete, partial) = assemble_tolerant(&lines.lock().unwrap());
        assert_eq!(complete.len() as u64, exporter.snapshots_sent());
        eprintln!(
            "SHUTDOWN deadline={deadline:?} took={took:?} issued={issued} sent={} failures={} partial_sequences={partial} final_sent={sent}",
            exporter.snapshots_sent(),
            exporter.export_failures()
        );
        drop(runtime);
    }
}

/// A writer blocked for good: shutdown returns at its deadline and dropping the
/// runtime does not wait for the writer.
#[test]
fn blocked_writer_never_holds_shutdown_or_runtime_drop() {
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let (sink, _) = collect(Duration::from_secs(30), None);
    let exporter = runtime
        .block_on(async {
            Exporter::start(enforcer_with(50), LineOut::spawn(sink).unwrap(), Duration::from_millis(20), Duration::from_millis(100))
        });
    let took = runtime.block_on(async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let started = StdInstant::now();
        assert!(!exporter.shutdown(Duration::from_millis(200)).await);
        started.elapsed()
    });
    assert!(took < Duration::from_millis(400), "shutdown took {took:?}");
    let started = StdInstant::now();
    drop(runtime);
    assert!(started.elapsed() < Duration::from_millis(500), "runtime drop waited {:?}", started.elapsed());
}

/// A sink that blocks every write until released.
struct Gate {
    open: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    lines: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl Sink for Gate {
    fn write_line(&mut self, line: &[u8]) -> io::Result<()> {
        let (lock, cvar) = &*self.open;
        let mut open = lock.lock().unwrap();
        while !*open {
            open = cvar.wait(open).unwrap();
        }
        self.lines.lock().unwrap().push(line.to_vec());
        Ok(())
    }
}

fn gate() -> (Box<dyn Sink>, Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>, Arc<Mutex<Vec<Vec<u8>>>>) {
    let open = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
    let lines = Arc::new(Mutex::new(Vec::new()));
    (Box::new(Gate { open: Arc::clone(&open), lines: Arc::clone(&lines) }), open, lines)
}

fn release(open: &(std::sync::Mutex<bool>, std::sync::Condvar)) {
    *open.0.lock().unwrap() = true;
    open.1.notify_all();
}

/// Review c3917748 R2: an export cancelled while it waits for a queue slot
/// (every slot holds a log line) frees the export slot; once the logs drain a
/// new export is written. No second writer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn export_cancelled_before_enqueue_frees_its_slot() {
    let spawned = writers_spawned();
    let (sink, open, lines) = gate();
    let out = LineOut::spawn(sink).unwrap();
    // The writer takes one entry and blocks on it; fill every other slot.
    for n in 0..(LINE_SLOTS + 8) {
        out.log(format!("log {n}\n").into_bytes());
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(out.log_counts().dropped_at_offer > 0, "the queue never filled");
    let cancelled = tokio::time::timeout(
        Duration::from_millis(50),
        out.export(b"first export\n".to_vec(), Instant::now() + Duration::from_secs(10)),
    )
    .await;
    assert!(cancelled.is_err(), "the export should still be waiting for a slot");
    assert!(!out.export_busy(), "a cancelled export kept the slot");
    release(&open);
    assert!(out.flush(Duration::from_secs(5)));
    assert_eq!(out.export(b"second export\n".to_vec(), Instant::now() + Duration::from_secs(2)).await, Sent::Written);
    assert!(!out.export_busy());
    let written = lines.lock().unwrap();
    assert!(written.iter().any(|l| l == b"second export\n"));
    assert!(!written.iter().any(|l| l == b"first export\n"), "a cancelled-before-enqueue line was written");
    assert_eq!(writers_spawned() - spawned, 1);
}

/// An export cancelled after it was queued: the writer still owns the slot and
/// writes that line whole; a newer request waits for it instead of starting a
/// second write; the old acknowledgement does not free the newer request.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn export_cancelled_in_flight_keeps_the_writer_owner() {
    let (sink, open, lines) = gate();
    let out = LineOut::spawn(sink).unwrap();
    let cancelled = tokio::time::timeout(
        Duration::from_millis(50),
        out.export(b"in flight\n".to_vec(), Instant::now() + Duration::from_secs(10)),
    )
    .await;
    assert!(cancelled.is_err());
    assert!(out.export_busy(), "the writer owns the queued line");
    // A newer request cannot take the slot while the old line is unwritten.
    assert_eq!(out.export(b"too soon\n".to_vec(), Instant::now() + Duration::from_millis(50)).await, Sent::Late);
    let out2 = Arc::clone(&out);
    let newer = tokio::spawn(async move { out2.export(b"newer\n".to_vec(), Instant::now() + Duration::from_secs(5)).await });
    tokio::time::sleep(Duration::from_millis(30)).await;
    release(&open);
    assert_eq!(newer.await.unwrap(), Sent::Written);
    assert!(out.flush(Duration::from_secs(2)));
    assert!(!out.export_busy());
    let written = lines.lock().unwrap().clone();
    assert_eq!(written, vec![b"in flight\n".to_vec(), b"newer\n".to_vec()]);
}

/// Review c3917748 R2: every log line is written, dropped at offer, or lost
/// after acceptance, exactly once; the byte reservation never underflows.
#[test]
fn log_loss_accounting_is_exact_and_saturating() {
    let (sink, lines) = collect(Duration::ZERO, Some(1));
    let out = LineOut::spawn(sink).unwrap();
    for n in 0..5 {
        out.log(format!("line {n}\n").into_bytes());
    }
    assert!(out.flush(Duration::from_secs(2)));
    assert!(out.broken());
    let counts = out.log_counts();
    assert_eq!(counts.accepted, 5);
    assert_eq!(counts.written, 1);
    assert_eq!(counts.lost_after_accept, 4, "{counts:?}");
    assert_eq!(out.queued_log_bytes(), 0);
    // After the break: refused at offer, no reservation, no underflow.
    out.log(b"late\n".to_vec());
    let counts = out.log_counts();
    assert_eq!((counts.accepted, counts.dropped_at_offer), (5, 1));
    assert_eq!(out.queued_log_bytes(), 0);
    assert_eq!(out.dropped(), 5);
    assert_eq!(lines.lock().unwrap().len(), 1);
    // Saturation, not wrap.
    out.shared.dropped_at_offer.store(u64::MAX, Ordering::SeqCst);
    out.log(b"more\n".to_vec());
    assert_eq!(out.log_counts().dropped_at_offer, u64::MAX);
    assert_eq!(out.dropped(), u64::MAX);
    // Capacity, not length, is reserved: a line whose buffer is larger than the
    // queue is dropped at offer even if its text is short.
    let (sink, _) = collect(Duration::ZERO, None);
    let fresh = LineOut::spawn(sink).unwrap();
    let mut wide = Vec::with_capacity(LOG_QUEUE_BYTES + 1);
    wide.extend_from_slice(b"x\n");
    fresh.log(wide);
    assert_eq!(fresh.log_counts().dropped_at_offer, 1);
    assert_eq!(fresh.queued_log_bytes(), 0);
}
