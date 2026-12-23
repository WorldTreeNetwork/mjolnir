//! Durable sparse sink for profile `bao-g16-v1`.
//!
//! A [`SparseSink`] holds one resumable download of one pinned object to one
//! destination. Verified windows go into a sparse file beside the
//! destination. The destination name appears only when the whole file hashes
//! to the pinned root.
//!
//! ```no_run
//! use mjolnir_blob_sink::{Options, SparseSink};
//! use mjolnir_blob_transfer::Pin;
//! # fn body(_: u64, _: u64) -> std::io::Empty { std::io::empty() }
//! # fn run(pin: Pin) -> Result<(), mjolnir_blob_sink::SinkError> {
//! let (sink, _recovered) = SparseSink::open("image.img", pin, Options::default())?;
//! loop {
//!     let page = sink.missing(0, pin.len, 64)?;
//!     if page.extents.is_empty() {
//!         break;
//!     }
//!     for gap in page.extents {
//!         let end = gap.end.min(gap.start + mjolnir_blob_transfer::MAX_INTERVAL);
//!         sink.receive(gap.start, end, body(gap.start, end))?;
//!     }
//! }
//! sink.publish()?;
//! # Ok(())
//! # }
//! ```
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

#![forbid(unsafe_code)]

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
compile_error!("mjolnir-blob-sink needs Linux or macOS file semantics");

mod disk;
mod error;
mod journal;
mod place;
mod sink;
mod window;

pub use error::SinkError;
pub use sink::{verify_file, Missing, Options, Published, Recovery, SparseSink};
pub use window::Window;

#[cfg(test)]
mod tests;
