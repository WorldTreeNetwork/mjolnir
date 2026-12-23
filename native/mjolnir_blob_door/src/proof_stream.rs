//! Stream one `bao-g16-v1` range proof without trusting storage.
//!
//! Every index pair on the path is checked from the pinned root before any
//! object byte is requested, and every group is checked before it is released.
//! Nothing is spawned: origin reads advance only while the caller polls, and
//! dropping the future or the stream cancels them.
use std::{io, ops::Range, sync::Arc, time::Duration};

use blake3::hazmat::{merge_subtrees_non_root, merge_subtrees_root, HasherExt, Mode};
use bytes::{Buf, Bytes, BytesMut};
use futures_util::StreamExt;
use tokio::time::{timeout_at, Instant};

use crate::{proof::GROUP, store::RangeSource, BlobStream, StoreError};

/// Largest effective interval for one proof.
pub const MAX_INTERVAL: u64 = 16 * 1024 * 1024;

const PAIR: u64 = 64;
const MERGE_GAP: u64 = 64 * 1024;
const FIRST_BYTE: Duration = Duration::from_secs(10);
const IDLE: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ProofError {
    /// The interval is not provable for this length, or is above the cap.
    #[error("invalid proof request")]
    Invalid,
    /// The index could not be read, or does not lead to the pinned root.
    #[error("proof unavailable")]
    Unavailable,
    #[error("object length mismatch")]
    LengthMismatch,
    #[error("object not found")]
    NotFound,
    /// Object bytes could not be read, or do not match the index.
    #[error("origin failed")]
    Origin,
    #[error("origin timed out")]
    Timeout,
}

/// Exact body reservation for a validated proof interval. Performs no
/// storage accesses. Authorization must precede any call to prepare.
pub fn encoded_length(len: u64, interval: Range<u64>) -> Result<u64, ProofError> {
    let interval = effective(len, interval)?;
    if len == 0 {
        return Ok(0);
    }
    let nodes = plan(
        len.div_ceil(GROUP),
        interval.start / GROUP..interval.end.div_ceil(GROUP),
    );
    let parents = nodes
        .iter()
        .filter(|step| matches!(step, Step::Parent { .. }))
        .count() as u64;
    Ok(interval.end - interval.start + parents * PAIR)
}

/// Validate the index path and the first group, then return the exact encoded
/// length and the body. `head` checks the index only and returns no body.
///
/// An interval that ends past EOF is clipped. No other rounding takes place.
/// The caller supplies a trusted `len`. An interior proof does not prove it.
pub async fn prepare(
    source: Arc<dyn RangeSource>,
    root: [u8; 32],
    len: u64,
    interval: Range<u64>,
    head: bool,
) -> Result<(u64, BlobStream), ProofError> {
    let interval = effective(len, interval)?;
    if len == 0 {
        // The tree has no data to check, so the comparison is the whole proof.
        return if blake3::hash(b"") == root {
            Ok((0, Box::pin(futures_util::stream::empty())))
        } else {
            Err(ProofError::Invalid)
        };
    }

    let steps = plan(
        len.div_ceil(GROUP),
        interval.start / GROUP..interval.end.div_ceil(GROUP),
    );
    let pairs = load_pairs(&source, root, len, &steps).await?;
    let encoded = interval.end - interval.start + pairs.len() as u64;
    let frames = validate(&steps, &pairs, root)?;
    drop(steps);
    if head {
        return Ok((encoded, Box::pin(futures_util::stream::empty())));
    }

    let mut body = Body {
        data: SpanReader::new(source, root, len, Kind::Blob, interval),
        pairs,
        sent_pairs: 0,
        single: len <= GROUP,
    };
    let mut frames = frames.into_iter();
    let first = match frames.next() {
        Some(frame) => body.release(frame).await?,
        None => return Err(ProofError::Invalid),
    };
    let stream = async_stream::try_stream! {
        yield first;
        for frame in frames {
            yield body.release(frame).await.map_err(|err| match err {
                ProofError::Timeout => io::Error::new(io::ErrorKind::TimedOut, err),
                _ => io::Error::other(err),
            })?;
        }
    };
    Ok((encoded, Box::pin(stream)))
}

fn effective(len: u64, interval: Range<u64>) -> Result<Range<u64>, ProofError> {
    let Range { start, end } = interval;
    if len == 0 && start == 0 && end == 0 {
        return Ok(0..0);
    }
    let clipped = end.min(len);
    if start % GROUP != 0
        || (end % GROUP != 0 && end != len)
        || start >= clipped
        || clipped - start > MAX_INTERVAL
    {
        return Err(ProofError::Invalid);
    }
    Ok(start..clipped)
}

