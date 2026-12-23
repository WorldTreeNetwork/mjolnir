# NOTICE

`mjolnir-blob-transfer`
Copyright 2026 World Tree Network Foundation

Licensed under either of

- the MIT license (`LICENSE-MIT`)
- the Apache License, Version 2.0 (`LICENSE-APACHE`)

at your option.

## Extraction authorization

On 2026-12-23 the rights holder authorized extracting reusable consumer logic
from API Proxy `crates/blob-transfer` (that package shipped with no license
field and no license file) into this library under MIT OR Apache-2.0.

This crate keeps that grant on the record. It does not copy the proxy
runtime, the Iroh endpoint, the blob worker, secret custody, or the
fail-closed authorization profile. The authorization does not cover other
proprietary code and does not change third-party dependency licenses.

## Third-party notices

- `bao-tree` 0.16.1 — MIT OR Apache-2.0, copyright n0
- `blake3` — MIT OR Apache-2.0, copyright the BLAKE3 authors

`self_cell`, pulled in by `bao-tree`, is Apache-2.0 OR GPL-2.0-only and is
taken under Apache-2.0.
