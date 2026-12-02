# C2/I2 native fixture closure (mjolnir-rurh.9.9 R1)

The **parent decision** is that both fixture roots — the keyframe harness
(`openspec/changes/add-edge-keyframes/harness/rust`, relay for the Chromium
normal-trust rerun) and the spike crate (`openspec/changes/add-call-e2ee/spikes/rust`,
`complete_cross` for I2) — resolve every shared MoQ identity to the **reviewed
product carry tree `205fc771098e7e2a73aac400d9466a9f7c6adf61`**. No guessed
historical source or binary is used, and no product pin changes. Accepted
bridge and C1 code are untouched.

## Materialize (the stable product recipe, unchanged)

```
native/mjolnir_relay/moq-carry.sh        # writes native/.moq-carry (gitignored)
```
- **Base:** public moq `4a6f522`; `MOQ_GIT=<local moq clone>` selects a local base
  with no network.
- **Patches:** `carry/runtime.patch` (sha256 `0c1ed479…`, tree `414417c3`), then
  `carry/runtime-setup-account.patch` (sha256 `2551387c…`).
- **Checks it makes:** successor tree `205fc771`, consumer graph and relay
  lock hash `55d76002…`, the clean gate and the consumed-file verifier.
- **No `git archive`.** The tree is generated, so the earlier `git archive …
  native/.moq-carry` recipe is withdrawn.
- **Local run:** done in a scratch mirror with `MOQ_GIT` set to the local
  pinned checkout. Every gate passed: `MOQ_CARRY_TREE=205fc771…` (log below).

## Root patch tables

Each fixture root has `[patch."https://github.com/moq-dev/moq"]`. It covers
the product carry's 19 names (`hang kio kio-macros moq-auth moq-congestion
moq-crypto moq-json moq-loc moq-msf moq-mux moq-net moq-pattern moq-quic
moq-relay moq-sock moq-stats moq-tokio moq-uring qmux`), plus `moq-e2ee` from
the same tree, so no git-source moq crate can mix in. `moq-webrtc` is the
vendored crate. The spike root also patches `moq-audio` and `moq-video`, which
iroh-live's native-media crates pull from the same repo: its lock has zero
git-source moq entries. A nested `[patch]` in `native/mjolnir_relay` does not apply to
another workspace, which is why each root carries its own table.

## Locks (resolved explicitly, offline)

| Root | Manifest sha256 | Lock sha256 | Change |
|---|---|---|---|
| harness | `e79756f018d747b077f63a05f469f61a7c278c4ddff92b68dc6aa8bcaecafc44` | `93754fa098c61e24b4cf37f06e1dfa40e761245dee73e9982eda8fccb9693efb` | +20 carry paths, −20 git moq; no registry version moved |
| spike | `b6395e603df2bdc6f82dd2e93ac32ebabeaf26b5b408a6c1a6fa06737cc49ffb` | `5670baa589a720a17971596cca10e85b8d1cd7021497ed93e1363adf3fe16714` | −22 git moq, +22 carry paths (incl. moq-audio/moq-video), + vendored webrtc, +21 registry crates the old lock was already stale on (the review's "lock file needs updating") |

## Gate: `inspect-closure.py` (metadata only, never drops `--locked`)

```
python3 openspec/changes/add-call-e2ee/spikes/fixture/inspect-closure.py openspec/changes/add-edge-keyframes/harness/rust <repo>
python3 openspec/changes/add-call-e2ee/spikes/fixture/inspect-closure.py openspec/changes/add-call-e2ee/spikes/rust <repo> --features native-media
```
It runs `cargo metadata --locked --offline --format-version 1` and fails
unless, among the **selected** packages:
- every shared crate (the 20 above, plus moq-audio/moq-video where present)
  resolves to exactly one identity from `native/.moq-carry`;
- `moq-webrtc` resolves once, from the vendor path;
- no package comes from git `moq-dev/moq`;
- iroh-live is at `747b1bd0…`;
- the carry tree is `205fc771`;
- the carry API that `native/mjolnir_relay/src/enforce.rs` imports exists:
  `trait Reserve`, `trait SetupHold`, `AdmitFail`, `AdmitRoot`,
  `fn set_account_of` (moq-relay), and `fn observer_account` (moq-net,
  `stats.rs`).

**Results** (2026-12-02, Mac, cargo 1.96.0; scratch mirror of this working
tree plus the materialized carry):
- **harness: PASS.** 631 selected packages; all 20 shared crates once from the
  carry; webrtc vendored; zero git moq; iroh-live `747b1bd`; API 6/6
  (`harness-closure.json`).
- **spike (native-media): PASS.** 771 selected packages; all shared crates
  once from the carry (including moq-audio and moq-video); webrtc vendored;
  zero git moq; iroh-live `747b1bd`; API 6/6 (`spike-closure.json`).
  - **First attempt:** the gate stopped. `safe_arch 1.2.0` was the only one of
    737 locked registry crates missing from this Mac's cache.
  - **Fetch:** after a parent decision to use a bounded fetch, `timeout 300
    cargo fetch --locked` ran in the scratch mirror against the existing
    cache.
  - **Outcome:** it downloaded exactly 1 crate (`safe_arch v1.2.0`, sha256
    `42c6efa15875e6ecb39ca61fb0b0c1a40b84fac5a5ffe71eef7d1000c8eb3f5f`, equal
    to the locked checksum). Cache went from 2613 to 2614 crates. The lock was
    unchanged (`5670baa5…` before and after). Nothing was compiled and no
    dependency was upgraded.

`check-harness-patch.sh` (keyframe lane) is **not** this gate. It ends in
`cargo build` and asserts git-pin MoQ, so it is superseded for this fixture
and was left untouched.

## Compiler gates

**Step 1 run on 2026-12-02 (Framework, parent grant).** `cargo check
--locked --offline -p mjolnir-relay --lib` **passed** under both fixture
graphs (rustc 1.98.1, shared target `/tmp/moq-hook-target`). The spike passed
after the dependency-kind repair recorded in `gate-2026-12-02/README.md`.
Steps after that are still not run and need the next parent grant.

### Planned sequence

1. **Smallest:** `cargo check --locked --offline --manifest-path <root>/Cargo.toml -p mjolnir-relay --lib`
   for each root (spike with `--features native-media`).
2. **Then:** `cargo build --locked --offline --bin harness` (harness) and
   `cargo test --locked --offline --features native-media --test complete_cross --no-run` (spike).

Record the toolchain (`rustc -Vv`), the exact command and the resulting
binary sha256 for the run. Metadata alone proves neither buildability nor old
binary provenance.
