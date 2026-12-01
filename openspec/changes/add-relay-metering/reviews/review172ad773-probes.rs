// Review-only evidence: append to an isolated copy of enforce.rs, not product code.
#[cfg(test)] mod review_probes {
use super::*;
fn setup() -> (Arc<Enforcer>, String, String) {
 let owner = bs58::encode([1u8;32]).into_string();
 let e=Enforcer::start(&Limits {mode:Mode::OwnerBook,max_sessions:64,max_owners:1,owner_book:Some(BookCaps {burst_ms:1000,ingress_bps:800000,egress_bps:800000,ingress_capacity:100000,egress_capacity:100000,max_pulls:48}),owner_book_closed:false}).unwrap();
 (e,format!("t/{owner}/a"),format!("t/{owner}/b"))
}
fn commit(e:&Enforcer,h:u64) {let mut p=e.reserve(h,0,10,Flow::Ingress).unwrap();e.commit(p.notice(10).unwrap());}
#[test] fn collision_after_close_does_not_charge_sibling() {
 let(e,a,b)=setup();e.tag_mask.store(0,std::sync::atomic::Ordering::SeqCst);
 let h=e.handle(&a).unwrap(); let hold=e.open(&a).unwrap();drop(hold);
 let _b=e.open(&b).unwrap();commit(&e,h);
 assert_eq!(e.root_bytes(&b).unwrap().ingress.settled,0,"late A charged B");
}
#[test] fn collision_after_overlap_does_not_charge_survivor() {
 let(e,a,b)=setup();e.tag_mask.store(0,std::sync::atomic::Ordering::SeqCst);
 let h=e.handle(&b).unwrap();let _a=e.open(&a).unwrap();let hb=e.open(&b).unwrap();drop(hb);commit(&e,h);
 assert_eq!(e.root_bytes(&a).unwrap().ingress.settled,0,"late B charged A");
}
#[test] fn stale_handle_does_not_charge_replaced_same_root_generation() {
 let(e,a,b)=setup();let h=e.handle(&a).unwrap();let ha=e.open(&a).unwrap();drop(ha);
 let hb=e.open(&b).unwrap();drop(hb);
 for n in 0..64 {let x=format!("{b}{n}");drop(e.open(&x).unwrap());}
 assert!(e.root_bytes(&a).is_none()); let _new=e.open(&a).unwrap();commit(&e,h);
 assert_eq!(e.root_bytes(&a).unwrap().ingress.settled,0,"old handle charged new root generation");
}
#[test] fn direct_start_overflow_is_closed() {
 let(e,_,_)=setup(); let mut caps=e.caps;caps.max_pulls=u32::MAX as usize+1;
 let limits=Limits {mode:Mode::OwnerBook,max_sessions:64,max_owners:1,owner_book:Some(caps),owner_book_closed:false};
 assert!(Enforcer::start(&limits).is_none()); assert!(matches!(Enforcement::from_limits(&limits),Enforcement::Closed));
}

}
