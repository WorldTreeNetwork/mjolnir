// SPDX-License-Identifier: AGPL-3.0-or-later

use std::io;

use mjolnir_blob_sink::SinkError;
use mjolnir_blob_transfer::{BudgetError, Interval, PlanError};

use crate::policy::AuthorityError;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}: {1}")]
    Io(&'static str, #[source] io::Error),
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("sparse sink: {0}")]
    Sink(#[from] SinkError),
    #[error("authority: {0}")]
    Authority(#[from] AuthorityError),
    #[error("database is not initialized")]
    Uninitialized,
    #[error("unsupported schema version {0}")]
    UnsupportedSchema(i32),
    #[error("invalid configuration: {0}")]
    Invalid(&'static str),
    #[error("directory belongs to another node")]
    WrongNode,
    #[error("node follows another authority")]
    WrongAuthority,
    /// The authority is older than what this node already obeyed.
    #[error("authority epoch {offered} is behind {seen}")]
    RolledBack { seen: u64, offered: u64 },
    #[error("member is not approved")]
    NotApproved,
    #[error("member is revoked")]
    Revoked,
    /// No live lease. The node keeps its bytes and serves none of them.
    #[error("node has no current lease")]
    Stale,
    /// Policy moved during an operation. Finished windows are kept.
    #[error("policy epoch changed")]
    PolicyChanged,
    #[error("object is not pinned")]
    NotPinned,
    #[error("object was deleted")]
    Deleted,
    #[error("object is pinned with another length")]
    LengthConflict,
    #[error("quota needs {needed} bytes and has {available}")]
    Quota { needed: u64, available: u64 },
    #[error("filesystem needs {needed} bytes and may use {available}")]
    DiskPressure { needed: u64, available: u64 },
    #[error("object exceeds the size limit")]
    TooLarge,
    #[error("too many pinned objects or members")]
    TooMany,
    #[error("fewer approved failure domains than copies")]
    TooFewDomains,
    #[error("no complete verified copy here")]
    NotHeld,
    #[error("stored bytes or proof index do not match the pin")]
    Damaged,
    #[error("refusing an object path that is not a private regular file")]
    UnsafeFile,
    #[error("no approved member supplied {0:?}")]
    Unavailable(Interval),
    #[error("wire budget: {0:?}")]
    Budget(BudgetError),
    #[error("invalid interval: {0:?}")]
    Plan(PlanError),
}

impl From<PlanError> for Error {
    fn from(value: PlanError) -> Self {
        Self::Plan(value)
    }
}

pub(crate) fn at(what: &'static str) -> impl Fn(io::Error) -> Error {
    move |e| Error::Io(what, e)
}
