// SPDX-License-Identifier: AGPL-3.0-or-later

//! Proof indexes and `bao-g16-v1` bodies made from local files.

use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};

use bao_tree::io::outboard::PostOrderOutboard;
use bao_tree::io::sync::{encode_ranges_validated, outboard_post_order};
use bao_tree::{BaoTree, BlockSize, ChunkNum, ChunkRanges};
use mjolnir_blob_transfer::{wire_upper_bound, Interval, Pin, PlanError, GROUP};

fn tree(len: u64) -> BaoTree {
    BaoTree::new(len, BlockSize::from_chunk_log(4))
}

/// One 64-byte pair for each group after the first.
pub(crate) fn index_len(len: u64) -> u64 {
    len.div_ceil(GROUP).saturating_sub(1) * 64
}

/// Hash all of `data` and write its index. True when `data` is the object.
pub(crate) fn build(data: &File, pin: &Pin, index: &File) -> io::Result<bool> {
    let mut out = BufWriter::new(index);
    let same = hash(data, pin, &mut out)?;
    out.flush()?;
    Ok(same)
}

/// Read all of `data` and `index`. True when both match the pin.
pub(crate) fn check(data: &File, pin: &Pin, index: &File) -> io::Result<bool> {
    let mut stored = Compare {
        stored: BufReader::new(index),
        same: true,
    };
    let object = hash(data, pin, &mut stored)?;
    let trailing = stored.stored.read(&mut [0])? != 0;
    Ok(object && stored.same && !trailing)
}

fn hash(data: &File, pin: &Pin, index: impl Write) -> io::Result<bool> {
    if data.metadata()?.len() != pin.len {
        return Ok(false);
    }
    let mut reader = BufReader::with_capacity(GROUP as usize, data);
    let root = outboard_post_order(&mut reader, tree(pin.len), index)?;
    Ok(*root.as_bytes() == pin.root)
}

struct Compare<R> {
    stored: R,
    same: bool,
}

impl<R: Read> Write for Compare<R> {
    fn write(&mut self, new: &[u8]) -> io::Result<usize> {
        let mut old = [0; 64];
        for part in new.chunks(old.len()) {
            let old = &mut old[..part.len()];
            self.same = self.same && self.stored.read_exact(old).is_ok() && old == part;
        }
        Ok(new.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The body for `at`, or `None` when the stored bytes cannot prove it.
/// Holds the whole body, so the caller bounds `at`.
pub(crate) fn body(
    data: &File,
    index: &File,
    pin: &Pin,
    at: Interval,
) -> Result<Option<Vec<u8>>, PlanError> {
    let bound = wire_upper_bound(pin.len, at.start, at.end)?;
    let mut out = Vec::with_capacity(usize::try_from(bound).map_err(|_| PlanError::Overflow)?);
    if pin.len == 0 {
        return Ok(Some(out));
    }
    let index = PostOrderOutboard {
        root: pin.root.into(),
        tree: tree(pin.len),
        data: index,
    };
    let chunks = ChunkNum(at.start / 1024)..ChunkNum(at.end.min(pin.len).div_ceil(1024));
    // The writer cannot fail, so any error is about the stored bytes.
    let made = encode_ranges_validated(data, index, &ChunkRanges::from(chunks), &mut out);
    Ok(made.is_ok().then_some(out))
}
