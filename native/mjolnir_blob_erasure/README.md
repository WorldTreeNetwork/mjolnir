# mjolnir-blob-erasure

AGPL-3.0-or-later isolated prototype for ADR 0023 step 7 (`mjolnir-weew.17`).

It compares full replication with k-of-n Reed-Solomon over opaque ciphertext.
The code is `reed-solomon-erasure` 6.0 (GF(2^8)). Owner signatures use
`identikey-auth` 0.1 classical Ed25519 over a versioned canonical dCBOR
manifest. Shard roots and the original ciphertext root are bao-tree
`bao-g16-v1`. Rebuilt ranges are checked with the retained original outboard.

B2 stays canonical. `decision()` is No-Go for retiring that copy. Nothing here
talks to a node, a network, or Backblaze.

```bash
cargo test --manifest-path native/mjolnir_blob_erasure/Cargo.toml
```

See [the decision and measurements](EVIDENCE.md). Tests check the saved evidence by default.
