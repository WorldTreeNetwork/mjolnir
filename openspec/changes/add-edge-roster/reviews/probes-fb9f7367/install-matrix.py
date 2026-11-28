from pathlib import Path
import sys
root=Path(sys.argv[1]); relay=root/'native/mjolnir_relay'
s=(relay/'tests/review_roster.rs').read_text()
imports=s[:s.index('struct HoldIo')]
body=s.split('async fn review_held_http1_write_stops_on_drain() {',1)[1].split('\n}\n',1)[0]
held='''
struct MatrixIo { inner: tokio::io::DuplexStream, held: Arc<AtomicBool>, hit: Arc<AtomicBool>, mode: u8 }
impl tokio::io::AsyncRead for MatrixIo {
 fn poll_read(mut self:std::pin::Pin<&mut Self>,cx:&mut std::task::Context<'_>,buf:&mut tokio::io::ReadBuf<'_>)->std::task::Poll<std::io::Result<()>> {std::pin::Pin::new(&mut self.inner).poll_read(cx,buf)}
}
impl tokio::io::AsyncWrite for MatrixIo {
 fn poll_write(mut self:std::pin::Pin<&mut Self>,cx:&mut std::task::Context<'_>,buf:&[u8])->std::task::Poll<std::io::Result<usize>> {if self.held.load(std::sync::atomic::Ordering::SeqCst)&&self.mode==0 {self.hit.store(true,std::sync::atomic::Ordering::SeqCst);return std::task::Poll::Pending}std::pin::Pin::new(&mut self.inner).poll_write(cx,buf)}
 fn poll_flush(mut self:std::pin::Pin<&mut Self>,cx:&mut std::task::Context<'_>)->std::task::Poll<std::io::Result<()>> {if self.held.load(std::sync::atomic::Ordering::SeqCst)&&self.mode==2 {self.hit.store(true,std::sync::atomic::Ordering::SeqCst);return std::task::Poll::Pending}std::pin::Pin::new(&mut self.inner).poll_flush(cx)}
 fn poll_shutdown(mut self:std::pin::Pin<&mut Self>,cx:&mut std::task::Context<'_>)->std::task::Poll<std::io::Result<()>> {std::pin::Pin::new(&mut self.inner).poll_shutdown(cx)}
 fn poll_write_vectored(mut self:std::pin::Pin<&mut Self>,cx:&mut std::task::Context<'_>,buf:&[std::io::IoSlice<'_>])->std::task::Poll<std::io::Result<usize>> {if self.held.load(std::sync::atomic::Ordering::SeqCst)&&self.mode==1 {self.hit.store(true,std::sync::atomic::Ordering::SeqCst);return std::task::Poll::Pending}std::pin::Pin::new(&mut self.inner).poll_write_vectored(cx,buf)}
 fn is_write_vectored(&self)->bool {self.mode==1}
}
'''
result=imports+held
for mode,name in enumerate(['scalar','vectored','flush']):
 for reason in ['drain','expiry','death']:
  b=body.replace('let subscriber = token(&signing, &root, "alice/**", "**");','''let wall=kio::clock::wall();
    let life=Duration::from_secs(2);
    let subscriber=signing.sign(&Claims::default().with_root(root.clone()).with_publish(["alice/**".parse().unwrap()]).with_subscribe(["**".parse().unwrap()]).with_issued(wall).with_expires(wall+life)).unwrap();''' if reason=='expiry' else 'let subscriber = token(&signing, &root, "alice/**", "**");')
  b=b.replace('let mut task=tokio::spawn','let hit=Arc::new(AtomicBool::new(false));\n    let mut task=tokio::spawn').replace('HoldIo{inner:server,held:held.clone()}',f'MatrixIo{{inner:server,held:held.clone(),hit:hit.clone(),mode:{mode}}}')
  b=b.replace('edge.drain();', 'assert!(hit.load(std::sync::atomic::Ordering::SeqCst),"target operation never blocked");\n    '+{'drain':'edge.drain();','expiry':'tokio::time::sleep(life).await;','death':'let shared=edge.pool.lock().unwrap().links.get(&subscriber).unwrap().shared.clone().unwrap();shared.close();'}[reason])
  result+='\n#[tokio::test]\nasync fn review_matrix_'+name+'_'+reason+'() {\n'+b+'\n}\n'
result=result.replace('mjolnir_relay::','crate::')
with (relay/'src/edge.rs').open('a') as f:f.write('\n#[cfg(test)] mod review_cancel_matrix {\n'+result+'\n}\n')