/// One step of the preorder walk over the pruned tree.
#[derive(Debug, Clone, Copy)]
enum Step {
    Parent {
        /// Byte offset of the pair in the postorder index.
        offset: u64,
        left: bool,
        right: bool,
    },
    Leaf {
        group: u64,
    },
}

/// `selected` must be a nonempty range within `0..groups`.
fn plan(groups: u64, selected: Range<u64>) -> Vec<Step> {
    let mut steps = Vec::new();
    // Group span of a subtree, and how many index pairs precede that subtree.
    let mut stack = vec![(0..groups, 0u64)];
    while let Some((span, before)) = stack.pop() {
        let count = span.end - span.start;
        if count == 1 {
            steps.push(Step::Leaf { group: span.start });
            continue;
        }
        // The left side holds the largest power of two below `count`.
        let left_count = count.next_power_of_two() / 2;
        let mid = span.start + left_count;
        let left = selected.start < mid;
        let right = selected.end > mid;
        steps.push(Step::Parent {
            // A subtree of n groups has n - 1 pairs, and its own comes last.
            offset: (before + count - 2) * PAIR,
            left,
            right,
        });
        if right {
            stack.push((mid..span.end, before + left_count - 1));
        }
        if left {
            stack.push((span.start..mid, before));
        }
    }
    steps
}

/// Merge sorted pair offsets into index reads.
fn coalesce(offsets: impl IntoIterator<Item = u64>) -> Vec<Range<u64>> {
    let mut spans: Vec<Range<u64>> = Vec::new();
    for offset in offsets {
        match spans.last_mut() {
            Some(span) if offset - span.end <= MERGE_GAP => span.end = offset + PAIR,
            _ => spans.push(offset..offset + PAIR),
        }
    }
    spans
}

/// Load the pairs in response order. They are not trusted yet.
async fn load_pairs(
    source: &Arc<dyn RangeSource>,
    root: [u8; 32],
    len: u64,
    steps: &[Step],
) -> Result<Vec<u8>, ProofError> {
    // (offset in the index, position in the response)
    let mut wanted: Vec<(u64, usize)> = steps
        .iter()
        .filter_map(|step| match step {
            Step::Parent { offset, .. } => Some(*offset),
            Step::Leaf { .. } => None,
        })
        .enumerate()
        .map(|(position, offset)| (offset, position))
        .collect();
    wanted.sort_unstable();

    let mut pairs = vec![0; wanted.len() * PAIR as usize];
    let mut remaining = wanted.iter().copied().peekable();
    // One span at a time, so merged gaps are never all in memory.
    for span in coalesce(wanted.iter().map(|(offset, _)| *offset)) {
        let size = (span.end - span.start) as usize;
        let mut bytes = BytesMut::with_capacity(size);
        SpanReader::new(source.clone(), root, len, Kind::Index, span.clone())
            .fill(&mut bytes, size)
            .await?;
        while let Some((offset, position)) = remaining.next_if(|(offset, _)| *offset < span.end) {
            let from = (offset - span.start) as usize;
            let to = position * PAIR as usize;
            pairs[to..to + PAIR as usize].copy_from_slice(&bytes[from..from + PAIR as usize]);
        }
    }
    Ok(pairs)
}

/// One selected group and the pairs that precede it in the response.
struct Frame {
    group: u64,
    pairs_end: usize,
    hash: [u8; 32],
}

/// Check every pair from the root down and derive the hash of each group.
fn validate(steps: &[Step], pairs: &[u8], root: [u8; 32]) -> Result<Vec<Frame>, ProofError> {
    let mut frames = Vec::new();
    let mut expected = vec![root];
    let mut at = 0;
    for step in steps {
        let hash = expected.pop().ok_or(ProofError::Unavailable)?;
        match *step {
            Step::Leaf { group } => frames.push(Frame {
                group,
                pairs_end: at,
                hash,
            }),
            Step::Parent { left, right, .. } => {
                let mut l = [0; 32];
                let mut r = [0; 32];
                l.copy_from_slice(&pairs[at..at + 32]);
                r.copy_from_slice(&pairs[at + 32..at + 64]);
                let actual = if at == 0 {
                    *merge_subtrees_root(&l, &r, Mode::Hash).as_bytes()
                } else {
                    merge_subtrees_non_root(&l, &r, Mode::Hash)
                };
                if actual != hash {
                    return Err(ProofError::Unavailable);
                }
                at += PAIR as usize;
                if right {
                    expected.push(r);
                }
                if left {
                    expected.push(l);
                }
            }
        }
    }
    Ok(frames)
}

