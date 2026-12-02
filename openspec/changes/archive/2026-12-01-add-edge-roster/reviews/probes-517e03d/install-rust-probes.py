"""Inject tests only into a throwaway git archive of exact 517e03d, never the shared checkout.
Usage: python3 install-rust-probes.py /absolute/archive/root
"""
from pathlib import Path
import sys
root = Path(sys.argv[1]); relay = root/'native/mjolnir_relay'
original = (relay/'tests/roster_http.rs').read_text()
for name, marker in [('edge.rs','\n#[cfg(test)] pub(crate) fn review_stop'),('edge_http.rs','\n#[cfg(test)]\nmod review_probes')]:
    p=relay/'src'/name;src=p.read_text();p.write_text(src.split(marker)[0])
imports = original[:original.index('#[tokio::test]')]
fixture = original[original.index('    let dir = tempfile'):original.index('    let route = published')]
fixture = fixture.replace('token(&signing, &root, "alice/**", "alice/**")', 'token(&signing, &root, "**", "**")')
fixture = fixture.replace('moq_tokio::crypto::install_default().unwrap();','let _ = moq_tokio::crypto::install_default();')
base = '''
    let subscriber = token(&signing, &root, "alice/**", "**");
'''
cases = {}
cases['review_slow_body_retains_at_most_32_live_frames'] = base + '''
    use http_body_util::BodyExt;
    let mut body = edge.open_roster(Some(&subscriber), Some(&root), std::time::SystemTime::now(), &Default::default()).await.unwrap();
    // Do not poll the body while repeated joins/leaves arrive: this is a slow consumer.
    for i in 0..40 {
        let route = published.publish.route(format!("p{i}"), Default::default()).unwrap();
        route.announce().unwrap();
        tokio::time::sleep(Duration::from_millis(5)).await;
        drop(route);
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let mut frames=0;
    while let Ok(Some(Ok(frame))) = tokio::time::timeout(Duration::from_millis(50),body.frame()).await {
        if let Some(data)=frame.data_ref() { if String::from_utf8_lossy(data).contains("event: present") || String::from_utf8_lossy(data).contains("event: absent") {frames+=1;} }
    }
    assert!(frames<=32, "retained {frames} live frames without a single body poll or transport flush");
'''
cases['review_idle_stream_sends_heartbeat'] = base + '''
    let mut stream=TcpStream::connect(addr).await.unwrap();
    stream.write_all(request(&subscriber,&root).as_bytes()).await.unwrap();
    let initial=read_until(&mut stream,"event: snapshot",Duration::from_secs(2)).await;
    assert!(initial.contains("200"), "{initial}");
    let heartbeat=read_until(&mut stream,":",Duration::from_millis(16000)).await;
    assert!(!heartbeat.is_empty(), "no heartbeat in 16 seconds");
'''
cases['review_five_concurrent_requests_hold_four_refs'] = base + '''
    let mut tasks=Vec::new();
    let barrier=Arc::new(tokio::sync::Barrier::new(5));
    for _ in 0..5 {let barrier=barrier.clone();let token=subscriber.clone();let root=root.clone();tasks.push(tokio::spawn(async move {
        let mut stream=TcpStream::connect(addr).await.unwrap();barrier.wait().await;
        stream.write_all(request(&token,&root).as_bytes()).await.unwrap();
        let result=read_until(&mut stream,"\\r\\n\\r\\n",Duration::from_secs(3)).await;(stream,result)
    }));}
    let mut held=Vec::new();for task in tasks {held.push(task.await.unwrap());}
    assert_eq!(held.iter().filter(|(_,s)|s.starts_with("HTTP/1.1 200")).count(),4);
    assert_eq!(held.iter().filter(|(_,s)|s.starts_with("HTTP/1.1 503")).count(),1);
    assert_eq!(edge.refs(&subscriber),4);
    drop(held);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(edge.refs(&subscriber),0);
'''
cases['review_initial_65_refused_and_live_65_invalidates'] = base + '''
    let mut routes=Vec::new();
    for i in 0..65 {let route=published.publish.route(format!("p{i}"),Default::default()).unwrap();route.announce().unwrap();routes.push(route);}
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut stream=TcpStream::connect(addr).await.unwrap();stream.write_all(request(&subscriber,&root).as_bytes()).await.unwrap();
    let result=read_until(&mut stream,"\\r\\n\\r\\n",Duration::from_secs(3)).await;
    assert!(result.starts_with("HTTP/1.1 503"),"{result}");
    routes.pop();tokio::time::sleep(Duration::from_millis(100)).await;
    let mut stream=TcpStream::connect(addr).await.unwrap();stream.write_all(request(&subscriber,&root).as_bytes()).await.unwrap();
    let result=read_until(&mut stream,"event: snapshot",Duration::from_secs(3)).await;
    assert!(result.starts_with("HTTP/1.1 200"),"{result}");
    let extra=published.publish.route("overflow",Default::default()).unwrap();extra.announce().unwrap();
    let result=read_until(&mut stream,"event: reset",Duration::from_secs(1)).await;
    assert!(!result.contains("event: present"),"overflowing live addition was emitted: {result}");
    let mut b=[0;16];let n=tokio::time::timeout(Duration::from_secs(1),stream.read(&mut b)).await;
    assert!(matches!(n,Ok(Ok(0))|Ok(Err(_))),"overflow stream did not end: {n:?}");
'''
cases['review_narrow_actual_members_and_replacement'] = '''
    let alice=published.publish.route("alice/cam",moq_net::origin::RouteOptions::default().with_instance("01900000-0000-7000-8000-000000000001".parse().unwrap(),0)).unwrap();alice.announce().unwrap();
    let bob=published.publish.route("bob/cam",Default::default()).unwrap();bob.announce().unwrap();
    let subscriber=token(&signing,&root,"**","alice/**");
    let mut stream=TcpStream::connect(addr).await.unwrap();stream.write_all(request(&subscriber,&root).as_bytes()).await.unwrap();
    let result=read_until(&mut stream,"event: snapshot",Duration::from_secs(3)).await;
    assert!(result.contains("alice/cam") && !result.contains("bob/cam"),"{result}");
    let replacement=published.publish.route("alice/cam",moq_net::origin::RouteOptions::default().with_instance("01900000-0000-7000-8000-000000000002".parse().unwrap(),1)).unwrap();replacement.announce().unwrap();tokio::time::sleep(Duration::from_millis(100)).await;drop(alice);
    let result=read_until(&mut stream,"absent",Duration::from_millis(150)).await;
    assert!(!result.contains("absent"),"{result}");
    drop(replacement);let result=read_until(&mut stream,"absent",Duration::from_secs(1)).await;assert!(result.contains("alice/cam"),"{result}");
'''


