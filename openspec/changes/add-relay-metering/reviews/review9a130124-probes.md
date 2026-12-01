# Independent 9a130124 review probes

See [verdict](review9a130124-product-export.md). Review artifacts only, not product acceptance-test edits.

Isolated harness: `/var/folders/2n/bmf28cr51l7456rv53ckjv7m0000gn/T/mj-review-9a130124-bq0p0a_2`. Package `review_a13543dc`; copied prior c391 harness helpers and Cargo.lock, replaced admission.rs, owner_book.rs, enforce.rs, export.rs and export/tests.rs with exact target sources; copied current export_alloc/export_exit tests substituting only the crate name. Enabled tracing-subscriber env-filter; added log 0.4 for bridge probe. No product files were modified. Dependencies resolve serde 1.0.229, serde_json 1.0.154, tracing-subscriber 0.3.23. Target directory `/tmp/mj-review-c391-target` reused build cache, not source.

Run with `CARGO_TARGET_DIR=/tmp/mj-review-c391-target cargo +1.95.0 <command> --offline --manifest-path <harness>/Cargo.toml`:

- `test --lib --test export_alloc --test export_exit -- --test-threads=1 --nocapture` (initial run before extra probes: 60/3/2).
- `run --bin adversarial` (66,877 cases, near-cap late error).
- `test --lib review_ -- --test-threads=1 --nocapture` (three independent unit probes below).
- `run --bin bridge` (isolated global subscriber initialization).

Logs `/tmp/mj-review-9a-tests.log`, `-adversarial.log`, `-extra.log`, `-decode.log`, `-bridge.log` (same prefix). Counting allocator below measures requested live bytes; fixtures precede baselines. This is not RSS. No remote job.

## adversarial.rs

