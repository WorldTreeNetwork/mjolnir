//! Profile `bao-g16-v1` fixtures.
//!
//! The index is a raw postorder outboard: 64-byte pairs, left chaining value
//! then right, no length, header, root, or trailer. A proof body is the
//! bao-tree range encoding for one group-aligned half-open interval, with no
//! size prefix. The root and the length are pinned by the caller.
//!
//! Roots and index bytes are derived twice. One derivation is `bao-tree`
//! 0.16.1. The other is a BLAKE3 group tree in this crate. They have to match.

use std::io::{Cursor, Read};

use bao_tree::io::outboard::{PostOrderMemOutboard, PreOrderMemOutboard};
use bao_tree::io::sync::{encode_ranges_validated, DecodeResponseIter};
use bao_tree::io::BaoContentItem;
use bao_tree::{BaoTree, BlockSize, ChunkNum, ChunkRanges};
use blake3::hazmat::{
    merge_subtrees_non_root, merge_subtrees_root, ChainingValue, HasherExt, Mode,
};

/// Leaf group size. Sixteen BLAKE3 chunks, bao-tree block log 4.
pub const GROUP: u64 = 16_384;

pub const PROFILE: &str = "bao-g16-v1";

const BLOCK: BlockSize = BlockSize::from_chunk_log(4);

/// Deterministic object bytes. Byte `i` depends only on `i`.
pub fn object_bytes(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| {
            let x = i as u64;
            // Mix in the group index. A period of GROUP would make sibling
            // proofs share a leaf payload.
            let mixed = x.wrapping_mul(0x9E37_79B1).rotate_left((x % 17) as u32)
                ^ (x / GROUP).wrapping_mul(0x85EB_CA77);
            mixed as u8
        })
        .collect()
}

/// Root of the empty object. Verification for `L = 0` is this comparison.
pub fn empty_root() -> [u8; 32] {
    *blake3::hash(b"").as_bytes()
}

/// `64 * (ceil(L / GROUP) - 1)`, and 0 when `L <= GROUP` (including 0).
pub fn index_len(len: u64) -> u64 {
    let groups = groups_of(len);
    64 * groups.saturating_sub(1)
}

fn groups_of(len: u64) -> u64 {
    if len == 0 {
        1
    } else {
        len.div_ceil(GROUP)
    }
}

/// Why a proof request never reaches an origin read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntervalError {
    MisalignedStart,
    MisalignedEnd,
    EmptyOrInverted,
    StartAtOrPastEof,
    NotTheEmptyInterval,
}

