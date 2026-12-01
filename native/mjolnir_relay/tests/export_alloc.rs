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

#[test]
fn construct_peak_and_kept_snapshot_stay_inside_the_budget() {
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
