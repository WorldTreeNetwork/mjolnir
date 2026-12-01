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

/// Peak above the state before one push, and what the push kept.
fn push_peak(assembler: &mut mjolnir_relay::export::Assembler, line: &[u8]) -> (usize, usize, Result<bool, mjolnir_relay::export::Reject>) {
    let before = LIVE.load(Ordering::SeqCst);
    let retained_before = assembler.retained();
    PEAK.store(before, Ordering::SeqCst);
    let result = assembler.push(line).map(|done| done.is_some());
    let peak = PEAK.load(Ordering::SeqCst) - before;
    let kept = assembler.retained().saturating_sub(retained_before);
    (peak, kept, result)
}

/// Review c3917748 R4: decoding is measured before it allocates. A malformed
/// line allocates nothing; an accepted line allocates exactly what it keeps;
/// with a near-full assembler the whole operation stays inside 16 MiB.
#[test]
fn assembler_peak_is_exact_and_inside_the_cap() {
    let _serial = serial();
    use mjolnir_relay::export::{Assembler, Reject, BATCH_MAX, DECODED_MAX};
    let pad = |prefix: String, suffix: &str, fill: char| {
        let mut line = prefix;
        while line.len() + fill.len_utf8() + suffix.len() <= BATCH_MAX {
            line.push(fill);
        }
        line.push_str(suffix);
        line.into_bytes()
    };
    let head = r#"{"format":1,"units":"bytes","process_generation":9,"snapshot_id":1,"batch_index":0,"total_batches":2,"owners":[],"rooms":["#;
    let seq_row = r#"[1,0,1,"r",[0,0,0],[0,0,0],0]"#;
    let mut malformed: Vec<(String, Vec<u8>)> = Vec::new();
    // The review's lines: sequence-form rows then a DEL-filled wrong-type value.
    for n in [257usize, 513, 600, 1025] {
        let prefix = format!("{head}{},[\"", vec![seq_row; n].join(","));
        if prefix.len() + 4 < BATCH_MAX {
            malformed.push((format!("seq-rows-then-del-{n}"), pad(prefix, "\"]]}", '\u{7f}')));
        }
    }
    for c in ['\u{7f}', '\u{85}', '\u{202e}', 'a'] {
        malformed.push((format!("unknown-key-{c:?}"), pad("{\"".into(), "\":0}", c)));
        malformed.push((format!("wrong-number-{c:?}"), pad("{\"format\":\"".into(), "\"}", c)));
    }
    // Canonical rows, then one wrong-type row at the end, padded with DEL.
    let rows = vec![room("r"); 300].join(",");
    malformed.push((
        "canonical-rows-then-bad-account".into(),
        pad(format!("{head}{rows},{{\"account\":\""), "\"}]}", '\u{7f}'),
    ));
    for (name, line) in &malformed {
        assert!(line.len() <= BATCH_MAX, "{name} {}", line.len());
        let mut assembler = Assembler::default();
        let (peak, kept, result) = push_peak(&mut assembler, line);
        eprintln!("MALFORMED {name}: len={} peak={peak} result={result:?}", line.len());
        assert!(result.is_err(), "{name} accepted");
        assert_eq!((peak, kept), (0, 0), "{name}: a rejected line allocated");
    }
    // Accepted worst shapes: the most rows a 32 KiB line can hold.
    let accepted: Vec<(&str, Vec<u8>)> = vec![
        ("max minimal rooms", fill(0, 2, false, |_| room("r"))),
        ("max owners", fill(0, 2, true, |i| owner_row(i, false))),
        ("max escaped roots", fill(0, 2, false, |_| room(&"\u{1}".repeat(400)))),
        ("max multibyte roots", fill(0, 2, false, |_| room(&"\u{1f600}".repeat(1000)))),
    ];
    for (name, line) in &accepted {
        let mut assembler = Assembler::default();
        let (peak, kept, result) = push_peak(&mut assembler, line);
        eprintln!("ACCEPTED {name}: len={} peak={peak} kept={kept}", line.len());
        assert_eq!(result, Ok(false), "{name}");
        assert_eq!(peak, kept, "{name}: allocated beyond what it keeps");
    }

    // Near the cap: legal batches until the next would not fit, then the
    // review's malformed line, then a legal line that does not fit.
    let total = 1001;
    let lines: Vec<Vec<u8>> = (0..total - 1)
        .map(|i| {
            let rows: Vec<String> = (0..7).map(|k| room(&format!("{i}/{k}/{}", "r".repeat(4080)))).collect();
            format!("{},\"owners\":[],\"rooms\":[{}]}}", header(i, total), rows.join(",")).into_bytes()
        })
        .collect();
    let bad = malformed.iter().find(|(n, _)| n == "seq-rows-then-del-513").unwrap().1.clone();
    let base = LIVE.load(Ordering::SeqCst);
    PEAK.store(base, Ordering::SeqCst);
    let mut assembler = Assembler::default();
    let mut accepted_batches = 0;
    for line in &lines {
        match assembler.push(line) {
            Ok(_) => accepted_batches += 1,
            Err(Reject::TooLarge) => break,
            Err(other) => panic!("batch {accepted_batches}: {other:?}"),
        }
    }
    let retained = assembler.retained();
    let peak_legal = PEAK.load(Ordering::SeqCst) - base;
    // Rebuild to the same point, then push the malformed line there.
    let mut assembler = Assembler::default();
    for line in &lines[..accepted_batches] {
        assembler.push(line).unwrap();
    }
    let before_bad = LIVE.load(Ordering::SeqCst) - base;
    PEAK.store(LIVE.load(Ordering::SeqCst), Ordering::SeqCst);
    assert_eq!(assembler.push(&bad), Err(Reject::Schema));
    let peak_bad = PEAK.load(Ordering::SeqCst) - base;
    assert_eq!(assembler.retained(), 0);
    drop(assembler);
    let after = LIVE.load(Ordering::SeqCst) - base;
    eprintln!(
        "NEAR_CAP accepted={accepted_batches} retained={retained} peak_legal={peak_legal} live_before_bad={before_bad} peak_with_bad={peak_bad} cap={DECODED_MAX} leaked={after}"
    );
    assert!(peak_legal <= DECODED_MAX, "legal peak {peak_legal}");
    assert!(peak_bad <= DECODED_MAX, "malformed-line peak {peak_bad}");
    assert_eq!(peak_bad, before_bad, "the malformed line allocated near the cap");
    assert_eq!(after, 0);
}

