//! Real heap, measured: a counting global allocator around `export::construct`
//! at the maximum shape (4096 owners x 64 roots of control characters). The
//! peak of live bytes allocated during construction, above the book that
//! already exists, must stay inside the 16 MiB budget, and so must what the
//! completed snapshot keeps. Its own binary, so no other test allocates here.
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            let now = LIVE.fetch_add(layout.size(), Ordering::SeqCst) + layout.size();
            PEAK.fetch_max(now, Ordering::SeqCst);
        }
        ptr
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::SeqCst);
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new: usize) -> *mut u8 {
        let out = unsafe { System.realloc(ptr, layout, new) };
        if !out.is_null() {
            if new > layout.size() {
                let now = LIVE.fetch_add(new - layout.size(), Ordering::SeqCst) + (new - layout.size());
                PEAK.fetch_max(now, Ordering::SeqCst);
            } else {
                LIVE.fetch_sub(layout.size() - new, Ordering::SeqCst);
            }
        }
        out
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

/// Tests in this binary share the counting allocator; run them one at a time.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[test]
fn construct_peak_and_kept_snapshot_stay_inside_the_budget() {
    let _serial = serial();
    use mjolnir_relay::export::{construct, BUDGET};
    let book = mjolnir_relay::OwnerBook::with_owner_cap(4096, 3).unwrap();
    for o in 0..4096u32 {
        let mut owner = [9u8; 32];
        owner[..4].copy_from_slice(&o.to_be_bytes());
        let account = book.admit(&owner).unwrap();
        for r in 0..64u32 {
            let mut root = format!("t/{o}/{r}/").into_bytes();
            root.resize(200, 0x01);
            book.open_root(account, &root).unwrap();
        }
    }
    // Same shape with 4096-byte roots: room detail is fewer, larger rooms.
    let wide = mjolnir_relay::OwnerBook::with_owner_cap(4096, 4).unwrap();
    for o in 0..4096u32 {
        let mut owner = [8u8; 32];
        owner[..4].copy_from_slice(&o.to_be_bytes());
        let account = wide.admit(&owner).unwrap();
        for r in 0..4u32 {
            let mut root = format!("t/{o}/{r}/").into_bytes();
            root.resize(4096, 0x02);
            wide.open_root(account, &root).unwrap();
        }
    }
    for (name, book) in [("200-byte roots", &book), ("4096-byte roots", &wide)] {
        let base = LIVE.load(Ordering::SeqCst);
        PEAK.store(base, Ordering::SeqCst);
        let snapshot = construct(book, 1, 0).unwrap();
        let peak = PEAK.load(Ordering::SeqCst) - base;
        let kept = LIVE.load(Ordering::SeqCst) - base;
        let (accounted, encoded, lines) = (snapshot.peak_accounted, snapshot.encoded_len(), snapshot.line_count());
        drop(snapshot);
        // Read before printing: libtest's output capture allocates too.
        let after = LIVE.load(Ordering::SeqCst);
        eprintln!(
            "ALLOC {name}: peak_live={peak} kept={kept} budget={BUDGET} accounted={accounted} encoded={encoded} lines={lines} leaked={}",
            after.saturating_sub(base)
        );
        assert!(peak <= BUDGET, "{name}: construction peak {peak} > {BUDGET}");
        assert!(kept <= BUDGET, "{name}: completed snapshot keeps {kept}");
        assert!(accounted <= BUDGET);
        assert_eq!(after, base, "{name}: construction leaked");
    }
}

fn header(index: u64, total: u64) -> String {
    format!("{{\"format\":1,\"units\":\"bytes\",\"process_generation\":9,\"snapshot_id\":1,\"batch_index\":{index},\"total_batches\":{total}")
}

fn owner_text(n: u32) -> String {
    let mut raw = [4u8; 32];
    raw[..4].copy_from_slice(&n.to_be_bytes());
    bs58::encode(raw).into_string()
}

/// Fill a batch line with `item(i)` rows until the next would pass 32 KiB.
fn fill(index: u64, total: u64, owners: bool, item: impl Fn(u32) -> String) -> Vec<u8> {
    let (open, close) = if owners { (",\"owners\":[", "],\"rooms\":[]}") } else { (",\"owners\":[],\"rooms\":[", "]}") };
    let mut line = format!("{}{open}", header(index, total));
    let mut i = 0;
    loop {
        let next = item(i);
        if line.len() + next.len() + 1 + close.len() > mjolnir_relay::export::BATCH_MAX {
            break;
        }
        if i > 0 {
            line.push(',');
        }
        line.push_str(&next);
        i += 1;
    }
    line.push_str(close);
    line.into_bytes()
}

fn room(root: &str) -> String {
    format!("{{\"account\":1,\"slot\":0,\"generation\":1,\"root\":{},\"ingress\":[0,0,0],\"egress\":[0,0,0],\"sessions\":0}}", serde_json::to_string(root).unwrap())
}

fn owner_row(n: u32, wide: bool) -> String {
    let v = if wide { u64::MAX.to_string() } else { "0".into() };
    format!(
        "{{\"owner\":\"{}\",\"account\":1,\"reserved\":{v},\"settled\":{v},\"released\":{v},\"live\":{v},\"live_receipts\":0,\"parked\":{v},\"parked_receipts\":0,\"ingress_residue\":{v},\"egress_residue\":{v},\"rooms_collapsed\":{v},\"retained_ingress\":[{v},{v},{v}],\"retained_egress\":[{v},{v},{v}],\"sessions\":0,\"rooms\":0}}",
        owner_text(n)
    )
}

/// Parse peak of one line on a fresh assembler, above what existed before.
fn parse_peak(line: &[u8]) -> (usize, bool) {
    let mut assembler = mjolnir_relay::export::Assembler::default();
    let before = LIVE.load(Ordering::SeqCst);
    PEAK.store(before, Ordering::SeqCst);
    let ok = assembler.push(line).is_ok();
    let peak = PEAK.load(Ordering::SeqCst) - before;
    drop(assembler);
    (peak, ok)
}

/// Review 5d82195d R4: the decoding headroom covers worst-case lines of at most
/// 32 KiB, and the whole operation, including a rejection, stays inside 16 MiB.
#[test]
fn assembler_parse_peak_stays_inside_headroom_and_budget() {
    let _serial = serial();
    use mjolnir_relay::export::{Assembler, Reject, DECODED_MAX, PARSE_HEADROOM};
    let shapes: Vec<(&str, Vec<u8>)> = vec![
        ("minimal rooms", fill(0, 2, false, |_| room("r"))),
        ("minimal owners", fill(0, 2, true, |i| owner_row(i, false))),
        ("wide owners", fill(0, 2, true, |i| owner_row(i, true))),
        ("escaped roots", fill(0, 2, false, |_| room(&"\u{1}".repeat(400)))),
        ("long plain roots", fill(0, 2, false, |_| room(&"r".repeat(4096)))),
        ("multibyte roots", fill(0, 2, false, |_| room(&"\u{1f600}".repeat(1000)))),
        ("error at the end", {
            let mut line = fill(0, 2, false, |_| room("r"));
            let at = line.len() - 2;
            line[at] = b'x';
            line
        }),
    ];
    let mut worst = 0;
    for (name, line) in &shapes {
        assert!(line.len() <= mjolnir_relay::export::BATCH_MAX, "{name}: {}", line.len());
        let (peak, ok) = parse_peak(line);
        eprintln!("PARSE {name}: line={} peak={peak} accepted={ok}", line.len());
        assert!(peak <= PARSE_HEADROOM, "{name}: parse peak {peak} > {PARSE_HEADROOM}");
        worst = worst.max(peak);
    }

    // The review's sequence: seven 4096-byte roots per line, total 1001, until
    // the assembler refuses. Lines are built before the baseline.
    let total = 1001;
    let lines: Vec<Vec<u8>> = (0..total - 1)
        .map(|i| {
            let rows: Vec<String> = (0..7).map(|k| room(&format!("{i}/{k}/{}", "r".repeat(4080)))).collect();
            format!("{},\"owners\":[],\"rooms\":[{}]}}", header(i, total), rows.join(",")).into_bytes()
        })
        .collect();
    let base = LIVE.load(Ordering::SeqCst);
    PEAK.store(base, Ordering::SeqCst);
    let mut assembler = Assembler::default();
    let mut refused_at = None;
    let mut retained_before = 0;
    for (i, line) in lines.iter().enumerate() {
        retained_before = assembler.retained();
        match assembler.push(line) {
            Ok(_) => {}
            Err(Reject::TooLarge) => {
                refused_at = Some(i);
                break;
            }
            Err(other) => panic!("batch {i}: {other:?}"),
        }
    }
    let peak = PEAK.load(Ordering::SeqCst) - base;
    let refused_at = refused_at.expect("the assembler never reached its cap");
    assert_eq!(assembler.retained(), 0, "a refusal keeps nothing");
    drop(assembler);
    let after = LIVE.load(Ordering::SeqCst) - base;
    eprintln!(
        "ASSEMBLER_LIMIT refused_at={refused_at} retained_before={retained_before} peak_live={peak} cap={DECODED_MAX} worst_line_parse={worst} headroom={PARSE_HEADROOM} leaked={after}"
    );
    assert!(peak <= DECODED_MAX, "assembler peak {peak} > {DECODED_MAX}");
    assert_eq!(after, 0);
    drop(lines);

    // An accepted maximal real snapshot also stays inside the cap.
    let book = mjolnir_relay::OwnerBook::with_owner_cap(4096, 5).unwrap();
    for o in 0..4096u32 {
        let mut owner = [5u8; 32];
        owner[..4].copy_from_slice(&o.to_be_bytes());
        let account = book.admit(&owner).unwrap();
        book.open_root(account, &vec![b'r'; 4096]).unwrap();
    }
    let snapshot = mjolnir_relay::export::construct(&book, 1, 0).unwrap();
    let lines: Vec<Vec<u8>> = snapshot.lines().map(<[u8]>::to_vec).collect();
    drop(snapshot);
    let base = LIVE.load(Ordering::SeqCst);
    PEAK.store(base, Ordering::SeqCst);
    let mut assembler = Assembler::default();
    let mut whole = None;
    for line in &lines {
        if let Some(done) = assembler.push(line).unwrap() {
            whole = Some(done);
        }
    }
    let whole = whole.expect("complete");
    let peak = PEAK.load(Ordering::SeqCst) - base;
    eprintln!("ASSEMBLER_ACCEPTED owners={} rooms={} peak_live={peak}", whole.owner_count(), whole.room_count());
    assert_eq!(whole.owner_count(), 4096);
    assert!(peak <= DECODED_MAX, "accepted peak {peak}");
}
