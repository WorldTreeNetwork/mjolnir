# mjolnir-blob-transfer

Standalone consumer core for profile `bao-g16-v1`. A caller pins a BLAKE3
root and a length, then this library:

- checks half-open intervals and plans ranges with checked 64-bit arithmetic
- decodes a bao-tree range body against that pin, incrementally, under a wire bound
- writes each verified 16 KiB group to a sink
- schedules only missing extents across providers
- charges one cumulative wire budget, including reservations held by other providers

The proof body is the public bao-tree range encoding. Nothing precedes the
first parent pair. An 8-byte little-endian length, as iroh-blobs adds, is
stripped only by `strip_iroh_prefix` when it equals the pinned length.

This crate has its own workspace and license (MIT OR Apache-2.0). It does
not open a socket, bind a listener, or depend on Blob Door or the API Proxy
runtime. See `NOTICE.md` for the 2026-12-23 extraction authorization.

```sh
cargo test --locked --manifest-path native/mjolnir_blob_transfer/Cargo.toml
```

Sink writes are provisional until `decode_range` returns `Ok`. On `Err` the
caller discards them and does not record the extent.