/// Review c3917748 R2: an oversized event through the relay's real subscriber
/// is bounded while it is formatted, not after.
#[test]
fn oversized_tracing_event_is_bounded_while_formatting() {
    let _serial = serial();
    use mjolnir_relay::export::{log_subscriber, LineOut, Sink, LOG_LINE_MAX};
    struct Keep(std::sync::Arc<std::sync::Mutex<Vec<Vec<u8>>>>);
    impl Sink for Keep {
        fn write_line(&mut self, line: &[u8]) -> std::io::Result<()> {
            self.0.lock().unwrap().push(line.to_vec());
            Ok(())
        }
    }
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let out = LineOut::spawn(Box::new(Keep(std::sync::Arc::clone(&lines)))).unwrap();
    let subscriber = log_subscriber(std::sync::Arc::clone(&out));
    let huge = "x".repeat(8 * 1024 * 1024);
    let wide_span = "s".repeat(1024 * 1024);
    tracing::subscriber::with_default(subscriber, || {
        tracing::info!("warmup");
        assert!(out.flush(std::time::Duration::from_secs(2)));
        let base = LIVE.load(Ordering::SeqCst);
        PEAK.store(base, Ordering::SeqCst);
        tracing::info!(message = %huge);
        tracing::info!(field = ?huge, "debug-formatted");
        let span = tracing::info_span!("wide", value = %wide_span);
        for _ in 0..8 {
            span.record("value", wide_span.as_str());
        }
        span.in_scope(|| tracing::warn!("inside a wide span"));
        assert!(out.flush(std::time::Duration::from_secs(2)));
        let peak = PEAK.load(Ordering::SeqCst) - base;
        eprintln!("OVERSIZE_LOG peak={peak} line_max={LOG_LINE_MAX}");
        // The formatting buffer, one span's stored fields, one handed-off line,
        // and the kept copy in this test's sink: a few line bounds, never MiB.
        assert!(peak <= 16 * LOG_LINE_MAX, "formatting peak {peak}");
    });
    let lines = lines.lock().unwrap();
    for line in lines.iter() {
        assert!(line.len() <= LOG_LINE_MAX && line.ends_with(b"\n"), "line {}", line.len());
    }
    assert!(lines.iter().filter(|l| l.len() == LOG_LINE_MAX).count() >= 2, "oversized events were not cut");
}
