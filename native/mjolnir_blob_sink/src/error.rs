//! SPDX-License-Identifier: MIT OR Apache-2.0

use std::fmt;
use std::io;

use mjolnir_blob_transfer::{DecodeError, Interval, PlanError};

#[derive(Debug)]
pub enum SinkError {
    /// The destination has no plain final file name.
    InvalidDestination,
    /// Something, possibly a dangling symlink, already has the destination
    /// name. It was not touched.
    DestinationExists,
    /// Another sink holds this download.
    Busy,
    /// A working file is a symlink, not a regular file, hard-linked, owned by
    /// someone else, or writable by others. It was not touched.
    UnsafeFile(String),
    /// The pinned length cannot be stored at 64-bit signed file offsets.
    TooLarge,
    /// An option is zero, above its cap, or an unsafe mode.
    InvalidOptions,
    /// The interval is invalid for the pinned length.
    Plan(PlanError),
    /// The window exceeds `Options::max_window`.
    WindowTooLarge,
    /// The window overlaps one that is still active.
    WindowOverlap,
    /// `Options::max_windows` are already active.
    TooManyWindows,
    /// Publish or discard was called while a window was active.
    WindowsActive,
    /// The window buffer could not be allocated.
    OutOfMemory,
    /// Decode failed. The window was dropped.
    Decode(DecodeError),
    /// Decode was reported good, but the groups do not cover the window.
    Coverage { expected: u64, reached: u64 },
    /// This part of the object is not verified yet.
    Incomplete(Interval),
    /// Local bytes changed under the sink. That many groups were dropped
    /// and are missing again.
    Mutated { discarded: u64 },
    /// Every record matched its bytes but the file does not hash to the root.
    /// All progress was dropped, because nothing says which record is wrong.
    RootMismatch,
    /// The working file's name now refers to a different file.
    PartReplaced,
    /// The object was already published or discarded.
    Closed,
    /// The destination is in place and verified, but the directory sync
    /// failed, so a power loss may undo the rename.
    PublishedNotDurable(io::Error),
    /// A file operation failed. The window it belonged to is not confirmed.
    Io(&'static str, io::Error),
}

impl From<PlanError> for SinkError {
    fn from(value: PlanError) -> Self {
        Self::Plan(value)
    }
}

impl fmt::Display for SinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDestination => f.write_str("destination is not a plain file name"),
            Self::DestinationExists => f.write_str("destination already exists"),
            Self::Busy => f.write_str("another process is downloading this object here"),
            Self::UnsafeFile(name) => write!(f, "refusing unsafe working file {name}"),
            Self::TooLarge => f.write_str("object length exceeds file offsets"),
            Self::InvalidOptions => f.write_str("invalid sink options"),
            Self::Plan(e) => write!(f, "invalid interval: {e:?}"),
            Self::WindowTooLarge => f.write_str("window exceeds the configured maximum"),
            Self::WindowOverlap => f.write_str("window overlaps an active window"),
            Self::TooManyWindows => f.write_str("too many active windows"),
            Self::WindowsActive => f.write_str("windows are still active"),
            Self::OutOfMemory => f.write_str("window buffer allocation failed"),
            Self::Decode(e) => write!(f, "range did not verify: {e:?}"),
            Self::Coverage { expected, reached } => {
                write!(f, "window reached byte {reached}, expected {expected}")
            }
            Self::Incomplete(gap) => write!(f, "bytes {}..{} are missing", gap.start, gap.end),
            Self::Mutated { discarded } => {
                write!(f, "local bytes changed; {discarded} groups dropped")
            }
            Self::RootMismatch => f.write_str("file does not match the pinned root"),
            Self::PartReplaced => f.write_str("working file was replaced"),
            Self::Closed => f.write_str("sink is closed"),
            Self::PublishedNotDurable(e) => write!(f, "published, but directory sync failed: {e}"),
            Self::Io(what, e) => write!(f, "{what}: {e}"),
        }
    }
}

impl std::error::Error for SinkError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::PublishedNotDurable(e) | Self::Io(_, e) => Some(e),
            _ => None,
        }
    }
}
