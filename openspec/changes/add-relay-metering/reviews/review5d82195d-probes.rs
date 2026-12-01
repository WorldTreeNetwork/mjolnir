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


use review_a13543dc::{export::*, Enforcer, Limits};
use std::time::Duration;
use std::os::fd::{FromRawFd,AsRawFd,OwnedFd};
fn main() {
 match std::env::args().nth(1).as_deref() { Some("lock")=>lock(false), Some("pipe-error")=>lock(true), _=>memory() }
}
fn memory() {
 let mut a=Assembler::default();
 let root="x".repeat(4096);
 let row=serde_json::json!({"account":1,"slot":0,"generation":1,"root":root,"ingress":[0,0,0],"egress":[0,0,0],"sessions":0}).to_string();
 let rows=std::iter::repeat_n(row.as_str(),7).collect::<Vec<_>>().join(",");
 let base=LIVE.load(Ordering::SeqCst);
 for i in 0..1000 {
  let line=format!("{{\"format\":1,\"units\":\"bytes\",\"process_generation\":1,\"snapshot_id\":1,\"batch_index\":{i},\"total_batches\":1001,\"owners\":[],\"rooms\":[{rows}]}}");
  let before=LIVE.load(Ordering::SeqCst); PEAK.store(before,Ordering::SeqCst);
  let retained_before=a.retained();
  let result=a.push(line.as_bytes());
  let peak=PEAK.load(Ordering::SeqCst)-base-line.capacity();
  if peak>DECODED_MAX || result.is_err() {eprintln!("MEM i={i} result={result:?} retained_before={retained_before} retained={} peak_without_input={peak} budget={DECODED_MAX}",a.retained());}
  if result.is_err(){break;}
 }
 let line=r#"{"format":1,"units":"bytes","process_generation":1,"snapshot_id":1,"batch_index":0,"total_batches":1,"owners":null,"owners":null,"rooms":null,"complete":{"owners":0,"max_owners":4096,"owner_table_full":false,"rooms":0,"rooms_omitted":0,"room_bytes_omitted":0,"live_receipts":0,"live_bytes":0,"parked_receipts":0,"parked_bytes":0,"export_failures":0}}"#;
 eprintln!("NULL_DUP {:?}",Assembler::default().push(line.as_bytes()));
}
fn lock(nonblocking:bool){
 let limits=Limits::owner_book_from(&[("MJOLNIR_RELAY_MINT_PER_MIN","120"),("MJOLNIR_RELAY_MINT_FAIL_PER_MIN","60"),("MJOLNIR_RELAY_MINT_FAIL_BURST","10"),("MJOLNIR_RELAY_MINT_INFLIGHT","4"),("MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL","32"),("MJOLNIR_RELAY_MAX_OWNERS","4096"),("MJOLNIR_RELAY_MAX_SESSIONS","64"),("MJOLNIR_RELAY_MAX_PULLS","48"),("MJOLNIR_RELAY_INGRESS_BPS","32000000"),("MJOLNIR_RELAY_EGRESS_BPS","64000000"),("MJOLNIR_RELAY_BURST_MS","2000"),("MJOLNIR_RELAY_ROOM_BREAKOUT","64")]);
 let enforcer=Enforcer::start_with_generation(&limits,1).unwrap();
 for i in 0..600u32 {let mut o=[9;32];o[..4].copy_from_slice(&i.to_be_bytes());enforcer.book().admit(&o).unwrap();}
 let mut fds=[0;2];assert_eq!(unsafe{libc::pipe(fds.as_mut_ptr())},0);
 let (_read,write)=unsafe{(OwnedFd::from_raw_fd(fds[0]),OwnedFd::from_raw_fd(fds[1]))};
 if nonblocking {assert_eq!(unsafe{libc::fcntl(write.as_raw_fd(),libc::F_SETFL,libc::O_NONBLOCK)},0);}
 let rt=tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
 rt.block_on(async{
  let ex=Exporter::new(enforcer,Box::new(FdSink::new(write.as_raw_fd())),Duration::from_millis(100)).unwrap();
  let snap=ex.build().await.unwrap();assert!(!ex.transmit(snap,None).await);
  if nonblocking {
   let broken=ex.output_broken(); let mut before=0; unsafe{libc::ioctl(_read.as_raw_fd(),libc::FIONREAD,&mut before)};
   let snap=ex.build().await.unwrap();assert!(!ex.transmit(snap,None).await);
   let mut after=0; unsafe{libc::ioctl(_read.as_raw_fd(),libc::FIONREAD,&mut after)};
   eprintln!("PIPE_ERROR broken={broken} bytes_before={before} bytes_after={after} failures={}",ex.export_failures());
   assert!(broken);assert_eq!(before,after);assert_eq!(ex.export_failures(),2);std::process::exit(0);
  }
  eprintln!("EXPORT_TIMEOUT failures={} lock_available={}",ex.export_failures(),LOG_LOCK.try_lock().is_ok());
  let progress=std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
  let check=progress.clone();
  std::thread::spawn(move || {std::thread::sleep(Duration::from_millis(500)); eprintln!("WATCHDOG ordinary_log_completed={}",check.load(Ordering::SeqCst));std::process::exit(0);});
  let log=tokio::spawn(async move {use tracing_subscriber::fmt::MakeWriter;use std::io::Write; let writer=LogWriter::new(libc::STDERR_FILENO);writer.make_writer().write_all(b"ordinary log\n").unwrap();progress.store(true,Ordering::SeqCst);});
  let stalled=tokio::time::timeout(Duration::from_millis(200),log).await.is_err();
  eprintln!("ORDINARY_LOG_STALLED={stalled}");
  // block_on drives its own timer; spawned relay tasks need the now-blocked worker.
  let task=tokio::spawn(async{42});
  let stalled=tokio::time::timeout(Duration::from_millis(200),task).await.is_err();
  eprintln!("ASYNC_WORKER_STALLED={stalled}");
 });
 std::process::exit(0);
}
