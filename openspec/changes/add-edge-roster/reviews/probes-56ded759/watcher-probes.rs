#[cfg(test)]
mod review_watcher_new {
 use super::*;
 #[tokio::test]
 async fn review_watcher_drop_releases_dup_fds() {
  fn fds()->usize { std::fs::read_dir("/dev/fd").unwrap().count() }
  let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
  let client=tokio::net::TcpStream::connect(listener.local_addr().unwrap()).await.unwrap();
  let (server,_)=listener.accept().await.unwrap();
  let before=fds();
  for _ in 0..64 {let ctx=DeliveryContext::new();let watch=ctx.arm_peer_close(&server);tokio::task::yield_now().await;drop(watch);tokio::task::yield_now().await;}
  assert_eq!(fds(),before,"duplicated watcher descriptors leaked");drop(client);
 }
}