/// Clip a group-aligned request at EOF. Does not expand an unaligned request.
pub fn effective_interval(len: u64, start: u64, end: u64) -> Result<(u64, u64), IntervalError> {
    if len == 0 {
        return if start == 0 && end == 0 {
            Ok((0, 0))
        } else {
            Err(IntervalError::NotTheEmptyInterval)
        };
    }
    if !start.is_multiple_of(GROUP) {
        return Err(IntervalError::MisalignedStart);
    }
    if end != len && !end.is_multiple_of(GROUP) {
        return Err(IntervalError::MisalignedEnd);
    }
    if start >= len {
        return Err(IntervalError::StartAtOrPastEof);
    }
    let end = end.min(len);
    if start >= end {
        return Err(IntervalError::EmptyOrInverted);
    }
    Ok((start, end))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Derived {
    pub root: [u8; 32],
    /// Raw postorder pairs. Empty when the object fits in one group.
    pub index: Vec<u8>,
}

/// Independent postorder index and root, checked against bao-tree.
pub fn derive(bytes: &[u8]) -> Derived {
    let own = independent_outboard(bytes);
    let bao = PostOrderMemOutboard::create(bytes, BLOCK);
    let bao_root = *bao.root.as_bytes();
    assert_eq!(
        own.root,
        bao_root,
        "independent root diverged from bao-tree at {} bytes",
        bytes.len()
    );
    assert_eq!(
        own.index,
        bao.data,
        "independent postorder index diverged at {} bytes",
        bytes.len()
    );
    assert_eq!(own.index.len() as u64, index_len(bytes.len() as u64));
    own
}

/// One positive vector. `end` is the requested end, before clipping.
#[derive(Debug, Clone, Copy)]
pub struct Positive {
    pub name: &'static str,
    pub len: usize,
    pub start: u64,
    pub end: u64,
    pub index_bytes: u64,
    pub encoded_bytes: u64,
}

/// Lengths and intervals from the acceptance matrix, including the EOF clip.
pub fn positive_vectors() -> &'static [Positive] {
    &[
        Positive {
            name: "empty",
            len: 0,
            start: 0,
            end: 0,
            index_bytes: 0,
            encoded_bytes: 0,
        },
        Positive {
            name: "one",
            len: 1,
            start: 0,
            end: 1,
            index_bytes: 0,
            encoded_bytes: 1,
        },
        Positive {
            name: "almost-group",
            len: 16_383,
            start: 0,
            end: 16_383,
            index_bytes: 0,
            encoded_bytes: 16_383,
        },
        Positive {
            name: "one-group",
            len: 16_384,
            start: 0,
            end: 16_384,
            index_bytes: 0,
            encoded_bytes: 16_384,
        },
        Positive {
            name: "two-groups-left",
            len: 16_385,
            start: 0,
            end: 16_384,
            index_bytes: 64,
            encoded_bytes: 16_448,
        },
        Positive {
            name: "two-groups-tail",
            len: 16_385,
            start: 16_384,
            end: 16_385,
            index_bytes: 64,
            encoded_bytes: 65,
        },
        Positive {
            name: "three-groups-middle",
            len: 32_769,
            start: 16_384,
            end: 32_768,
            index_bytes: 128,
            encoded_bytes: 16_512,
        },
        Positive {
            name: "three-groups-tail",
            len: 32_769,
            start: 32_768,
            end: 32_769,
            index_bytes: 128,
            encoded_bytes: 65,
        },
        Positive {
            name: "four-groups-span",
            len: 49_153,
            start: 16_384,
            end: 49_152,
            index_bytes: 192,
            encoded_bytes: 32_960,
        },
        Positive {
            name: "four-groups-tail",
            len: 49_153,
            start: 49_152,
            end: 49_153,
            index_bytes: 192,
            encoded_bytes: 129,
        },
        Positive {
            name: "uneven-middle",
            len: 100_000,
            start: 16_384,
            end: 49_152,
            index_bytes: 384,
            encoded_bytes: 33_024,
        },
        Positive {
            name: "uneven-tail",
            len: 100_000,
            start: 98_304,
            end: 100_000,
            index_bytes: 384,
            encoded_bytes: 1_824,
        },
        Positive {
            name: "uneven-all",
            len: 100_000,
            start: 0,
            end: 100_000,
            index_bytes: 384,
            encoded_bytes: 100_384,
        },
        Positive {
            name: "clip-past-eof",
            len: 1,
            start: 0,
            end: 16_384,
            index_bytes: 0,
            encoded_bytes: 1,
        },
        Positive {
            name: "clip-tail-span",
            len: 100_000,
            start: 98_304,
            end: 114_688,
            index_bytes: 384,
            encoded_bytes: 1_824,
        },
    ]
}

/// Interior interval whose path is shared by a wrong length. Decoding can succeed.
pub const INTERIOR_WRONG_LENGTH: usize = 49_252;
pub const INTERIOR_START: u64 = 16_384;
pub const INTERIOR_END: u64 = 32_768;
/// A claimed length that keeps the same path to `[16384, 32768)`.
pub const INTERIOR_CLAIMED_LENGTH: u64 = 40_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proof {
    pub root: [u8; 32],
    pub len: u64,
    pub start: u64,
    pub end: u64,
    pub body: Vec<u8>,
}

