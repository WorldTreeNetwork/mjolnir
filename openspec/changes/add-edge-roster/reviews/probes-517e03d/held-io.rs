struct HoldIo { inner: tokio::io::DuplexStream, held: Arc<AtomicBool> }
impl tokio::io::AsyncRead for HoldIo {
 fn poll_read(mut self:std::pin::Pin<&mut Self>,cx:&mut std::task::Context<'_>,buf:&mut tokio::io::ReadBuf<'_>)->std::task::Poll<std::io::Result<()>> {std::pin::Pin::new(&mut self.inner).poll_read(cx,buf)}
}
impl tokio::io::AsyncWrite for HoldIo {
 fn poll_write(mut self:std::pin::Pin<&mut Self>,cx:&mut std::task::Context<'_>,buf:&[u8])->std::task::Poll<std::io::Result<usize>> {if self.held.load(std::sync::atomic::Ordering::SeqCst){return std::task::Poll::Pending}std::pin::Pin::new(&mut self.inner).poll_write(cx,buf)}
 fn poll_flush(mut self:std::pin::Pin<&mut Self>,cx:&mut std::task::Context<'_>)->std::task::Poll<std::io::Result<()>> {if self.held.load(std::sync::atomic::Ordering::SeqCst){return std::task::Poll::Pending}std::pin::Pin::new(&mut self.inner).poll_flush(cx)}
 fn poll_shutdown(mut self:std::pin::Pin<&mut Self>,cx:&mut std::task::Context<'_>)->std::task::Poll<std::io::Result<()>> {std::pin::Pin::new(&mut self.inner).poll_shutdown(cx)}
 fn poll_write_vectored(mut self:std::pin::Pin<&mut Self>,cx:&mut std::task::Context<'_>,buf:&[std::io::IoSlice<'_>])->std::task::Poll<std::io::Result<usize>> {if self.held.load(std::sync::atomic::Ordering::SeqCst){return std::task::Poll::Pending}std::pin::Pin::new(&mut self.inner).poll_write_vectored(cx,buf)}
 fn is_write_vectored(&self)->bool {true}
}
