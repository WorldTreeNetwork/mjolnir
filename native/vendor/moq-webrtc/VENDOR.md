# Vendored moq-webrtc

Base: `https://github.com/moq-dev/moq` `rs/moq-webrtc` at `4a6f522483168ace392718d68b58a402533c897d` (crate 0.3.12).

Outbound licence: `MIT OR Apache-2.0`, matching upstream. Authorised by Duke Jones for World Tree Network Foundation on 2026-11-25 ("license matches upstream") on bead `mjolnir-rurh.12`.

Tracking bead: `mjolnir-rurh.17` (child of `mjolnir-rurh`). Ingest tests run again at each pin move. Only Duke or his named submitter pushes or opens the upstream PR.

Drop condition: delete this directory, the harness `[patch]` line, and the `NOTICE` section when the moq pin contains this ingest behaviour (period, loss, eligible join) and the same ingest tests pass at that pin. Viewer-driven refresh is not part of the drop.

## Packaging differences

| Change | Why |
|---|---|
| `workspace = true` dependencies rewritten to the pin's versions, features, and `git` rev `4a6f52248` | The crate is no longer inside the moq workspace, and the other moq crates must stay the consumer's git copies |
| `workspace-hack` dev-dependency removed | It is a path into the moq tree |
| `[lints] workspace = true` removed | No workspace lints to inherit |
| `rust-version = "1.91"` set directly | It was `rust-version.workspace` |
| Empty `[workspace]` added | `cargo test` here does not climb into `native/` |
| `LICENSE-MIT` and `LICENSE-APACHE` copied from the moq root | The crate directory has none |
| `Cargo.lock` committed from the K1b resolution | Later builds use `--locked` |
| Feature `kf-selftest` (off by default) and `src/bin/kf-selftest.rs` | Harness logs only. Production builds do not enable it. The gate behaviour is unchanged |

`src/`, `CHANGELOG.md`, `MIGRATE.md`, and `clippy.toml` match the pin once `patches/0001-edge-keyframes.patch` is reversed. The patch carries the runtime gate, the test-only additions from `98bb5d70`, `c7dfa7e5`, `41456051`, and the avc3 `SPS_FIELD` probe, the H.264 join sample following the importer's current producer, and the WHIP origin probe. SHA-256 `bceb9c2d8f769076ca7795e35dc65258e5e500c11659ad2af3d605ecbe4f4483`. Reversing it makes `src/` match the pin (`scripts/check-vendored-moq-webrtc.sh`). It is not an upstream publication. Code review `722e8f3f` accepted the rendition follow. The WHIP probe reads the live subscription: `subscribe(None).await` stays at zero joins, and the following group read logs one `causes=["join"]`. `.12.4` stays open for the parent. The relay hop is still owed.