```rust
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


use review_a13543dc::export::*;
fn line(root:&[u8], index:u64)->Vec<u8> {
 let mut s=format!("{{\"format\":1,\"units\":\"bytes\",\"process_generation\":9,\"snapshot_id\":1,\"batch_index\":{index},\"total_batches\":1001,\"owners\":[],\"rooms\":[{{\"account\":1,\"slot\":0,\"generation\":1,\"root\":").into_bytes();
 s.extend(root); s.extend(b",\"ingress\":[0,0,0],\"egress\":[0,0,0],\"sessions\":0}]}");s
}
fn check(s:&[u8], valid:bool) {
 let mut a=Assembler::default(); let base=LIVE.load(Ordering::SeqCst); PEAK.store(base,Ordering::SeqCst);
 let r=a.push(s); let peak=PEAK.load(Ordering::SeqCst)-base;
 assert_eq!(r.is_ok(),valid,"line={:?} result={r:?}",String::from_utf8_lossy(s));
 if valid {assert_eq!(peak,a.retained());} else {assert_eq!(peak,0);}
 drop(a);assert_eq!(LIVE.load(Ordering::SeqCst),base);
}
fn main(){
 let mut count=0;
 // Exhaustively validate every BMP Unicode escape against serde's independent string decoder.
 for code in 0..=65535u32 {
  let root=format!("\"\\u{code:04x}\""); let expected=serde_json::from_str::<String>(&root).is_ok();
  check(&line(root.as_bytes(),0),expected); count+=1;
 }
 for root in [r#""\uD800\uDC00""#,r#""\uDBFF\uDFFF""#,r#""\uD800\uDBFF""#,r#""\uDFFF\uD800""#,r#""\uD800x""#,r#""\u123""#,r#""\uZZZZ""#,r#""\/\b\f\n\r\t\"\\""#] {
  check(&line(root.as_bytes(),0),serde_json::from_str::<String>(root).is_ok());count+=1;
 }
 for n in [4095,4096,4097] {let root=format!("\"{}\"",r"\u0061".repeat(n));check(&line(root.as_bytes(),0),n<=4096);count+=1;}
 for raw in [vec![0xc0,0x80],vec![0xed,0xa0,0x80],vec![0xf4,0x90,0x80,0x80],vec![0x80],vec![0xf0,0x9f],vec![0],vec![31]] {
  let mut root=vec![b'"'];root.extend(raw);root.push(b'"');check(&line(&root,0),false);count+=1;
 }
 let good=line(br#""r""#,0);
 // Every truncation, and one-byte mutation at every location: invalid JSON must not be accepted.
 for i in 0..good.len(){check(&good[..i],false);count+=1;}
 for i in 0..good.len(){for byte in [0,0xff,b'"',b'\\',b'[',b'}',b'9'] {
  let mut bad=good.clone();bad[i]=byte;
  if serde_json::from_slice::<serde_json::Value>(&bad).is_err(){check(&bad,false);count+=1;}
 }}
 let text=String::from_utf8(good.clone()).unwrap();
 for n in ["18446744073709551616","-1","1.0","1e0","01","null","true"] {
  check(text.replace("\"account\":1",&format!("\"account\":{n}")).as_bytes(),false);count+=1;
 }
 for n in ["4294967296","18446744073709551615"]{check(text.replace("\"slot\":0",&format!("\"slot\":{n}")).as_bytes(),false);count+=1;}
 let base_line=text.replace("\"account\":1","\"account\":18446744073709551615").replace("\"slot\":0","\"slot\":4294967295");check(base_line.as_bytes(),true);
 // Late error after canonical rows, near cap, not the already-rejected sequence representation.
 let root=serde_json::to_vec(&"界".repeat(1365)).unwrap();
 let rowline=String::from_utf8(line(&root,0)).unwrap();
 let row=rowline.split("\"rooms\":[").nth(1).unwrap().strip_suffix("]}").unwrap();
 let mut lines=Vec::new();
 for i in 0..1000 {lines.push(format!("{{\"format\":1,\"units\":\"bytes\",\"process_generation\":9,\"snapshot_id\":1,\"batch_index\":{i},\"total_batches\":1001,\"owners\":[],\"rooms\":[{}]}}",vec![row;7].join(",")).into_bytes());}
 let mut bad=lines[0].clone();bad.pop();bad.extend(b",\"unexpected\":null}");
 let base=LIVE.load(Ordering::SeqCst);let mut a=Assembler::default();let mut accepted=0; let mut max_peak=0;
 for s in &lines {PEAK.store(LIVE.load(Ordering::SeqCst),Ordering::SeqCst);if a.push(s).is_err(){break;}accepted+=1;max_peak=max_peak.max(PEAK.load(Ordering::SeqCst)-base);}
 assert!(max_peak<=DECODED_MAX);drop(a);
 let mut a=Assembler::default();for s in &lines[..accepted]{a.push(s).unwrap();}
 let before=LIVE.load(Ordering::SeqCst);PEAK.store(before,Ordering::SeqCst);assert!(a.push(&bad).is_err());assert_eq!(PEAK.load(Ordering::SeqCst),before);assert_eq!(a.retained(),0);
 assert!(a.push(&lines[0]).is_ok());drop(a);assert_eq!(LIVE.load(Ordering::SeqCst),base);
 eprintln!("INDEPENDENT cases={count} nearcap_batches={accepted} peak={max_peak} malformed_increment=0 recovery=ok");
}

```

## Append to isolated export/tests.rs

