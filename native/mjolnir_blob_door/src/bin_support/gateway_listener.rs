use std::future::Future;
use std::io::{self, IoSlice};
use std::net::SocketAddr;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::serve::Listener;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{sleep, Sleep};

const WRITE_IDLE: Duration = Duration::from_secs(30);

pub(crate) fn configured_bind() -> io::Result<Option<SocketAddr>> {
    let value = match std::env::var("BLOB_DOOR_GATEWAY_BIND") {
        Ok(value) => value,
        Err(std::env::VarError::NotPresent) => return Ok(None),
        Err(err) => return Err(io::Error::new(io::ErrorKind::InvalidInput, err)),
    };
    let addr = value.parse().map_err(|err| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid BLOB_DOOR_GATEWAY_BIND: {err}"),
        )
    })?;
    require_loopback(addr)?;
    Ok(Some(addr))
}

fn require_loopback(addr: SocketAddr) -> io::Result<()> {
    if !addr.ip().is_loopback() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "BLOB_DOOR_GATEWAY_BIND must be loopback",
        ));
    }
    Ok(())
}

pub(crate) struct GatewayListener(TcpListener);

impl GatewayListener {
    pub(crate) async fn bind(addr: SocketAddr) -> io::Result<Self> {
        require_loopback(addr)?;
        Ok(Self(TcpListener::bind(addr).await?))
    }
}

impl Listener for GatewayListener {
    type Io = WriteDeadline<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        let (stream, addr) = Listener::accept(&mut self.0).await;
        (WriteDeadline::new(stream, WRITE_IDLE), addr)
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.0.local_addr()
    }
}

pub(crate) struct WriteDeadline<T> {
    stream: T,
    idle: Duration,
    deadline: Option<Pin<Box<Sleep>>>,
}

impl<T> WriteDeadline<T> {
    fn new(stream: T, idle: Duration) -> Self {
        Self {
            stream,
            idle,
            deadline: None,
        }
    }

    fn check_write<R>(
        &mut self,
        cx: &mut Context<'_>,
        result: Poll<io::Result<R>>,
    ) -> Poll<io::Result<R>> {
        // Start the clock only once the socket blocks. Reads and waits for the
        // response body do not consume the write deadline.
        if result.is_ready() {
            self.deadline = None;
            return result;
        }
        let deadline = self
            .deadline
            .get_or_insert_with(|| Box::pin(sleep(self.idle)));
        match deadline.as_mut().poll(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(()) => Poll::Ready(Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "blob gateway client write idle timeout",
            ))),
        }
    }
}

impl<T: AsyncRead + Unpin> AsyncRead for WriteDeadline<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for WriteDeadline<T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.stream).poll_write(cx, buf);
        self.check_write(cx, result)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.stream).poll_write_vectored(cx, bufs);
        self.check_write(cx, result)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let result = Pin::new(&mut self.stream).poll_flush(cx);
        self.check_write(cx, result)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let result = Pin::new(&mut self.stream).poll_shutdown(cx);
        self.check_write(cx, result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt};
    use tokio::time::timeout;

    #[tokio::test]
    async fn stalled_write_times_out_with_peer_open() {
        let (stream, mut peer) = duplex(1);
        let mut io = WriteDeadline::new(stream, Duration::from_millis(5));
        io.write_all(b"a").await.unwrap();

        let error = timeout(Duration::from_secs(1), io.write_all(b"b"))
            .await
            .expect("the write deadline must wake a stalled write")
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert_eq!(peer.read_u8().await.unwrap(), b'a');
    }

    #[tokio::test]
    async fn progress_clears_the_pending_write_deadline() {
        let (stream, mut peer) = duplex(1);
        let mut io = WriteDeadline::new(stream, WRITE_IDLE);
        io.write_all(b"a").await.unwrap();
        let mut write = Box::pin(io.write_all(b"b"));
        assert!(futures_util::poll!(write.as_mut()).is_pending());
        drop(write);
        assert!(io.deadline.is_some());

        assert_eq!(peer.read_u8().await.unwrap(), b'a');
        io.write_all(b"b").await.unwrap();
        assert!(io.deadline.is_none());
    }

    #[tokio::test]
    async fn listener_refuses_non_loopback_addresses() {
        for addr in ["0.0.0.0:0", "[::]:0", "100.64.0.1:0"] {
            let Err(err) = GatewayListener::bind(addr.parse().unwrap()).await else {
                panic!("accepted non-loopback bind {addr}");
            };
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        }
    }
}
