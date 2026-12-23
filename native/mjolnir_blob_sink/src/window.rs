//! One provisional window.
//!
//! Groups stay in memory until decode is known to have succeeded, so rollback
//! is dropping a buffer and unproven bytes never reach the disk.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

use std::sync::Arc;

use mjolnir_blob_transfer::{DecodeError, GroupSink, Interval, SinkReject, GROUP};

use crate::journal::Record;
use crate::sink::Shared;
use crate::SinkError;

/// Pass this to `decode_range`, then give the result to [`Window::finish`].
/// Dropping it without that call discards the window.
#[must_use = "a window records nothing until finish is called"]
pub struct Window {
    shared: Arc<Shared>,
    interval: Interval,
    bytes: Vec<u8>,
    records: Vec<Record>,
    refused: bool,
}

impl Window {
    /// `interval` is registered as active by the caller. The guard is built
    /// first so that a failed allocation releases it.
    pub(crate) fn new(shared: Arc<Shared>, interval: Interval) -> Result<Self, SinkError> {
        let mut window = Self {
            shared,
            interval,
            bytes: Vec::new(),
            records: Vec::new(),
            refused: false,
        };
        let len = usize::try_from(interval.len()).map_err(|_| SinkError::OutOfMemory)?;
        let groups = len.div_ceil(GROUP as usize);
        window
            .bytes
            .try_reserve_exact(len)
            .and_then(|()| window.records.try_reserve_exact(groups))
            .map_err(|_| SinkError::OutOfMemory)?;
        Ok(window)
    }

    /// The interval clipped at the end of the object.
    pub fn interval(&self) -> Interval {
        self.interval
    }

    fn reached(&self) -> u64 {
        self.interval.start + self.bytes.len() as u64
    }

    /// Commit or discard, depending on what `decode_range` returned.
    ///
    /// `Ok` means the bytes and then their records reached stable storage. On
    /// any error, ask [`SparseSink::missing`](crate::SparseSink::missing) what
    /// still has to be fetched.
    pub fn finish(self, decoded: Result<(), DecodeError>) -> Result<Interval, SinkError> {
        decoded.map_err(SinkError::Decode)?;
        if self.refused || self.reached() != self.interval.end {
            return Err(SinkError::Coverage {
                expected: self.interval.end,
                reached: self.reached(),
            });
        }
        self.shared
            .commit(self.interval, &self.bytes, &self.records)?;
        Ok(self.interval)
    }
}

impl GroupSink for Window {
    /// Groups must arrive in order without gaps, as `decode_range` sends them.
    fn write_group(&mut self, offset: u64, group: &[u8]) -> Result<(), SinkReject> {
        let want = GROUP.min(self.interval.end - self.reached());
        if self.refused || want == 0 || offset != self.reached() || group.len() as u64 != want {
            self.refused = true;
            return Err(SinkReject);
        }
        let record = self.shared.bind.record(offset / GROUP, group);
        self.records.push(record);
        self.bytes.extend_from_slice(group);
        Ok(())
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.shared.release(self.interval);
    }
}
