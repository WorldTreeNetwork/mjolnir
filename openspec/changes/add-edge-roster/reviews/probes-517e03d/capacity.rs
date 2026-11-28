#[cfg(test)]
mod review_capacity {
 use super::*;
 use moq_auth::{Algorithm,Claims,Key};
 #[tokio::test]
 async fn review_pending_dials_reserve_only_four_roster_slots() {
  let key=Key::generate(Algorithm::EdDSA,None).unwrap();
  let root=format!("t/{}/~open/r",bs58::encode([9u8;32]).into_string());
  let wall=kio::clock::wall();
  let claims=Claims::default().with_root(root.clone()).with_publish(["**".parse().unwrap()]).with_subscribe(["**".parse().unwrap()]).with_issued(wall).with_expires(wall+Duration::from_secs(60));
  let token=key.sign(&claims).unwrap();
  let edge=Edge::new(KeySet{keys:vec![Arc::new(key.public().unwrap())]});
  edge.enable_test_dial();*edge.test_dial_wait.lock().unwrap()=Duration::from_secs(1);
  let mut tasks=Vec::new();
  for _ in 0..5 {let edge=edge.clone();let token=token.clone();let root=root.clone();tasks.push(tokio::spawn(async move {edge.open_roster(Some(&token),Some(&root),SystemTime::now(),&Default::default()).await}));}
  tokio::time::sleep(Duration::from_millis(30)).await;
  let pool=edge.pool.lock().unwrap();
  let pending=pool.flights.get(&token).map_or(0,|f|1+f.waiters.lock().unwrap().len());
  let seats=pool.roster_seats.get(&token).map_or(0,Vec::len);drop(pool);
  for task in tasks {task.abort();let _=task.await;}
  assert!(pending<=4 && seats==4,"{pending} pending dial clients, {seats} reserved roster seats");
 }
}
