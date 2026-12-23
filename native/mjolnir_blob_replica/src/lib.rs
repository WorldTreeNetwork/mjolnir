// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! Pinned replicas of opaque blobs across SSD directories.
//!
//! [`PolicyStore`] says what is pinned, who may take part and in which failure
//! domain. A [`Node`] is one directory with its own quota and receipts. A
//! [`Fleet`] fills and repairs nodes from approved members through
//! `mjolnir-blob-transfer`, so every stored byte was checked against the pin.
//!
//! This is a local qualification. It opens no socket and holds no keys, and
//! its nodes are directories on the machine that runs it. See `README.md`.

#![forbid(unsafe_code)]

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
compile_error!("mjolnir-blob-replica needs Linux or macOS file semantics");

mod db;
mod error;
mod fleet;
mod node;
mod policy;
mod proof;
mod step;

pub use error::Error;
pub use fleet::{
    BadSource, Coverage, Evidence, Failure, Fleet, FleetLimits, Outcome, Source, SourceError,
};
pub use mjolnir_blob_transfer::{Interval, Pin, GROUP, MAX_INTERVAL};
pub use node::{footprint, Node, NodeConfig, Receipt, ScrubReport, State, Usage, LEASE_SECS};
pub use policy::{
    Authority, AuthorityError, AuthorityId, Kind, Member, MemberId, ObjectRule, PolicyLimits,
    PolicyStore, Tombstone, MAX_COPIES, MAX_MEMBERS,
};

#[cfg(test)]
mod crash_tests;

#[cfg(feature = "http")]
mod http;
#[cfg(feature = "http")]
pub use http::GatewaySource;
