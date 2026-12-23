// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! Durable publication state for one managed blob namespace.
//!
//! The ordered commit journal decides what is published. In production that is a
//! [`Sequencer`], one durable file on one host. The catalog database holds a
//! rebuildable copy of it, plus receipts and at most one reservation.
//! See `README.md` for the contract, and `openspec/changes/add-blob-publications`
//! (D8 to D14) for the design.
//!
//! Nothing here opens a socket, reads the system clock or loads a key.

mod catalog;
mod db;
mod error;
pub mod local;
mod marker;
mod rules;
mod sequencer;
mod store;

pub use catalog::{
    Admission, Catalog, Commit, Config, Limits, Outcome, PinnedRelease, ProofReady, Receipt,
    ReceiptEvidence, Reconciled, Reservation, RootReference, Snapshot, Step,
};
pub use error::{Error, Quarantine, ReadError, Refusal, Unready};
pub use marker::{Marker, MAX_MARKER_BYTES};
pub use sequencer::{CurrentFrontier, Frontier, Sequencer, SequencerError, SnapshotManifest};
pub use store::{
    commit_key, commit_prefix, envelope_key, Created, JournalStore, StoreError, WriterEpoch,
};

/// Epoch seconds. The caller supplies it so tests can move time.
///
/// The catalog never lets time run backward: it uses the highest value it has
/// seen in this process or stored on disk.
pub trait Clock: Send + Sync {
    fn now(&self) -> u64;
}

impl<F: Fn() -> u64 + Send + Sync> Clock for F {
    fn now(&self) -> u64 {
        self()
    }
}

/// Compiles and runs the README example.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
