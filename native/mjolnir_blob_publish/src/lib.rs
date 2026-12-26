//! Plan and upload one Edgebox publication.
//!
//! Signing uses [`mjolnir_blob_publication`]. Uploads use the managed ingest
//! routes in `mjolnir_blob_managed`. Head movement follows the Edgebox publish
//! rule: a release is immutable, and `latest` moves only when its build number
//! is strictly older.
//!
//! The default is an offline plan. Bytes leave the machine only after
//! `--execute`, and only to the origins named on that command.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

#![forbid(unsafe_code)]

mod artifacts;
pub mod authority;
mod decide;
mod http;
mod key;
mod run;
mod signer;

pub use artifacts::{ArtifactBytes, Digests, RoleKind, THREE};
pub use decide::{decide_head, HeadMove, ALERT_WINDOW, HEAD_LIFETIME, RETAIN};
pub use http::{Endpoint, Origin};
pub use key::load_seed;
pub use run::{execute, plan, Command, Inputs, Outcome, Plan, RunError};
pub use signer::{IdentityArgs, SignerError, SignerSource};

pub const DEFAULT_NAME: &str = "edgebox-image";
pub const DEFAULT_WIRE_BUDGET: u64 = 2 * 1024 * 1024 * 1024;
pub const DEFAULT_MAX_ARTIFACT: u64 = 1024 * 1024 * 1024;
