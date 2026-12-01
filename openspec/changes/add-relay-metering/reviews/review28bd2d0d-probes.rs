
use review_a13543dc::{export::*,owner_book::*,enforce::Enforcer,Limits};
use std::{alloc::{GlobalAlloc,Layout,System},sync::{Arc,atomic::{AtomicUsize,Ordering::SeqCst}},time::{Duration,Instant}};
struct Alloc;
static LIVE:AtomicUsize=AtomicUsize::new(0); static PEAK:AtomicUsize=AtomicUsize::new(0);
unsafe impl GlobalAlloc for Alloc {
 unsafe fn alloc(&self,l:Layout)->*mut u8 {let p=unsafe{System.alloc(l)};if !p.is_null(){let n=LIVE.fetch_add(l.size(),SeqCst)+l.size();PEAK.fetch_max(n,SeqCst);}p}
 unsafe fn dealloc(&self,p:*mut u8,l:Layout){LIVE.fetch_sub(l.size(),SeqCst);unsafe{System.dealloc(p,l)}}
 unsafe fn realloc(&self,p:*mut u8,l:Layout,n:usize)->*mut u8 {let q=unsafe{System.realloc(p,l,n)};if !q.is_null(){let v=if n>=l.size(){LIVE.fetch_add(n-l.size(),SeqCst)+n-l.size()}else{LIVE.fetch_sub(l.size()-n,SeqCst)-(l.size()-n)};PEAK.fetch_max(v,SeqCst);}q}
}
#[global_allocator] static ALLOC:Alloc=Alloc;
fn enforcer()->Arc<Enforcer>{let limits=Limits::owner_book_from(&[
("MJOLNIR_RELAY_MINT_PER_MIN","120"),("MJOLNIR_RELAY_MINT_FAIL_PER_MIN","60"),("MJOLNIR_RELAY_MINT_FAIL_BURST","10"),("MJOLNIR_RELAY_MINT_INFLIGHT","4"),("MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL","32"),("MJOLNIR_RELAY_MAX_OWNERS","8"),("MJOLNIR_RELAY_MAX_SESSIONS","4"),("MJOLNIR_RELAY_MAX_PULLS","4"),("MJOLNIR_RELAY_INGRESS_BPS","32000000"),("MJOLNIR_RELAY_EGRESS_BPS","64000000"),("MJOLNIR_RELAY_BURST_MS","2000"),("MJOLNIR_RELAY_ROOM_BREAKOUT","64")]);Enforcer::start(&limits).unwrap()}
struct Slow {active:AtomicUsize,max:AtomicUsize}
impl Sink for Slow {fn write(&self,_:&str)->std::io::Result<()>{let n=self.active.fetch_add(1,SeqCst)+1;self.max.fetch_max(n,SeqCst);std::thread::sleep(Duration::from_millis(500));self.active.fetch_sub(1,SeqCst);Ok(())}}
fn main(){
 if std::env::args().nth(1).as_deref()==Some("blocked-stdout") {
  let rt=tokio::runtime::Runtime::new().unwrap();
  rt.block_on(async {let e=enforcer();let a=e.book().admit(&[1;32]).unwrap();for i in 1..=16 {e.book().open_root(a,&vec![i;4096]).unwrap();}let ex=Exporter::new(e);let sent=ex.final_export(Arc::new(StdoutSink),Duration::from_millis(200)).await;eprintln!("FINAL_RETURNED sent={sent}");});
  drop(rt);eprintln!("RUNTIME_EXITED");return;
 }
 if let Some(dir)=std::env::args().nth(1).and_then(|a|a.strip_prefix("generation=").map(str::to_owned)){println!("{}",next_process_generation(std::path::Path::new(&dir)));return;}

 let b=OwnerBook::with_owner_cap(4096,42).unwrap();
 for o in 0..4096u32 {let mut owner=[7;32];owner[..4].copy_from_slice(&o.to_be_bytes());let a=b.admit(&owner).unwrap();for r in 0..64 {let mut root=format!("t/{o}/{r}/").into_bytes();root.resize(200,1);b.open_root(a,&root).unwrap();}}
 let baseline=LIVE.load(SeqCst);PEAK.store(baseline,SeqCst);let s=construct(&b,1,0).unwrap();let peak=PEAK.load(SeqCst)-baseline;
 println!("CONSTRUCT accounted={} encoded={} actual_peak={} budget={} final_line_capacities={}",s.accounted,s.encoded_len(),peak,BUDGET,s.lines.iter().map(String::capacity).sum::<usize>());drop(s);drop(b);
 let dir=tempfile::tempdir().unwrap();std::fs::write(dir.path().join("owner-book-generation"),"18446744073709550000").unwrap();std::fs::create_dir(dir.path().join("owner-book-generation.tmp")).unwrap();let a=next_process_generation(dir.path());let b=next_process_generation(dir.path());println!("GENERATION write_failure first={a} second={b} duplicate={}",a==b);
 let mut a=Assembler::default();let first=r#"{"format":1,"process_generation":1,"snapshot_id":1,"batch_index":0,"total_batches":2,"owners":"lost","rooms":false}"#;
 let last=r#"{"format":1,"process_generation":1,"snapshot_id":1,"batch_index":1,"total_batches":2,"complete":{"owners":0,"rooms":0}}"#;
 println!("MALFORMED first={:?} final_accepted={}",a.push(first).map(|x|x.is_some()),a.push(last).unwrap().is_some());
 let line=format!("{{\"format\":1,\"process_generation\":1,\"snapshot_id\":1,\"batch_index\":0,\"total_batches\":2,\"owners\":[{}],\"rooms\":[]}}",vec!["0";1_000_000].join(","));let mut a=Assembler::default();let base=LIVE.load(SeqCst);PEAK.store(base,SeqCst);let res=a.push(&line);println!("ASSEMBLER input={} accepted={} retained={} peak={} cap={}",line.len(),res.is_ok(),LIVE.load(SeqCst)-base,PEAK.load(SeqCst)-base,ENCODED_MAX);drop(a);drop(line);
 let rt=tokio::runtime::Builder::new_multi_thread().worker_threads(2).max_blocking_threads(2).enable_all().build().unwrap();let sink=Arc::new(Slow{active:AtomicUsize::new(0),max:AtomicUsize::new(0)});let exp=Exporter::new(enforcer());
 rt.block_on(async{let barrier=Arc::new(std::sync::Barrier::new(3));for _ in 0..2 {let b=barrier.clone();tokio::task::spawn_blocking(move||{b.wait();std::thread::sleep(Duration::from_millis(100));});}barrier.wait();let started=Instant::now();let result=exp.final_export(sink.clone(),Duration::from_millis(200)).await;println!("FINAL result={result} elapsed={:?} active_after_return={}",started.elapsed(),sink.active.load(SeqCst));let snap=exp.build().await.unwrap();let dynsink:Arc<dyn Sink>=sink.clone();exp.transmit(&dynsink,snap,Duration::from_millis(30)).await;println!("CANCEL max_simultaneous_writers={} failures={}",sink.max.load(SeqCst),exp.export_failures());});
 let started=Instant::now();drop(rt);println!("RUNTIME_DROP waited={:?}",started.elapsed());
}
