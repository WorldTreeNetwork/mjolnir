//! Consumer core for profile `bao-g16-v1`.
//!
//! Pins a BLAKE3 root and a byte length, plans checked ranges, decodes a
//! public bao range body into a sink, schedules missing extents, and charges
//! one wire budget across providers. No listener and no proxy runtime.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

#![forbid(unsafe_code)]

mod budget;
mod decode;
mod plan;
mod schedule;

pub use budget::{BudgetError, Reservation, WireBudget};
pub use decode::{decode_range, strip_iroh_prefix, DecodeError, GroupSink, SinkReject};
pub use plan::{
    coalesce_covered, missing_extents, plan_ranges, wire_upper_bound, wire_upper_bounds, Interval,
    PlanError, GROUP, MERGE_GAP,
};
pub const MAX_INTERVAL: u64 = 16 * 1024 * 1024;

pub use schedule::{Assignment, Poll, Provider, Scheduler};

/// Pinned identity of the stored bytes. Provider hints are not part of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pin {
    pub root: [u8; 32],
    pub len: u64,
}

/// BLAKE3 of the empty string. The only check for a zero-length object.
pub fn empty_root() -> [u8; 32] {
    *blake3::hash(b"").as_bytes()
}