```rust
#[test]
fn review_capacity_reservation_race_and_stale_release() {
 let (sink,open,_)=gate();let out=LineOut::spawn(sink).unwrap();
 let threads:Vec<_>=(0..8).map(|_|{let out=out.clone();std::thread::spawn(move||{
  for _ in 0..1000 {let mut v=Vec::with_capacity(65536);v.extend(b"tiny\n");out.log(v);assert!(out.queued_log_bytes()<=LOG_QUEUE_BYTES);}
 })}).collect();
 for t in threads {t.join().unwrap();}
 let counts=out.log_counts();assert_eq!(counts.accepted+counts.dropped_at_offer,8000);
 assert_eq!(out.queued_log_bytes(),counts.accepted as usize*65536);
 release(&open);assert!(out.flush(Duration::from_secs(5)));assert_eq!(out.queued_log_bytes(),0);
 assert_eq!(out.log_counts().written,counts.accepted);
 out.shared.export_slot.store(42,Ordering::SeqCst);release_slot(&out.shared,41);
 assert_eq!(out.shared.export_slot.load(Ordering::SeqCst),42);release_slot(&out.shared,42);
 assert_eq!(out.shared.export_slot.load(Ordering::SeqCst),0);
 eprintln!("INDEPENDENT capacity offers=8000 accepted={} peak_reserved={} stale_owner=preserved",counts.accepted,counts.accepted*65536);
}
#[test]
fn review_unicode_repeated_span_append_and_debug() {
 let (sink,lines)=collect(Duration::ZERO,None);let out=LineOut::spawn(sink).unwrap();
 tracing::subscriber::with_default(log_subscriber(out.clone()),||{
  let huge="界🌲é".repeat(100000);
  tracing::info!(message=%huge);tracing::info!(value=?huge);
  let span=tracing::info_span!("append",value=tracing::field::Empty);
  for _ in 0..10000 {span.record("value","界🌲é");}
  span.in_scope(||tracing::info!("inside"));
 });
 assert!(out.flush(Duration::from_secs(5)));
 let lines=lines.lock().unwrap();assert_eq!(lines.len(),3);
 for line in lines.iter(){assert!(std::str::from_utf8(line).is_ok());assert!(line.len()<=LOG_LINE_MAX);assert!(line.ends_with(b"\n"));}
 eprintln!("INDEPENDENT unicode lines={:?}",lines.iter().map(Vec::len).collect::<Vec<_>>());
}

#[test]
fn review_decoded_content_matches_independent_unicode_decoder() {
 let mut checked=0;
 for high in 0..=65535 {
  let s=format!("\"\\u{high:04x}\"");
  let mut c=Cursor{b:s.as_bytes(),i:0};
  match (c.string(),serde_json::from_str::<String>(&s)) {
   (Ok(raw),Ok(expected))=>assert_eq!(decode(&s.as_bytes()[raw.start..raw.end],raw.decoded).unwrap(),expected),
   (Err(_),Err(_))=>{}, _=>panic!("{s}")
  }
  checked+=1;
 }
 for high in [0xd800,0xd801,0xdbfe,0xdbff] {for low in 0xdc00..=0xdfff {
  let s=format!("\"\\u{high:04x}\\u{low:04x}\"");let mut c=Cursor{b:s.as_bytes(),i:0};let raw=c.string().unwrap();
  assert_eq!(decode(&s.as_bytes()[raw.start..raw.end],raw.decoded).unwrap(),serde_json::from_str::<String>(&s).unwrap());checked+=1;
 }}
 eprintln!("INDEPENDENT Unicode decoded-content comparisons={checked}");
}

```

## bridge.rs

```rust

use review_a13543dc::export::*;
use std::sync::{Arc,Mutex};
struct Keep(Arc<Mutex<Vec<Vec<u8>>>>);
impl Sink for Keep {fn write_line(&mut self,s:&[u8])->std::io::Result<()>{self.0.lock().unwrap().push(s.to_vec());Ok(())}}
fn main(){
 let lines=Arc::new(Mutex::new(Vec::new()));let out=LineOut::spawn(Box::new(Keep(lines.clone()))).unwrap();
 tracing_subscriber::util::SubscriberInitExt::try_init(log_subscriber(out.clone())).unwrap();
 log::warn!("review-log-bridge");tracing::info!("review-tracing");
 assert!(out.flush(std::time::Duration::from_secs(2)));let lines=lines.lock().unwrap();
 assert_eq!(lines.len(),2);assert!(String::from_utf8_lossy(&lines[0]).contains("review-log-bridge"));
 eprintln!("INDEPENDENT try_init log bridge=ok exporter_absent lines=2");
}

```
