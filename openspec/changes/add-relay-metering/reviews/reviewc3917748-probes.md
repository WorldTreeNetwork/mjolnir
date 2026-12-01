# Independent c3917748 probe sources

Review evidence only; these are not product changes. See [verdict](reviewc3917748-product-export.md).

The isolated harness described in the verdict has package name `review_a13543dc` (inherited helper harness). Its admission, owner_book, enforce, export and export/tests sources were copied from exact c3917748 before running the shipped tests. The dependency versions match the relay lockfile: serde 1.0.229, serde_json 1.0.154, tracing-subscriber 0.3.23. Rust is 1.95.0. The counting allocator measures requested live heap bytes, excluding fixtures allocated before the baseline; it does not measure RSS or an allocator's internal realloc overlap.

Put this first block in harness `src/bin/review.rs`; run `cargo +1.95.0 run --offline --bin review` for parser probes and add `-- log` for tracing allocation. In the near-limit case the malformed line header need not match the pending snapshot: parsing happens before header/order validation. The bad number is a JSON string containing raw DEL characters (legal JSON string content); Serde expands these in its error diagnostic. Recovery after rejection is asserted. Log warmup and input allocation precede the baseline.

```rust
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


use review_a13543dc::export::*;
use std::sync::Arc;
use std::time::Duration;
struct Null;
impl Sink for Null { fn write_line(&mut self, _: &[u8])->std::io::Result<()> {Ok(())} }
fn measure(line:&[u8], name:&str) {
 let mut a=Assembler::default(); let base=LIVE.load(Ordering::SeqCst); PEAK.store(base,Ordering::SeqCst);
 let r=a.push(line); let peak=PEAK.load(Ordering::SeqCst)-base;
 eprintln!("PARSE {name} len={} peak={peak} result={r:?}",line.len());
}
fn main() {
 if std::env::args().nth(1).as_deref()==Some("log") {
 let out=LineOut::spawn(Box::new(Null)).unwrap();
 tracing_subscriber::fmt().with_ansi(false).without_time().with_writer(LogWriter::new(out.clone())).init();
 tracing::info!("warmup"); out.flush(Duration::from_secs(1));
 let huge="x".repeat(8*1024*1024); let base=LIVE.load(Ordering::SeqCst); PEAK.store(base,Ordering::SeqCst);
 tracing::info!(message=%huge); out.flush(Duration::from_secs(1));
 let peak=PEAK.load(Ordering::SeqCst)-base; let kept=LIVE.load(Ordering::SeqCst)-base;
 eprintln!("OVERSIZE_LOG peak={peak} kept={kept} cap={LOG_LINE_MAX}"); return;
 }
 for c in ['\u{7f}','\u{85}','\u{202e}','a'] {
 let text=c.to_string().repeat(32000/c.len_utf8());
 measure(format!("{{\"{text}\":0}}").as_bytes(),"unknown-key");
 measure(format!("{{\"format\":\"{text}\"}}").as_bytes(),"wrong-number");
 }
 let head=r#"{"format":1,"units":"bytes","process_generation":9,"snapshot_id":1,"batch_index":0,"total_batches":2,"owners":[],"rooms":["#;
 let row=r#"[1,0,1,"r",[0,0,0],[0,0,0],0]"#;
 for n in [257, 513, 600, 1025] {
 let prefix=format!("{head}{},[\"",vec![row;n].join(","));
 let suffix="\"]]}";
 if prefix.len()+suffix.len()<BATCH_MAX {
 let bad=format!("{prefix}{}{suffix}","\u{7f}".repeat(BATCH_MAX-prefix.len()-suffix.len()));
 measure(bad.as_bytes(),&format!("rooms-then-error-{n}"));
 if n==513 {
 let lines:Vec<Vec<u8>>=(0..560).map(|i| {
 let roots:Vec<String>=(0..7).map(|k|format!("[1,0,1,\"{i}/{k}/{}\",[0,0,0],[0,0,0],0]","r".repeat(4080))).collect();
 format!("{{\"format\":1,\"units\":\"bytes\",\"process_generation\":9,\"snapshot_id\":1,\"batch_index\":{i},\"total_batches\":1001,\"owners\":[],\"rooms\":[{}]}}",roots.join(",")).into_bytes()
 }).collect();
 let base=LIVE.load(Ordering::SeqCst); let mut a=Assembler::default();
 for line in &lines {assert!(a.push(line).is_ok());}
 let retained=a.retained(); PEAK.store(LIVE.load(Ordering::SeqCst),Ordering::SeqCst);
 let result=a.push(bad.as_bytes()); let peak=PEAK.load(Ordering::SeqCst)-base;
 eprintln!("NEAR_LIMIT retained_before={retained} result={result:?} peak={peak} cap={DECODED_MAX} retained_after={}",a.retained());
 assert!(a.push(&lines[0]).is_ok()); drop(a); assert_eq!(LIVE.load(Ordering::SeqCst),base);
 }

 }
 }
 let rows=vec![row;(BATCH_MAX-head.len()-2)/(row.len()+1)].join(",");
 measure(format!("{head}{rows}]}}").as_bytes(),"tuple-rooms");
}

```

