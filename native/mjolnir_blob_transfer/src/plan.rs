//! Checked intervals and range plans.
//!
//! Offsets are `u64`. A plan never allocates storage proportional to the
//! object length, so a window past 1 TiB is the same work as a small one.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

/// Leaf group size. Sixteen BLAKE3 chunks, bao-tree block log 4.
pub const GROUP: u64 = 16_384;

/// Holes at most this wide may be folded into one read when the hole is
/// already inside the authorized cover. Wider holes stay separate.
pub const MERGE_GAP: u64 = 64 * 1024;

/// Half-open byte interval `[start, end)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interval {
    pub start: u64,
    pub end: u64,
}

impl Interval {
    pub fn new(start: u64, end: u64) -> Result<Self, PlanError> {
        if end < start {
            return Err(PlanError::Inverted);
        }
        Ok(Self { start, end })
    }

    pub fn len(self) -> u64 {
        self.end - self.start
    }

    pub fn is_empty(self) -> bool {
        self.start == self.end
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanError {
    Inverted,
    MisalignedStart,
    MisalignedEnd,
    StartAtOrPastEof,
    NotTheEmptyInterval,
    Overflow,
    OutsideCover,
}

/// Clip a group-aligned request at `len`. Does not round an unaligned
/// request outward.
pub fn effective_interval(len: u64, start: u64, end: u64) -> Result<Interval, PlanError> {
    if len == 0 {
        return if start == 0 && end == 0 {
            Ok(Interval { start: 0, end: 0 })
        } else {
            Err(PlanError::NotTheEmptyInterval)
        };
    }
    if !start.is_multiple_of(GROUP) {
        return Err(PlanError::MisalignedStart);
    }
    if end != len && !end.is_multiple_of(GROUP) {
        return Err(PlanError::MisalignedEnd);
    }
    if start >= len {
        return Err(PlanError::StartAtOrPastEof);
    }
    let end = end.min(len);
    if start >= end {
        return Err(PlanError::Inverted);
    }
    Ok(Interval { start, end })
}

fn groups_of(len: u64) -> Result<u64, PlanError> {
    if len == 0 {
        Ok(1)
    } else {
        len.checked_add(GROUP - 1)
            .ok_or(PlanError::Overflow)?
            .checked_div(GROUP)
            .ok_or(PlanError::Overflow)
    }
}

fn height(groups: u64) -> u64 {
    if groups <= 1 {
        0
    } else {
        u64::from(64 - (groups - 1).leading_zeros())
    }
}

/// Inclusive group indexes touched by `[start, end)`, with `end > start`.
fn groups_touched(start: u64, end: u64) -> Result<u64, PlanError> {
    let first = start / GROUP;
    let last = end.checked_sub(1).ok_or(PlanError::Overflow)? / GROUP;
    last.checked_sub(first)
        .ok_or(PlanError::Overflow)?
        .checked_add(1)
        .ok_or(PlanError::Overflow)
}

/// Bytes a proof body can occupy: the interval plus at most
/// `(g - 1) + 2 * H` parent pairs of 64 bytes. Exact parent counts are never
/// larger. The caller reserves this before reading.
pub fn wire_upper_bound(len: u64, start: u64, end: u64) -> Result<u64, PlanError> {
    let interval = effective_interval(len, start, end)?;
    if interval.is_empty() {
        return Ok(0);
    }
    let g = groups_touched(interval.start, interval.end)?;
    let parents = g
        .checked_sub(1)
        .ok_or(PlanError::Overflow)?
        .checked_add(
            height(groups_of(len)?)
                .checked_mul(2)
                .ok_or(PlanError::Overflow)?,
        )
        .ok_or(PlanError::Overflow)?;
    let proof = parents.checked_mul(64).ok_or(PlanError::Overflow)?;
    interval.len().checked_add(proof).ok_or(PlanError::Overflow)
}

/// Sum of [`wire_upper_bound`] over intervals. One reservation for a window.
pub fn wire_upper_bounds(len: u64, intervals: &[Interval]) -> Result<u64, PlanError> {
    let mut total = 0u64;
    for interval in intervals {
        let bound = wire_upper_bound(len, interval.start, interval.end)?;
        total = total.checked_add(bound).ok_or(PlanError::Overflow)?;
    }
    Ok(total)
}

fn normalize(spans: &[Interval]) -> Result<Vec<Interval>, PlanError> {
    let mut ordered: Vec<Interval> = Vec::with_capacity(spans.len());
    for span in spans {
        if span.end < span.start {
            return Err(PlanError::Inverted);
        }
        if span.is_empty() {
            continue;
        }
        ordered.push(*span);
    }
    ordered.sort_by(|a, b| a.start.cmp(&b.start).then(a.end.cmp(&b.end)));
    let mut out: Vec<Interval> = Vec::new();
    for span in ordered {
        if let Some(prev) = out.last_mut() {
            if span.start <= prev.end {
                prev.end = prev.end.max(span.end);
                continue;
            }
        }
        out.push(span);
    }
    Ok(out)
}

/// Bytes in `wanted` that are not covered by `have`. Both sets are
/// normalized. The result does not invent bytes outside `wanted`.
pub fn missing_extents(wanted: &[Interval], have: &[Interval]) -> Result<Vec<Interval>, PlanError> {
    let wanted = normalize(wanted)?;
    let have = normalize(have)?;
    let mut missing = Vec::new();
    let mut have_i = 0;
    for want in wanted {
        let mut cursor = want.start;
        while have_i < have.len() && have[have_i].end <= cursor {
            have_i += 1;
        }
        let mut look = have_i;
        while look < have.len() && have[look].start < want.end {
            let have = have[look];
            if have.start > cursor {
                let cut = have.start.min(want.end);
                if cursor < cut {
                    missing.push(Interval {
                        start: cursor,
                        end: cut,
                    });
                }
            }
            cursor = cursor.max(have.end);
            if cursor >= want.end {
                break;
            }
            look += 1;
        }
        if cursor < want.end {
            missing.push(Interval {
                start: cursor,
                end: want.end,
            });
        }
    }
    Ok(missing)
}

/// Fold spans whose hole is at most `max_gap` and lies entirely inside
/// `cover`. A hole outside `cover` stays a split, so a grant is never
/// rounded outward.
pub fn coalesce_covered(
    spans: &[Interval],
    cover: &[Interval],
    max_gap: u64,
) -> Result<Vec<Interval>, PlanError> {
    let spans = normalize(spans)?;
    let cover = normalize(cover)?;
    if spans.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    let mut current = spans[0];
    if !covered(&cover, current) {
        return Err(PlanError::OutsideCover);
    }
    for next in spans.iter().skip(1) {
        if !covered(&cover, *next) {
            return Err(PlanError::OutsideCover);
        }
        let gap = next.start - current.end;
        let hole = Interval {
            start: current.end,
            end: next.start,
        };
        if gap <= max_gap && (hole.is_empty() || covered(&cover, hole)) {
            current.end = next.end;
        } else {
            out.push(current);
            current = *next;
        }
    }
    out.push(current);
    Ok(out)
}

fn covered(cover: &[Interval], span: Interval) -> bool {
    if span.is_empty() {
        return true;
    }
    let mut cursor = span.start;
    for piece in cover {
        if piece.end <= cursor {
            continue;
        }
        if piece.start > cursor {
            return false;
        }
        cursor = piece.end;
        if cursor >= span.end {
            return true;
        }
    }
    cursor >= span.end
}

/// Validate `wanted` against the pinned length and subtract `verified`.
///
/// The result is only bytes that are both authorized and absent. It does not
/// fill holes: a verified extent between two gaps stays unread. To fold a
/// hole of at most [`MERGE_GAP`] into one origin read, call
/// [`coalesce_covered`] with the grant as `cover`.
pub fn plan_ranges(
    len: u64,
    wanted: &[Interval],
    verified: &[Interval],
) -> Result<Vec<Interval>, PlanError> {
    let mut authorized = Vec::with_capacity(wanted.len());
    for interval in wanted {
        authorized.push(effective_interval(len, interval.start, interval.end)?);
    }
    let authorized = normalize(&authorized)?;
    let missing = missing_extents(&authorized, verified)?;
    coalesce_covered(&missing, &authorized, 0)
}
