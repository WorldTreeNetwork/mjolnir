// SPDX-License-Identifier: AGPL-3.0-or-later

//! bao-g16-v1 roots and range checks. Group size matches blob-store proofs.

use bao_tree::io::sync::ReadAt;
use std::io::{self, Cursor};

use bao_tree::io::outboard::PostOrderMemOutboard;
use bao_tree::io::sync::{encode_ranges_validated, DecodeResponseIter};
use bao_tree::io::BaoContentItem;
use bao_tree::{BaoTree, BlockSize, ChunkNum, ChunkRanges};

use crate::{Error, GROUP};

const BLOCK: BlockSize = BlockSize::from_chunk_log(4);

pub(crate) fn root(bytes: &[u8]) -> [u8; 32] {
    *blake3::hash(bytes).as_bytes()
}

pub(crate) fn outboard(bytes: &[u8]) -> Vec<u8> {
    if bytes.is_empty() {
        return Vec::new();
    }
    PostOrderMemOutboard::create(bytes, BLOCK).data
}

/// Address the reconstructed slice at its original offsets. Reads outside
/// the supplied data fail rather than synthesizing unverified padding.
struct Window<'a> {
    start: u64,
    data: &'a [u8],
}
impl ReadAt for Window<'_> {
    fn read_at(&self, at: u64, buf: &mut [u8]) -> io::Result<usize> {
        let index = at
            .checked_sub(self.start)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or(io::ErrorKind::InvalidInput)?;
        let mut input = self.data.get(index..).ok_or(io::ErrorKind::UnexpectedEof)?;
        std::io::Read::read(&mut input, buf)
    }
}

pub(crate) fn check_range(
    root: &[u8; 32],
    len: u64,
    outboard: &[u8],
    data: &[u8],
    start: u64,
    end: u64,
) -> Result<u64, Error> {
    if len == 0 {
        return if root == blake3::hash(b"").as_bytes() && start == 0 && end == 0 && data.is_empty()
        {
            Ok(0)
        } else {
            Err(Error::BaoMismatch)
        };
    }
    if start >= end
        || end > len
        || end - start != data.len() as u64
        || !start.is_multiple_of(GROUP)
        || (end != len && !end.is_multiple_of(GROUP))
    {
        return Err(Error::BadRange);
    }
    let tree = BaoTree::new(len, BLOCK);
    if outboard.len() as u64 != tree.outboard_size() {
        return Err(Error::BaoMismatch);
    }
    let ob = PostOrderMemOutboard {
        root: (*root).into(),
        tree,
        data: outboard,
    };
    let ranges = chunk_ranges(start, end);
    let mut body = Vec::new();
    encode_ranges_validated(Window { start, data }, &ob, &ranges, &mut body)
        .map_err(|_| Error::BaoMismatch)?;
    let mut next = start;
    for item in DecodeResponseIter::new(
        (*root).into(),
        tree,
        Cursor::new(body.as_slice()),
        ranges.as_ref(),
    ) {
        if let BaoContentItem::Leaf(leaf) = item.map_err(|_| Error::BaoMismatch)? {
            let offset = (next - start) as usize;
            if leaf.offset != next
                || data.get(offset..offset + leaf.data.len()) != Some(leaf.data.as_ref())
            {
                return Err(Error::BaoMismatch);
            }
            next += leaf.data.len() as u64;
        }
    }
    if next != end {
        return Err(Error::BaoMismatch);
    }
    Ok(body.len() as u64)
}

fn chunk_ranges(start: u64, end: u64) -> ChunkRanges {
    let from = ChunkNum(start / 1024);
    let to = ChunkNum(end.div_ceil(1024));
    ChunkRanges::from(from..to)
}