cases['review_dropping_roster_drops_driver_but_keeps_shared_media_ref'] = base + r'''
    use http_body_util::BodyExt;
    let checked=edge.admit(Some(&subscriber),Some(&root),None,mjolnir_relay::edge::Op::Publish,"alice/cam",std::time::SystemTime::now()).unwrap();
    let media_id=edge.attach(&checked,"v=0","v=0",std::time::SystemTime::now()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let before=Arc::strong_count(&edge);
    for _ in 0..4 {
        let mut body=edge.open_roster(Some(&subscriber),Some(&root),std::time::SystemTime::now(),&Default::default()).await.unwrap();
        assert!(body.frame().await.is_some());drop(body);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(edge.refs(&subscriber),1,"shared media ref was lost");assert_eq!(edge.session_count(),1);
    let after=Arc::strong_count(&edge);
    edge.delete(&media_id,Some(&subscriber),std::time::SystemTime::now()).unwrap();
    assert_eq!(after,before,"four dropped response bodies left driver Edge owners behind");
'''


cases['review_full_auth_and_real_sibling_isolation'] = base + r'''
    let a=published.publish.route("alice/cam",Default::default()).unwrap();a.announce().unwrap();
    let sibling_token=token(&signing,&other,"**","**");
    let sibling=mjolnir_relay::moq_session::dial(&mjolnir_relay::moq_session::MoqConfig{relay:url.clone(),tls_root:Some(cert.clone()),media:moq_webrtc::Server::bind("127.0.0.1:0".parse().unwrap(),Default::default()).await.unwrap()},&sibling_token,Duration::from_secs(5)).await.unwrap();
    let b=sibling.publish.route("outsider/cam",Default::default()).unwrap();b.announce().unwrap();
    for (token,root,yes,no) in [(&subscriber,&root,"alice/cam","outsider/cam"),(&sibling_token,&other,"outsider/cam","alice/cam")] {
        let mut stream=TcpStream::connect(addr).await.unwrap();stream.write_all(request(token,root).as_bytes()).await.unwrap();
        let text=read_until(&mut stream,"event: snapshot",Duration::from_secs(3)).await;
        assert!(text.contains(yes)&&!text.contains(no),"{text}");
    }
    let wall=kio::clock::wall();
    let claims=Claims::default().with_root(root.clone()).with_publish(["**".parse().unwrap()]).with_issued(wall).with_expires(wall+Duration::from_secs(60));
    let publish_only=signing.sign(&claims).unwrap();
    for (req,status) in [("GET /roster HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n".to_string(),"401"),(request(&publish_only,&root),"403"),(request(&subscriber,&other),"403")] {
        let mut stream=TcpStream::connect(addr).await.unwrap();stream.write_all(req.as_bytes()).await.unwrap();let text=read_until(&mut stream,"\r\n\r\n",Duration::from_secs(2)).await;
        assert!(text.starts_with(&format!("HTTP/1.1 {status}")),"{text}");assert!(!text.contains("event: snapshot"));
    }
'''