struct Body {
    data: SpanReader,
    pairs: Vec<u8>,
    sent_pairs: usize,
    single: bool,
}

impl Body {
    /// Read and check one group. A mismatch is final: it is not retried.
    async fn release(&mut self, frame: Frame) -> Result<Bytes, ProofError> {
        let parents = &self.pairs[self.sent_pairs..frame.pairs_end];
        let size = GROUP.min(self.data.range.end - self.data.range.start) as usize;
        let mut out = BytesMut::with_capacity(parents.len() + size);
        out.extend_from_slice(parents);
        let leaf = out.len();
        self.data.fill(&mut out, size).await?;

        let actual = if self.single {
            *blake3::hash(&out[leaf..]).as_bytes()
        } else {
            blake3::Hasher::new()
                .set_input_offset(frame.group * GROUP)
                .update(&out[leaf..])
                .finalize_non_root()
        };
        if actual != frame.hash {
            tracing::warn!(
                hash = %crate::hash_to_base58(&self.data.root),
                group = frame.group,
                "stored group does not match its proof"
            );
            return Err(ProofError::Origin);
        }
        self.sent_pairs = frame.pairs_end;
        Ok(out.freeze())
    }
}

#[derive(Debug, Clone, Copy)]
enum Kind {
    Blob,
    Index,
}

enum Fault {
    LengthMismatch,
    Timeout,
    Missing,
    Backend,
    Failed(String),
}

/// Sequential reader over one origin span. A failed read resumes once, from
/// the first byte the caller has not accepted.
struct SpanReader {
    source: Arc<dyn RangeSource>,
    root: [u8; 32],
    len: u64,
    kind: Kind,
    /// Bytes not yet accepted.
    range: Range<u64>,
    stream: Option<BlobStream>,
    pending: Bytes,
    retried: bool,
}

impl SpanReader {
    fn new(
        source: Arc<dyn RangeSource>,
        root: [u8; 32],
        len: u64,
        kind: Kind,
        range: Range<u64>,
    ) -> Self {
        Self {
            source,
            root,
            len,
            kind,
            range,
            stream: None,
            pending: Bytes::new(),
            retried: false,
        }
    }

    /// Append exactly `size` bytes to `out`. The read that finishes the span
    /// also confirms that the origin body ended there.
    async fn fill(&mut self, out: &mut BytesMut, size: usize) -> Result<(), ProofError> {
        let keep = out.len();
        loop {
            let fault = match self.try_fill(out, size).await {
                Ok(()) => {
                    self.range.start += size as u64;
                    return Ok(());
                }
                Err(fault) => fault,
            };
            out.truncate(keep);
            self.stream = None;
            self.pending = Bytes::new();

            let (detail, transient) = match &fault {
                Fault::Timeout => ("timed out", false),
                Fault::LengthMismatch => ("length mismatch", false),
                Fault::Missing => ("not found", false),
                Fault::Backend => ("origin failure", true),
                Fault::Failed(detail) => (detail.as_str(), true),
            };
            let retry = transient && !self.retried;
            tracing::warn!(
                hash = %crate::hash_to_base58(&self.root),
                kind = ?self.kind,
                range = ?self.range,
                retry,
                error = detail,
                "proof origin read failed"
            );
            if retry {
                self.retried = true;
                continue;
            }
            return Err(match (fault, self.kind) {
                (Fault::Timeout, _) => ProofError::Timeout,
                (Fault::Backend, _) => ProofError::Origin,
                (Fault::LengthMismatch, Kind::Blob) => ProofError::LengthMismatch,
                (Fault::Missing, Kind::Blob) => ProofError::NotFound,
                (_, Kind::Index) => ProofError::Unavailable,
                (_, Kind::Blob) => ProofError::Origin,
            });
        }
    }

    async fn try_fill(&mut self, out: &mut BytesMut, size: usize) -> Result<(), Fault> {
        let mut missing = size;
        while missing > 0 {
            if self.pending.is_empty() {
                self.pending = self
                    .next_chunk()
                    .await?
                    .ok_or_else(|| Fault::Failed("body truncated".into()))?;
            }
            let take = missing.min(self.pending.len());
            out.extend_from_slice(&self.pending[..take]);
            self.pending.advance(take);
            missing -= take;
        }
        let last = size as u64 == self.range.end - self.range.start;
        if last && (!self.pending.is_empty() || self.next_chunk().await?.is_some()) {
            return Err(Fault::Failed("body too long".into()));
        }
        Ok(())
    }

