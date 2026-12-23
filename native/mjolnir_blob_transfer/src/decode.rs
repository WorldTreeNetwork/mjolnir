//! Incremental decode of one `bao-g16-v1` range body.
//!
//! The body is a preorder walk: 64-byte parent pairs and the raw bytes of
//! each selected group. No length prefix. Groups are handed to the sink only
//! after bao-tree accepts them. The sink write is still provisional until
//! this function returns `Ok`, because a later trailing byte rejects the body.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

use std::io::{self, Read};

use bao_tree::io::sync::DecodeResponseIter;
use bao_tree::io::BaoContentItem;
use bao_tree::{BaoTree, BlockSize, ChunkNum, ChunkRanges};

use crate::plan::{effective_interval, wire_upper_bound, PlanError, GROUP};
use crate::{empty_root, Pin};

const BLOCK: BlockSize = BlockSize::from_chunk_log(4);

#[derive(Debug)]
pub enum DecodeError {
    Plan(PlanError),
    /// Root, parent, leaf, or a short body failed.
    Hash,
    /// `L = 0` and the pinned root is not BLAKE3("").
    EmptyRoot,
    /// Bytes remain after a complete proof.
    Trailing,
    /// The body is longer than the checked parent bound.
    Oversize,
    /// The sink refused the group. Nothing after it was written.
    Sink,
}

impl From<PlanError> for DecodeError {
    fn from(value: PlanError) -> Self {
        Self::Plan(value)
    }
}

/// Receives one verified group. `offset` is the group's start in the object.
/// `group` is at most [`GROUP`] bytes and is shorter only for the final group.
/// The sink refused a verified group. Decode stops and writes nothing further.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SinkReject;

pub trait GroupSink {
    fn write_group(&mut self, offset: u64, group: &[u8]) -> Result<(), SinkReject>;
}

/// Drop an iroh-blobs 8-byte little-endian length when it equals `pinned_len`.
/// The remainder is the public body. A mismatch returns `None` and the caller
/// must not decode the prefixed buffer.
pub fn strip_iroh_prefix(pinned_len: u64, prefixed: &[u8]) -> Option<&[u8]> {
    if prefixed.len() < 8 {
        return None;
    }
    let (head, rest) = prefixed.split_at(8);
    let mut len = [0u8; 8];
    len.copy_from_slice(head);
    if u64::from_le_bytes(len) != pinned_len {
        return None;
    }
    Some(rest)
}

/// Decode `body` for `[start, end)` under `pin`.
///
/// `end` may extend past `pin.len` and is clipped. The reader is consumed
/// up to the wire bound plus a one-byte EOF probe. A group that falls outside the effective
/// interval is a hash failure and is not written.
pub fn decode_range<R: Read, S: GroupSink>(
    pin: &Pin,
    start: u64,
    end: u64,
    body: R,
    sink: &mut S,
) -> Result<(), DecodeError> {
    let interval = effective_interval(pin.len, start, end)?;
    if interval.len() > crate::MAX_INTERVAL {
        return Err(DecodeError::Oversize);
    }
    if interval.is_empty() {
        if pin.root != empty_root() {
            return Err(DecodeError::EmptyRoot);
        }
        let mut extra = [0u8; 1];
        let mut body = body;
        match body.read(&mut extra) {
            Ok(0) => return Ok(()),
            Ok(_) => return Err(DecodeError::Trailing),
            Err(_) => return Err(DecodeError::Hash),
        }
    }
    let bound = wire_upper_bound(pin.len, interval.start, interval.end)?;
    let mut capped = Capped {
        inner: body,
        left: bound,
        blocked: false,
    };
    let tree = BaoTree::new(pin.len, BLOCK);
    let ranges = chunk_ranges(interval.start, interval.end);
    let iter = DecodeResponseIter::new(pin.root.into(), tree, &mut capped, ranges.as_ref());
    for item in iter {
        match item {
            Ok(BaoContentItem::Parent(_)) => {}
            Ok(BaoContentItem::Leaf(leaf)) => {
                if !group_in_interval(interval.start, interval.end, leaf.offset, leaf.data.len()) {
                    return Err(DecodeError::Hash);
                }
                sink.write_group(leaf.offset, &leaf.data)
                    .map_err(|SinkReject| DecodeError::Sink)?;
            }
            Err(_) => {
                if capped.blocked {
                    return Err(DecodeError::Oversize);
                }
                return Err(DecodeError::Hash);
            }
        }
    }
    if capped.blocked {
        return Err(DecodeError::Oversize);
    }
    let mut extra = [0u8; 1];
    match capped.inner.read(&mut extra) {
        Ok(0) => Ok(()),
        Ok(_) => Err(DecodeError::Trailing),
        Err(_) => Err(DecodeError::Hash),
    }
}

fn group_in_interval(start: u64, end: u64, offset: u64, len: usize) -> bool {
    let Some(len) = u64::try_from(len).ok() else {
        return false;
    };
    if len == 0 || len > GROUP || !offset.is_multiple_of(GROUP) {
        return false;
    }
    if offset < start || offset >= end {
        return false;
    }
    matches!(offset.checked_add(len), Some(stop) if stop <= end)
}

fn chunk_ranges(start: u64, end: u64) -> ChunkRanges {
    let from = ChunkNum(start / 1024);
    let to = ChunkNum(end.div_ceil(1024));
    ChunkRanges::from(from..to)
}

/// Stops the decoder once `left` bytes have been pulled. Further reads look
/// like EOF and set `blocked`, so a body past the bound cannot be accepted
/// as a clean end.
struct Capped<R> {
    inner: R,
    left: u64,
    blocked: bool,
}

impl<R: Read> Read for Capped<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.left == 0 {
            self.blocked = true;
            return Ok(0);
        }
        let max = usize::try_from(self.left).unwrap_or(usize::MAX);
        let take = buf.len().min(max);
        let n = self.inner.read(&mut buf[..take])?;
        self.left -= u64::try_from(n).unwrap_or(self.left);
        Ok(n)
    }
}