Append the following to the isolated harness `src/export/tests.rs`, then run `cargo +1.95.0 test --offline --lib review_ -- --test-threads=1 --nocapture`. These tests assert the observed defects, plus the successful permanent-failure property. They must not be installed as product acceptance tests unchanged.

```rust
#[test]
fn review_cancel_while_log_slots_full_latches_busy() {
    struct Gate(std::sync::mpsc::Receiver<()>, bool);
    impl Sink for Gate {fn write_line(&mut self,_:&[u8])->io::Result<()> {if !self.1 {self.0.recv().unwrap(); self.1=true;} Ok(())}}
    let (release, gate)=std::sync::mpsc::channel();
    let out=LineOut::spawn(Box::new(Gate(gate,false))).unwrap();
    out.log(b"first\n".to_vec());
    std::thread::sleep(Duration::from_millis(20));
    for _ in 0..LINE_SLOTS {out.log(b"x\n".to_vec());}
    assert_eq!(out.queued.load(Ordering::SeqCst), (LINE_SLOTS+1) as u64);
    let rt=tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let result=tokio::time::timeout(Duration::from_millis(10),out.export(b"export\n".to_vec(),Instant::now()+Duration::from_secs(1))).await;
        assert!(result.is_err());
    });
    release.send(()).unwrap(); assert!(out.flush(Duration::from_secs(1)));
    assert!(out.export_busy());
    let result=rt.block_on(out.export(b"later\n".to_vec(),Instant::now()+Duration::from_millis(20)));
    eprintln!("CANCEL_SLOT drained={} busy={} later={result:?}",out.queued.load(Ordering::SeqCst),out.export_busy());
    assert_eq!(result,Sent::Late);
}

#[test]
fn review_failed_logs_and_counter_underflow() {
    struct Fail(std::sync::mpsc::Receiver<()>);
    impl Sink for Fail {fn write_line(&mut self,_:&[u8])->io::Result<()> {self.0.recv().unwrap();Err(io::Error::other("fail"))}}
    let (release, gate)=std::sync::mpsc::channel();
    let out=LineOut::spawn(Box::new(Fail(gate))).unwrap();
    for _ in 0..3 {out.log(b"log\n".to_vec());}
    release.send(()).unwrap(); assert!(out.flush(Duration::from_secs(1))); assert!(out.broken());
    eprintln!("FAILED_LOGS lost=3 counted={} bytes={}",out.dropped(),out.log_bytes.load(Ordering::SeqCst));
    assert_eq!(out.dropped(),0);
    out.log(b"late\n".to_vec());
    eprintln!("BROKEN_OFFER dropped={} bytes={}",out.dropped(),out.log_bytes.load(Ordering::SeqCst));
    assert_eq!(out.log_bytes.load(Ordering::SeqCst),usize::MAX-4);
    out.dropped.store(u64::MAX,Ordering::SeqCst);out.log(b"late\n".to_vec());
    eprintln!("COUNTER_OVERFLOW dropped={}",out.dropped());assert_eq!(out.dropped(),0);
}

#[test]
fn review_real_partial_write_permanently_stops_output() {
    use std::os::fd::AsRawFd;
    let (read,write)=pipe();
    for fd in [read.as_raw_fd(),write.as_raw_fd()] {
        let flags=unsafe{libc::fcntl(fd,libc::F_GETFL)};
        assert_eq!(unsafe{libc::fcntl(fd,libc::F_SETFL,flags|libc::O_NONBLOCK)},0);
    }
    let out=LineOut::spawn(Box::new(FdSink::new(write.as_raw_fd()))).unwrap();
    let rt=tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let exp=Exporter::new(enforcer_with(600),out.clone(),Duration::from_secs(1));
    rt.block_on(async {
        let s=exp.build().await.unwrap(); assert!(!exp.transmit(s,None).await);
        assert!(out.broken()); assert!(out.flush(Duration::from_secs(1)));
        let mut bytes=Vec::new(); let mut file=std::fs::File::from(read);
        assert_eq!(std::io::Read::read_to_end(&mut file,&mut bytes).unwrap_err().kind(),io::ErrorKind::WouldBlock);
        assert_ne!(bytes.last(),Some(&b'\n'),"must cut inside an export line");
        let s=exp.build().await.unwrap(); assert!(!exp.transmit(s,None).await);
        let mut after=Vec::new(); assert_eq!(std::io::Read::read_to_end(&mut file,&mut after).unwrap_err().kind(),io::ErrorKind::WouldBlock);
        assert!(after.is_empty()); assert_eq!(exp.export_failures(),2);
        eprintln!("REAL_PARTIAL bytes={} later_bytes={} failures={} broken={}",bytes.len(),after.len(),exp.export_failures(),out.broken());
    });
}

```