imports += (Path(__file__).parent/'held-io.rs').read_text()
for reason in ['drain','eof']:
    cases['review_held_http1_write_stops_on_'+reason] = base + r'''
    let (server,mut client)=tokio::io::duplex(65536);let held=Arc::new(AtomicBool::new(false));
    let mut task=tokio::spawn(mjolnir_relay::edge_http::serve_connection(HoldIo{inner:server,held:held.clone()},edge.router()));
    client.write_all(request(&subscriber,&root).as_bytes()).await.unwrap();
    let mut initial=Vec::new();let mut b=[0u8;2048];
    while !String::from_utf8_lossy(&initial).contains("event: snapshot") {
        let n=tokio::time::timeout(Duration::from_secs(2),client.read(&mut b)).await.unwrap().unwrap();assert!(n>0);initial.extend_from_slice(&b[..n]);
    }
    held.store(true,std::sync::atomic::Ordering::SeqCst);
    let route=published.publish.route("alice/new",Default::default()).unwrap();route.announce().unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
''' + ('    edge.drain();\n' if reason=='drain' else '    client.shutdown().await.unwrap();\n') + r'''
    let outcome=tokio::time::timeout(Duration::from_millis(500),&mut task).await;task.abort();
    assert!(outcome.is_ok(),"HTTP1 stayed blocked after cancellation: {outcome:?}");
'''

(relay/'tests/review_roster.rs').write_text(imports+'\n'.join('#[tokio::test]\nasync fn '+name+'() {\n'+fixture+body+'}\n' for name,body in cases.items()))
# Private adapter probes: no behavioral substitutions; construct the actual gate and IO.
with (relay/'src/edge.rs').open('a') as f:f.write('\n#[cfg(test)] pub(crate) fn review_stop() -> Arc<PendingStop> { PendingStop::new() }\n')
with (relay/'src/edge_http.rs').open('a') as f:f.write(r'''
#[cfg(test)]
mod review_probes {
 use super::*;
 use std::time::{Duration,Instant};
 use tokio::io::{AsyncWriteExt,AsyncReadExt};
 struct Stall;
 impl AsyncWrite for Stall {
  fn poll_write(self:Pin<&mut Self>,_:&mut Context<'_>,_:&[u8])->Poll<std::io::Result<usize>> {Poll::Pending}
  fn poll_flush(self:Pin<&mut Self>,_:&mut Context<'_>)->Poll<std::io::Result<()>> {Poll::Pending}
  fn poll_shutdown(self:Pin<&mut Self>,_:&mut Context<'_>)->Poll<std::io::Result<()>> {Poll::Ready(Ok(()))}
 }
 #[tokio::test]
 async fn review_blocked_scalar_write_wakes_at_deadline() {
  let ctx=DeliveryContext::new();let gate=crate::roster::gate(crate::edge::review_stop());ctx.attach_roster(gate.clone());
  gate.begin(Instant::now()-Duration::from_millis(4900));let mut io=DeliveryIo::new(Stall,ctx);
  let mut task=tokio::spawn(async move {io.write_all(b"frame").await});
  let outcome=tokio::time::timeout(Duration::from_millis(300),&mut task).await;task.abort();
  assert!(matches!(outcome,Ok(Ok(Err(_)))),"deadline did not wake blocked write: {outcome:?}");
 }
 #[tokio::test]
 async fn review_blocked_vectored_write_wakes_at_deadline() {
  let ctx=DeliveryContext::new();let gate=crate::roster::gate(crate::edge::review_stop());ctx.attach_roster(gate.clone());
  gate.begin(Instant::now()-Duration::from_millis(4900));let mut io=DeliveryIo::new(Stall,ctx);
  let mut task=tokio::spawn(async move {io.write_vectored(&[std::io::IoSlice::new(b"frame")]).await});
  let outcome=tokio::time::timeout(Duration::from_millis(300),&mut task).await;task.abort();
  assert!(matches!(outcome,Ok(Ok(Err(_)))),"deadline did not wake blocked write: {outcome:?}");
 }
 #[tokio::test]
 async fn review_blocked_flush_wakes_at_deadline() {
  let ctx=DeliveryContext::new();let gate=crate::roster::gate(crate::edge::review_stop());ctx.attach_roster(gate.clone());
  gate.begin(Instant::now()-Duration::from_millis(4900));let mut io=DeliveryIo::new(Stall,ctx);
  let mut task=tokio::spawn(async move {io.flush().await});
  let outcome=tokio::time::timeout(Duration::from_millis(300),&mut task).await;task.abort();
  assert!(matches!(outcome,Ok(Ok(Err(_)))),"deadline did not wake blocked flush: {outcome:?}");
 }
 #[tokio::test]
 async fn review_read_eof_has_no_direct_gate_signal() {
  let ctx=DeliveryContext::new();let stop=crate::edge::review_stop();ctx.attach_roster(crate::roster::gate(stop.clone()));
  let (server,mut client)=tokio::io::duplex(64);let mut io=DeliveryIo::new(server,ctx);client.shutdown().await.unwrap();
  assert_eq!(io.read(&mut [0u8;1]).await.unwrap(),0);
  assert!(!stop.poll(&Context::from_waker(std::task::Waker::noop())),"diagnostic: adapter now signals EOF directly");
 }
}
''')
print('Installed review-only test overlays in',root)

with (relay/'src/edge.rs').open('a') as f:f.write((Path(__file__).parent/'capacity.rs').read_text())
