// SPDX-License-Identifier: MIT OR Apache-2.0

use std::net::SocketAddr;

use bao_tree::{ChunkNum, ChunkRanges};
use iroh::{
    endpoint::{
        presets, Builder, Connection, NetReportConfig, PortmapperConfig, QuicTransportConfig,
    },
    Endpoint, EndpointId, RelayMode,
};
use iroh_blobs::protocol::{GetRequest, Request as BlobRequest};
use mjolnir_blob_transfer::{
    decode_range, strip_iroh_prefix, wire_upper_bound, DecodeError, GroupSink, Reservation,
    WireBudget,
};

use crate::{direct, relay::Relay, Error, Interval, Pin};

/// The one path an attempt can use. There is no fallback between variants.
#[derive(Debug, Clone)]
pub(crate) enum Route {
    Direct {
        bind: SocketAddr,
        remote: SocketAddr,
    },
    Relay(Relay),
}

/// An endpoint with no transport, lookup service, probe or inbound stream.
/// Each route adds exactly one transport.
pub(crate) fn builder() -> Builder {
    Endpoint::builder(presets::Minimal)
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
}

pub(crate) struct Request {
    pub peer: EndpointId,
    pub route: Route,
    pub pin: Pin,
    pub interval: Interval,
}

impl Request {
    pub async fn fetch(
        &self,
        budget: &WireBudget,
        sink: &mut impl GroupSink,
        active: &mut Option<Active>,
    ) -> Result<(), Error> {
        let Interval { start, end } = self.interval;
        let bound = wire_upper_bound(self.pin.len, start, end).map_err(|_| Error::Scope)?;
        let proof_cap = bound + 1; // one trailing byte
        let request = GetRequest::blob_ranges(
            self.pin.root.into(),
            ChunkRanges::from(ChunkNum(start / 1024)..ChunkNum(end.div_ceil(1024))),
        );
        let frame = postcard::to_allocvec(&BlobRequest::Get(request)).map_err(|_| Error::Iroh)?;
        let mut meter = Meter {
            budget,
            reservation: budget
                .reserve(frame.len() as u64 + 8 + proof_cap)
                .map_err(Error::Budget)?,
            charged: 0,
        };
        // The immutable directory permits one route per peer. Never
        // reuse a connection across peers, sessions or policy changes.
        if active
            .as_ref()
            .is_some_and(|a| a.peer != self.peer || a.conn.close_reason().is_some())
        {
            active.take();
        }
        if active.is_none() {
            let (endpoint, addr) = match &self.route {
                Route::Direct { bind, remote } => {
                    direct::endpoint(*bind, self.peer, *remote).await?
                }
                Route::Relay(relay) => relay.endpoint(self.peer).await?,
            };
            let conn = endpoint
                .connect(addr, iroh_blobs::ALPN)
                .await
                .map_err(|_| Error::Iroh)?;
            *active = Some(Active {
                peer: self.peer,
                endpoint,
                conn,
            });
        }
        let conn = &active.as_ref().ok_or(Error::Iroh)?.conn;
        let (mut send, mut recv) = conn.open_bi().await.map_err(|_| Error::Iroh)?;
        // A failed or cancelled write can have sent part of the frame.
        meter.charged = frame.len() as u64;
        send.write_all(&frame).await.map_err(|_| Error::Iroh)?;
        send.finish().map_err(|_| Error::Iroh)?;

        let mut prefix = [0; 8];
        let mut offset = 0;
        while offset < prefix.len() {
            let count = recv
                .read(&mut prefix[offset..])
                .await
                .map_err(|_| Error::Iroh)?
                .ok_or(Error::Prefix)?;
            meter.charged += count as u64;
            offset += count;
        }
        strip_iroh_prefix(self.pin.len, &prefix).ok_or(Error::Prefix)?;

        let mut body = Vec::new();
        body.try_reserve_exact(proof_cap as usize)
            .map_err(|_| Error::Limits)?;
        let mut buf = [0; 16 * 1024];
        while (body.len() as u64) < proof_cap {
            let max = buf.len().min(proof_cap as usize - body.len());
            let Some(count) = recv.read(&mut buf[..max]).await.map_err(|_| Error::Iroh)? else {
                break;
            };
            meter.charged += count as u64;
            body.extend_from_slice(&buf[..count]);
        }
        if body.len() as u64 > bound {
            return Err(Error::Decode(DecodeError::Oversize));
        }
        decode_range(&self.pin, start, end, body.as_slice(), sink).map_err(Error::Decode)
    }
}

struct Meter<'a> {
    budget: &'a WireBudget,
    reservation: Reservation,
    charged: u64,
}

impl Drop for Meter<'_> {
    fn drop(&mut self) {
        self.budget
            .commit(self.reservation, self.charged)
            .expect("bounded exclusive reservation");
    }
}

pub(crate) struct Active {
    peer: EndpointId,
    endpoint: Endpoint,
    conn: Connection,
}

impl Drop for Active {
    fn drop(&mut self) {
        self.conn.close(0u32.into(), b"");
        // A dropped download must not keep any data streams alive. Give
        // the endpoint a short opportunity to transmit the connection close.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let endpoint = self.endpoint.clone();
            runtime.spawn(async move {
                let _ =
                    tokio::time::timeout(std::time::Duration::from_secs(2), endpoint.close()).await;
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mjolnir_blob_transfer::{BudgetError, GROUP};

    #[tokio::test]
    async fn outstanding_reservation_blocks_a_new_iroh_attempt() {
        let req = Request {
            peer: iroh::SecretKey::generate().public(),
            route: Route::Direct {
                bind: "127.0.0.1:0".parse().unwrap(),
                remote: "127.0.0.1:9".parse().unwrap(),
            },
            pin: Pin {
                root: [0; 32],
                len: GROUP,
            },
            interval: Interval {
                start: 0,
                end: GROUP,
            },
        };
        let budget = WireBudget::new(2 * GROUP);
        let held = budget.reserve(GROUP).unwrap();
        struct Reject;
        impl GroupSink for Reject {
            fn write_group(
                &mut self,
                _: u64,
                _: &[u8],
            ) -> Result<(), mjolnir_blob_transfer::SinkReject> {
                panic!("a blocked reservation must never decode");
            }
        }
        assert!(matches!(
            req.fetch(&budget, &mut Reject, &mut None).await,
            Err(Error::Budget(BudgetError::Exhausted))
        ));
        assert_eq!(budget.charged(), 0);
        assert_eq!(budget.reserved(), GROUP);
        budget.abort(held).unwrap();
        assert_eq!(budget.reserved(), 0);
    }
}
