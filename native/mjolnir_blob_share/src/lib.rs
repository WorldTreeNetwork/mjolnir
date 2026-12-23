// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! Qualification-only host API for possession-based HTTP shares.

#[cfg(feature = "qualification")]
mod share;

#[cfg(feature = "qualification")]
pub use share::*;
