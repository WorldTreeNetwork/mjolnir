//! Select the actual raw response before authorizing its byte coverage.
//! Use only after the caller has permission to see object metadata.
use axum::http::{
    header::{IF_RANGE, RANGE},
    HeaderMap,
};
use std::ops::Range;

#[derive(Debug, Eq, PartialEq)]
pub enum Selection {
    Full,
    Partial(Range<u64>),
    Unsatisfiable,
}

impl Selection {
    /// Fail closed if a validator mismatch or unsupported range would cause
    /// a full response outside the grant. Never round an interval outward.
    pub fn within(&self, length: u64, grant: Range<u64>) -> bool {
        match self {
            Self::Full => grant.start == 0 && grant.end == length,
            Self::Partial(r) => grant.start <= r.start && r.end <= grant.end && r.end <= length,
            Self::Unsatisfiable => false,
        }
    }
}

fn decimal(value: &str) -> Option<u64> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(value.bytes().fold(0u64, |n, b| {
        n.saturating_mul(10).saturating_add((b - b'0') as u64)
    }))
}

/// Only a strong ETag matches. Dates cannot validate an immutable object
/// served without Last-Modified. HEAD ignores Range.
pub fn select(headers: &HeaderMap, length: u64, etag: &str, head: bool) -> Selection {
    use Selection::*;
    if head
        || headers.get_all(IF_RANGE).iter().count() > 1
        || headers
            .get(IF_RANGE)
            .is_some_and(|v| v.as_bytes() != etag.as_bytes() || !etag.starts_with('"'))
    {
        return Full;
    }
    let mut ranges = headers.get_all(RANGE).iter();
    let Some(header) = ranges.next() else {
        return Full;
    };
    if ranges.next().is_some() {
        return Full;
    }
    let Some((unit, spec)) = header.to_str().ok().and_then(|s| s.trim().split_once('=')) else {
        return Full;
    };
    if !unit.eq_ignore_ascii_case("bytes") || spec.contains(',') {
        return Full;
    }
    let Some((first, last)) = spec.split_once('-') else {
        return Full;
    };
    if first.is_empty() {
        return match decimal(last) {
            None => Full,
            Some(0) => Unsatisfiable,
            Some(_) if length == 0 => Full,
            Some(n) => Partial(length.saturating_sub(n)..length),
        };
    }
    let Some(start) = decimal(first) else {
        return Full;
    };
    let end = if last.is_empty() {
        length
    } else {
        let Some(last) = decimal(last) else {
            return Full;
        };
        if last < start {
            return Full;
        }
        length.min(last.saturating_add(1))
    };
    if start >= length {
        Unsatisfiable
    } else {
        Partial(start..end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Selection::*;
    #[test]
    fn raw_ranges() {
        for (range, expected) in [
            ("bytes=0-0", Partial(0..1)),
            ("bytes=5-", Partial(5..10)),
            ("bytes=-4", Partial(6..10)),
            ("bytes=3-18446744073709551616", Partial(3..10)),
            ("bytes=10-", Unsatisfiable),
            ("bytes=-0", Unsatisfiable),
            ("bytes=2-1", Full),
            ("items=1-3", Full),
            ("bytes=0-1,3-4", Full),
        ] {
            let mut h = HeaderMap::new();
            h.insert(RANGE, range.parse().unwrap());
            assert_eq!(select(&h, 10, "\"a\"", false), expected);
            assert_eq!(select(&h, 10, "\"a\"", true), Full);
        }
    }
    #[test]
    fn restricted_grant_rejects_full_fallback() {
        let mut h = HeaderMap::new();
        h.insert(RANGE, "bytes=2-4".parse().unwrap());
        h.insert(IF_RANGE, "\"a\"".parse().unwrap());
        assert!(select(&h, 10, "\"a\"", false).within(10, 2..5));
        assert!(!select(&h, 10, "\"b\"", false).within(10, 2..5));
        assert_eq!(select(&h, 0, "\"a\"", false), Unsatisfiable);
        h.insert(RANGE, "bytes=-1".parse().unwrap());
        assert_eq!(select(&h, 0, "\"a\"", false), Full);
        h.append(RANGE, "bytes=7-9".parse().unwrap());
        assert!(!select(&h, 10, "\"a\"", false).within(10, 2..5));
    }
}