    /// The next nonempty chunk. Opening the read and waiting for its first
    /// byte share one deadline. Time between calls does not count as idle.
    async fn next_chunk(&mut self) -> Result<Option<Bytes>, Fault> {
        let limit = if self.stream.is_none() {
            FIRST_BYTE
        } else {
            IDLE
        };
        timeout_at(Instant::now() + limit, async {
            let stream = match &mut self.stream {
                Some(stream) => stream,
                None => {
                    let range = self.range.clone();
                    let opened = match self.kind {
                        Kind::Blob => self.source.read_blob(&self.root, self.len, range).await,
                        Kind::Index => self.source.read_index(&self.root, self.len, range).await,
                    };
                    self.stream.insert(opened.map_err(|err| match err {
                        StoreError::LengthMismatch => Fault::LengthMismatch,
                        StoreError::NotFound => Fault::Missing,
                        StoreError::Backend(_) => Fault::Backend,
                    })?)
                }
            };
            while let Some(chunk) = stream.next().await {
                let chunk = chunk.map_err(|err| Fault::Failed(err.to_string()))?;
                if !chunk.is_empty() {
                    return Ok(Some(chunk));
                }
            }
            Ok(None)
        })
        .await
        .map_err(|_| Fault::Timeout)?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spans(groups: u64, selected: Range<u64>) -> Vec<Range<u64>> {
        let mut offsets: Vec<u64> = plan(groups, selected)
            .iter()
            .filter_map(|step| match step {
                Step::Parent { offset, .. } => Some(*offset),
                Step::Leaf { .. } => None,
            })
            .collect();
        offsets.sort_unstable();
        coalesce(offsets)
    }

    fn assert_budget(groups: u64, selected: Range<u64>) {
        let spans = spans(groups, selected.clone());
        let height = groups.next_power_of_two().ilog2() as usize;
        let bytes: u64 = spans.iter().map(|span| span.end - span.start).sum();
        let case = format!("{selected:?} of {groups} groups");
        assert!(
            spans.len() <= height.saturating_sub(10).max(1),
            "{} reads, {case}",
            spans.len()
        );
        assert!(bytes <= 256 * 1024, "{bytes} bytes, {case}");
        assert!(spans.iter().all(|span| span.end <= (groups - 1) * PAIR));
        assert!(spans.windows(2).all(|w| w[1].start - w[0].end > MERGE_GAP));
    }

    #[test]
    fn index_reads_stay_in_budget_up_to_the_largest_u64_length() {
        let window = MAX_INTERVAL / GROUP;
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for shift in 1..=50 {
            for groups in [(1u64 << shift) - 1, 1 << shift, (1 << shift) + 1] {
                // u64::MAX bytes is exactly 2^50 groups.
                if !(2..=1 << 50).contains(&groups) {
                    continue;
                }
                for size in [1, 2, window - 1, window] {
                    let size = size.min(groups);
                    let last = groups - size;
                    let mid = groups.next_power_of_two() / 2;
                    let mut starts = vec![0, 1, last / 2, last.saturating_sub(1), last];
                    starts.extend([mid.saturating_sub(size), mid - (size / 2).min(mid), mid]);
                    starts.extend((0..60).map(|_| random() % (last + 1)));
                    for start in starts {
                        let start = start.min(last);
                        assert_budget(groups, start..start + size);
                    }
                }
            }
        }
    }

    #[test]
    fn gaps_merge_only_up_to_the_limit() {
        assert_eq!(
            coalesce([0, PAIR + MERGE_GAP]),
            std::iter::once(0..2 * PAIR + MERGE_GAP).collect::<Vec<_>>()
        );
        assert_eq!(coalesce([0, 2 * PAIR + MERGE_GAP]).len(), 2);
        assert!(coalesce([]).is_empty());
    }

    #[test]
    fn intervals_use_checked_bounds() {
        let max = u64::MAX;
        let tail = max - max % GROUP;
        assert_eq!(effective(max, tail..max), Ok(tail..max));
        assert_eq!(effective(max, 0..max), Err(ProofError::Invalid));
        assert_eq!(effective(max, 0..MAX_INTERVAL), Ok(0..MAX_INTERVAL));
        assert_eq!(
            effective(max, 0..MAX_INTERVAL + GROUP),
            Err(ProofError::Invalid)
        );
    }
}