/// Encode the unprefixed range body for the effective interval.
pub fn encode_proof(bytes: &[u8], start: u64, end: u64) -> Result<Proof, IntervalError> {
    let len = bytes.len() as u64;
    let (start, end) = effective_interval(len, start, end)?;
    let derived = derive(bytes);
    if start == end {
        return Ok(Proof {
            root: derived.root,
            len,
            start,
            end,
            body: Vec::new(),
        });
    }
    let outboard = PostOrderMemOutboard::create(bytes, BLOCK);
    let ranges = chunk_ranges(start, end);
    let mut body = Vec::new();
    encode_ranges_validated(bytes, &outboard, &ranges, &mut body)
        .expect("validated encode of a complete object");
    let data_len = end - start;
    assert!(body.len() as u64 >= data_len);
    assert_eq!((body.len() as u64 - data_len) % 64, 0);
    let parents = (body.len() as u64 - data_len) / 64;
    assert_eq!(parents, parents_touching(len, start, end));
    Ok(Proof {
        root: derived.root,
        len,
        start,
        end,
        body,
    })
}

/// Decode against a pinned root and length. Returns verified group slices
/// `(offset, bytes)` in order. A group is absent when its check fails.
pub fn decode_proof(
    root: &[u8; 32],
    len: u64,
    start: u64,
    end: u64,
    body: &[u8],
) -> Result<Vec<(u64, Vec<u8>)>, DecodeFailure> {
    let (start, end) = effective_interval(len, start, end).map_err(DecodeFailure::Interval)?;
    decode_tree(root, len, start, end, body)
}

/// Decode `body` as the range `[start, end)` under `claimed_len`.
///
/// The interval is not re-checked against `claimed_len`. Callers use this for
/// the final-group fact: a proof that is valid at the true length fails when
/// the tree is shaped with `L - 1` or `L + 1`.
pub fn decode_under_claimed_length(
    root: &[u8; 32],
    claimed_len: u64,
    start: u64,
    end: u64,
    body: &[u8],
) -> Result<Vec<(u64, Vec<u8>)>, DecodeFailure> {
    if start >= end {
        return Err(DecodeFailure::Interval(IntervalError::EmptyOrInverted));
    }
    decode_tree(root, claimed_len, start, end, body)
}

