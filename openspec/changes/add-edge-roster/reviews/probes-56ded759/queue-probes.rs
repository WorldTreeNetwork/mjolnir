#[cfg(test)]
mod review_bounds_new {
 use super::*;
 #[test]
 fn review_snapshot_is_separate_from_live_byte_budget() {
  let mut q=OutQueue::new();
  let set: BTreeSet<String> = (0..40).map(|i| format!("{i}/{}", "\"".repeat(3990))).collect();
  assert!(set.iter().all(|s| accept_suffix("t/owner/~open/r",s)));
  let json=snapshot_json(&set).unwrap();assert!(json.len()>QUEUE_BYTES);
  assert!(q.accept_snapshot(data_frame("snapshot", &json)));
  assert!(q.accept_live(data_frame("present", b"\"bob/cam\""),9),"snapshot charged against live byte budget");
 }
 #[test]
 fn review_unflushed_snapshot_is_not_a_live_frame() {
  let mut q=OutQueue::new();q.accept_snapshot(data_frame("snapshot", b"[]"));q.take_ready().unwrap();
  for i in 0..32 {assert!(q.accept_live(data_frame("present",b"\"x\""),3),"live frame {i} rejected while only snapshot was handed");}
 }
 #[test]
 fn review_live_framed_bytes_and_unflushed_are_charged() {
  let mut q=OutQueue::new();
  assert!(q.accept_live(vec![b'x';8194+24],8194));q.take_ready().unwrap();
  for _ in 1..31 {assert!(q.accept_live(vec![b'x';8194+24],8194));}
  assert!(!q.accept_live(vec![b'x';8194+24],8194));
  assert!(q.accept_live(vec![b'x';QUEUE_BYTES-31*(8194+24)],3));
  assert!(!q.accept_live(vec![b'x'],1));q.ack_flush();
  assert!(q.accept_live(vec![b'x';8194+24],8194));
 }
}
