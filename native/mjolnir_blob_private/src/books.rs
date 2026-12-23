// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! The one ledger connection, and refusals that are safe to log.

use std::{fmt, sync::Mutex};

use mjolnir_blob_auth::Denial;
use mjolnir_blob_ledger::{Error, Ledger};

/// SQLite calls block, so use this only from a blocking thread.
pub(crate) struct Books(Mutex<Ledger>);

impl Books {
    pub(crate) fn new(ledger: Ledger) -> Self {
        Self(Mutex::new(ledger))
    }

    pub(crate) fn with<T>(
        &self,
        run: impl FnOnce(&mut Ledger) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut ledger = self
            .0
            .lock()
            .map_err(|_| Error::Unavailable("ledger lock".into()))?;
        run(&mut ledger)
    }
}

/// Decision category for audit. The client sees a missing object.
#[derive(Debug)]
pub(crate) enum Refusal {
    Denied(Denial),
    Ledger(Error),
    Busy,
    Internal,
}

impl From<Denial> for Refusal {
    fn from(denial: Denial) -> Self {
        Self::Denied(denial)
    }
}

impl From<Error> for Refusal {
    fn from(error: Error) -> Self {
        Self::Ledger(error)
    }
}

/// Never prints a ledger error directly: those can name the grant.
impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Denied(denial) => denial.fmt(f),
            Self::Ledger(error) => f.write_str(category(error)),
            Self::Busy => f.write_str("no response slot"),
            Self::Internal => f.write_str("internal state unavailable"),
        }
    }
}

pub(crate) fn category(error: &Error) -> &'static str {
    match error {
        Error::Revoked { .. } => "grant or ancestor revoked",
        Error::EpochMissing | Error::EpochMismatch { .. } => "policy epoch changed",
        Error::Expired { .. } | Error::LeaseExpired => "grant or lease expired",
        Error::CeilingExceeded { .. } => "budget exceeded",
        Error::GrantMissing | Error::ParentMissing => "grant not registered",
        Error::ParentMismatch => "grant lineage refused",
        Error::Unavailable(_) => "ledger unavailable",
        _ => "ledger refused",
    }
}