fn decode_tree(
    root: &[u8; 32],
    len: u64,
    start: u64,
    end: u64,
    body: &[u8],
) -> Result<Vec<(u64, Vec<u8>)>, DecodeFailure> {
    if start == end {
        if root != &empty_root() {
            return Err(DecodeFailure::EmptyRoot);
        }
        if !body.is_empty() {
            return Err(DecodeFailure::Trailing);
        }
        return Ok(Vec::new());
    }
    let tree = BaoTree::new(len, BLOCK);
    let ranges = chunk_ranges(start, end);
    let mut cursor = Cursor::new(body);
    let iter = DecodeResponseIter::new((*root).into(), tree, &mut cursor, ranges.as_ref());
    let mut released = Vec::new();
    for item in iter {
        match item {
            Ok(BaoContentItem::Leaf(leaf)) => {
                released.push((leaf.offset, leaf.data.to_vec()));
            }
            Ok(BaoContentItem::Parent(_)) => {}
            Err(_) => return Err(DecodeFailure::Hash),
        }
    }
    let mut extra = [0u8; 1];
    match cursor.read(&mut extra) {
        Ok(0) => Ok(released),
        Ok(_) => Err(DecodeFailure::Trailing),
        Err(_) => Err(DecodeFailure::Hash),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeFailure {
    Interval(IntervalError),
    EmptyRoot,
    Hash,
    Trailing,
}

/// iroh-blobs prefixes the same body with an 8-byte little-endian length.
pub fn iroh_prefixed(len: u64, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(body);
    out
}

/// Strip that prefix when it matches the pinned length.
pub fn adapt_iroh(pinned_len: u64, prefixed: &[u8]) -> Option<&[u8]> {
    if prefixed.len() < 8 {
        return None;
    }
    let (head, rest) = prefixed.split_at(8);
    let got = u64::from_le_bytes(head.try_into().ok()?);
    if got != pinned_len {
        return None;
    }
    Some(rest)
}

/// Preorder outboard bytes. For three or more groups these differ from postorder.
pub fn preorder_index(bytes: &[u8]) -> Vec<u8> {
    PreOrderMemOutboard::create(bytes, BLOCK).data
}

fn chunk_ranges(start: u64, end: u64) -> ChunkRanges {
    let from = ChunkNum(start / 1024);
    let to = ChunkNum(end.div_ceil(1024));
    ChunkRanges::from(from..to)
}

fn independent_outboard(bytes: &[u8]) -> Derived {
    let len = bytes.len() as u64;
    let groups = groups_of(len) as usize;
    let only = groups == 1;
    let mut leaves = Vec::with_capacity(groups);
    for g in 0..groups {
        let start = g * GROUP as usize;
        let end = (start + GROUP as usize).min(bytes.len());
        let slice = if bytes.is_empty() {
            &[][..]
        } else {
            &bytes[start..end]
        };
        leaves.push(group_cv(slice, g as u64, only));
    }
    let (root, index) = fold_postorder(&leaves, true);
    Derived {
        root: *root.as_bytes(),
        index,
    }
}

fn group_cv(slice: &[u8], group_index: u64, only_group: bool) -> blake3::Hash {
    if only_group {
        return blake3::hash(slice);
    }
    let mut hasher = blake3::Hasher::new();
    hasher.set_input_offset(group_index * GROUP);
    hasher.update(slice);
    blake3::Hash::from(hasher.finalize_non_root())
}

fn merge(left: &blake3::Hash, right: &blake3::Hash, is_root: bool) -> blake3::Hash {
    let left: ChainingValue = *left.as_bytes();
    let right: ChainingValue = *right.as_bytes();
    if is_root {
        merge_subtrees_root(&left, &right, Mode::Hash)
    } else {
        blake3::Hash::from(merge_subtrees_non_root(&left, &right, Mode::Hash))
    }
}

/// Left subtree takes the largest power of two strictly below `n`, or half when `n` is a power of two.
fn fold_postorder(leaves: &[blake3::Hash], is_root: bool) -> (blake3::Hash, Vec<u8>) {
    if leaves.len() == 1 {
        return (leaves[0], Vec::new());
    }
    let left_n = if leaves.len().is_power_of_two() {
        leaves.len() / 2
    } else {
        1usize << (usize::BITS - 1 - (leaves.len() - 1).leading_zeros())
    };
    let (left, mut index) = fold_postorder(&leaves[..left_n], false);
    let (right, right_index) = fold_postorder(&leaves[left_n..], false);
    index.extend_from_slice(&right_index);
    index.extend_from_slice(left.as_bytes());
    index.extend_from_slice(right.as_bytes());
    (merge(&left, &right, is_root), index)
}

/// Internal nodes whose leaf span intersects `[start, end)`.
fn parents_touching(len: u64, start: u64, end: u64) -> u64 {
    fn walk(group_lo: u64, group_hi: u64, byte_len: u64, start: u64, end: u64) -> u64 {
        if group_hi - group_lo <= 1 {
            return 0;
        }
        let left_n = {
            let n = (group_hi - group_lo) as usize;
            if n.is_power_of_two() {
                n / 2
            } else {
                1usize << (usize::BITS - 1 - (n - 1).leading_zeros())
            }
        } as u64;
        let mid = group_lo + left_n;
        let span_lo = group_lo * GROUP;
        let span_hi = (group_hi * GROUP).min(byte_len);
        if span_hi <= start || span_lo >= end {
            return 0;
        }
        1 + walk(group_lo, mid, byte_len, start, end) + walk(mid, group_hi, byte_len, start, end)
    }
    let groups = groups_of(len);
    walk(0, groups, len, start, end)
}
