// SPDX-License-Identifier: MIT OR Apache-2.0

use std::{
    io,
    net::SocketAddr,
    sync::Arc,
    task::{ready, Context, Poll},
};

use iroh::{
    endpoint::{
        presets,
        transports::{CustomEndpoint, CustomSender, CustomTransport, RecvInfo, Transmit},
        NetReportConfig, PortmapperConfig, QuicTransportConfig,
    },
    Endpoint, EndpointAddr, EndpointId, RelayMode, TransportAddr,
};
use iroh_base::CustomAddr;
use n0_watcher::{Direct, Watchable};
use noq_udp::RecvMeta;
use tokio::{io::ReadBuf, net::UdpSocket};

// Custom addresses are internal routing keys. On the wire this is ordinary QUIC over UDP.
fn key(addr: SocketAddr) -> CustomAddr {
    CustomAddr::from_parts(0x4d4a424c4f42, addr.to_string().as_bytes())
}

#[derive(Debug)]
struct Route {
    bind: SocketAddr,
    remote: SocketAddr,
}

#[derive(Debug)]
struct Socket {
    udp: UdpSocket,
    local: CustomAddr,
    remote: SocketAddr,
    remote_key: CustomAddr,
    local_watch: Watchable<Vec<CustomAddr>>,
}

impl CustomTransport for Route {
    fn bind(&self) -> io::Result<Box<dyn CustomEndpoint>> {
        let udp = std::net::UdpSocket::bind(self.bind)?;
        udp.connect(self.remote)?;
        udp.set_nonblocking(true)?;
        let local = key(udp.local_addr()?);
        Ok(Box::new(Receiver(Arc::new(Socket {
            udp: UdpSocket::from_std(udp)?,
            local_watch: Watchable::new(vec![local.clone()]),
            local,
            remote: self.remote,
            remote_key: key(self.remote),
        }))))
    }
}

#[derive(Debug)]
struct Receiver(Arc<Socket>);

impl CustomEndpoint for Receiver {
    fn watch_local_addrs(&self) -> Direct<Vec<CustomAddr>> {
        self.0.local_watch.watch()
    }

    fn create_sender(&self) -> Arc<dyn CustomSender> {
        self.0.clone()
    }

    fn poll_recv(
        &mut self,
        cx: &mut Context<'_>,
        bufs: &mut [io::IoSliceMut<'_>],
        metas: &mut [RecvMeta],
        infos: &mut [RecvInfo],
    ) -> Poll<io::Result<usize>> {
        let mut buf = ReadBuf::new(&mut bufs[0]);
        ready!(self.0.udp.poll_recv(cx, &mut buf))?;
        let len = buf.filled().len();
        metas[0] = RecvMeta::default();
        metas[0].addr = self.0.remote;
        metas[0].len = len;
        metas[0].stride = len;
        infos[0] = RecvInfo::new(self.0.remote_key.clone(), Some(self.0.local.clone()));
        Poll::Ready(Ok(1))
    }
}

impl CustomSender for Socket {
    fn is_valid_send_addr(&self, addr: &CustomAddr) -> bool {
        *addr == self.remote_key
    }

    fn poll_send(
        &self,
        cx: &mut Context<'_>,
        dst: &CustomAddr,
        _src: Option<&CustomAddr>,
        datagram: &Transmit<'_>,
    ) -> Poll<io::Result<()>> {
        if !self.is_valid_send_addr(dst) {
            return Poll::Ready(Err(io::ErrorKind::PermissionDenied.into()));
        }
        let len = ready!(self.udp.poll_send(cx, datagram.contents))?;
        if len != datagram.contents.len() {
            return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
        }
        Poll::Ready(Ok(()))
    }
}

pub(crate) async fn endpoint(
    bind: SocketAddr,
    peer: EndpointId,
    remote: SocketAddr,
) -> Result<(Endpoint, EndpointAddr), crate::Error> {
    let endpoint = Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .clear_address_lookup()
        .clear_ip_transports()
        .net_report_config(NetReportConfig::minimal())
        .portmapper_config(PortmapperConfig::Disabled)
        .transport_config(
            QuicTransportConfig::builder()
                .max_concurrent_bidi_streams(0u32.into())
                .max_concurrent_uni_streams(0u32.into())
                .datagram_receive_buffer_size(None)
                .send_observed_address_reports(false)
                .receive_observed_address_reports(false)
                .build(),
        )
        .add_custom_transport(Arc::new(Route { bind, remote }))
        .bind()
        .await
        .map_err(|_| crate::Error::Iroh)?;
    let addr = EndpointAddr::from_parts(peer, [TransportAddr::Custom(key(remote))]);
    Ok((endpoint, addr))
}
