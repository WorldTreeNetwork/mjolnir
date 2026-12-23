// SPDX-License-Identifier: MIT OR Apache-2.0

use std::net::SocketAddr;

use bao_tree::{ChunkNum, ChunkRanges};
use iroh::{endpoint::Connection, EndpointId};
use iroh_blobs::protocol::{GetRequest, Request as BlobRequest};
use mjolnir_blob_transfer::{
    decode_range, strip_iroh_prefix, wire_upper_bound, DecodeError, GroupSink, Reservation,
    WireBudget,
};

use crate::{direct, Error, Interval, Pin};

pub(crate) struct Request {
    pub bind: SocketAddr,
    pub peer: EndpointId,
    pub remote: SocketAddr,
    pub pin: Pin,
    pub interval: Interval,
}

impl Request {
    pub async fn fetch(&self, budget: &WireBudget, sink: &mut impl GroupSink) -> Result<(), Error> {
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
        let (endpoint, addr) = direct::endpoint(self.bind, self.peer, self.remote).await?;
        let conn = endpoint
            .connect(addr, iroh_blobs::ALPN)
            .await
            .map_err(|_| Error::Iroh)?;
        let conn = Close(conn);
        let (mut send, mut recv) = conn.0.open_bi().await.map_err(|_| Error::Iroh)?;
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

struct Close(Connection);

impl Drop for Close {
    fn drop(&mut self) {
        self.0.close(0u32.into(), b"");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mjolnir_blob_transfer::{BudgetError, GROUP};

    #[tokio::test]
    async fn outstanding_reservation_blocks_a_new_iroh_attempt() {
        let req = Request {
            bind: "127.0.0.1:0".parse().unwrap(),
            peer: iroh::SecretKey::generate().public(),
            remote: "127.0.0.1:9".parse().unwrap(),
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
            req.fetch(&budget, &mut Reject).await,
            Err(Error::Budget(BudgetError::Exhausted))
        ));
        assert_eq!(budget.charged(), 0);
        assert_eq!(budget.reserved(), GROUP);
        budget.abort(held).unwrap();
        assert_eq!(budget.reserved(), 0);
    }
}
