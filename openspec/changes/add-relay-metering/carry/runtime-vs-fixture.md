# Runtime delta versus fixture hooks

Base tree: upstream git object `4a6f522483168ace392718d68b58a402533c897d` (`rev = "4a6f52248"`). Evidence bundle: the 31 overlays in the finalcheck manifest, applied with `patch --batch --fuzz=0` and the strip column in that table. Reproduce with [`apply-evidence.sh`](apply-evidence.sh). That script does not edit this repo.

Do not carry the 31 files as one vendor drop. Several overlays only add proof drivers. The production delta is the runtime column, with every `cfg(feature = "spike-fixture"|"hook-spike"|"resolving-hold")` item deleted rather than defaulted on.

## Keep as runtime, then strip scratch cfg

| Overlays | Runtime that the accepted seams depend on |
|---|---|
| hook | `stats` observer, `Meter` reserve/commit/release/settle, writer abort/debt, model lock drop before canonicalize. Not `hook_spike.rs`, not `rs/hook-ext`, not `bin/hook_stream.rs`. |
| wt-setup, admission-guard | Fallible setup admission. WebTransport guard moves to `supervise` after SETUP OK. |
| account-owner | `set_account_of(Fn(&str) -> Option<u64>)`. Product `OwnerTable` keys `[u8; 32]`. The moq callback stays `u64`. |
| lite06-profile | `set_lite06_only(true)` before the listener accepts. Lite-05 does not complete SETUP. |
| quota-abort, pull-slot, pull-gate | `None` reserve aborts that reader with `Cancel`. Subscribe and fetch share one pull. Gate states Idle/Admitting/Held/Releasing/Poison. Poison closes that session only. |
| datagram-guard, datagram-demand, route-scale, route-adopt, route-pending, route-replace | Datagram wire demand holds the pull. Pending datagrams: 4 or 4800 bytes per route, 32 or 38400 per session, 2s deadline. Overflow, deadline, and cancel are `pending_drop`. Scale-less stays the encoded MILLI. |
| datagram-send, canon-scatter, chunk behavior inside hook | Real `send_datagram` `Err` releases once. Size rejection before reserve does not. Full-queue `Ok` is not a refund. Canonicalize after the model lock drop. Writer parks unacked written bytes as debt. |
| fanout observe path | Registry-free observer installed on the relay session. `stats::Registry` stays unattached. |

Product overlays, already separate from the moq 31, and still not on the production pin: `mjolnir-admission-observe.patch` `9e402677…`, `mjolnir-account-owner.patch` `d3385075…`, `mjolnir-lite06-iroh.patch` `c87c324b…`, `mjolnir-iroh-quota-gate.patch` `75f9b495…`. They patch `native/mjolnir_relay` only. Activation copies the reviewed behavior into the product tree. It does not re-apply them blindly onto a drifted `lib.rs`.

## Leave in spikes

| Overlays | Why they are not production |
|---|---|
| report-barrier, observer-terminal | `pause_before_report` and `charge_known` exist to hold a test seam. |
| refusal, pull-refusal | Evidence for terminal Unauthorized. The active design has no `subscribe_refused_gen`. |
| pull-proof, resolving-hold | One-poll and held-query probes. `resolving-hold` is scratch-only. |
| model-chunk, partial-fetch, post-reserve-abort | Bins over the scripted transport. The model behavior they proved already lives in the hook and writer paths. |
| datagram-compose, datagram-iroh, fixture-compat | Labeled pre-send injection and the handoff trace. `handoff_ids` is a fixture accessor. Not an adapter `Err`. |
| datagram-route-note | Diagnostic notes for the route proofs. |

Retained fixtures `datagram-compose.rs` `726670e0…` and `datagram-compose-iroh.rs` `05a08cf9…` stay the regression sources. They compile only in a scratch tree that opts into `spike-fixture`. The default moq features stay `default = []` plus the caller's `async`. `spike-fixture = []` is not added to `default`.

## Public API and wire

No new lite-06 field. No kind claim. No Quinn type in the public surface.

The moq surface a carry may expose, all crate-level and off unless the relay calls them:

- observer install and `set_account_of`
- `set_lite06_only` before accept
- setup admit callback returning a guard that `supervise` or Iroh `run` drops
- existing `Error::Cancel` and `Error::Unauthorized`

`iroh-live` stays `747b1bd`. The relay manifest says `iroh` caret `1.4.1`. The lock resolves registry `iroh` 1.5.0 (since `26e74f41`). Keep that resolution. Do not downgrade. `moq-transport-iroh` ignores `SendOptions`. That is an adapter limit, not a second meter. The scratch closure resolves registry `iroh` 1.5.0. The manifest caret stays `1.4.1`. `repair-test-overlay.patch` makes `cargo check -p moq-net --offline --tests --lib --features async,spike-fixture` pass (`FIXTURE_STATUS=0`, `2026-12-01T16:39:30Z`–`16:41:13Z`). The loopback on that closure is opt-in `spike-fixture` only. Copying production Iroh, which has no `with_stats`, failed the book (`LOOP_STATUS=101`, `16:51:05Z`–`16:53:01Z`): one payload, one miss, ingress reserve empty, every row account `0`. That omission is fixture assembly. The named `test-consumer.patch` run on the same closure passed (`LOOP_STATUS=0`, `16:59:22Z`–`17:00:54Z`, 11.70s). Relay rows were account `1` with `permit_tracked` true. The upstream dialer row stayed account `0`. The stored success file `carry/loopback-2026-12-01-ok.log` is an unverified reconstructed summary, not an authenticated raw tee. `runtime-r4.patch` (`685b1bc9`, tree `d4bde7f9`) is cfg(test) on the stripped runtime only. Writer conservation passed `17:23:12Z`–`17:23:23Z` (`--features async`). The earlier hold run `17:23:23Z`–`17:24:42Z` does not observe a pending end report. `wt-compile.sh` compiled the retained datagram fixture `--offline --locked --no-run` on tree `c107fb07` and lock `449efdac` (`WT_STATUS=0`, `17:27:41Z`–`17:29:01Z`). The lock did not change. That is not a public-network proof and not artifact acceptance.

## Crate identity

The constructed closure is one tree for every crate that today resolves to `https://github.com/moq-dev/moq` at `4a6f52248`, direct and transitive. Naming nine crates is not the closure. `cargo metadata` in the artifact job is the list. A path override of `moq-net` alone is a failed gate.

`moq-webrtc` has one path: `native/vendor/moq-webrtc`. That tree is the ingest delta. It is MIT OR Apache-2.0, Copyright 2023 Luke Curley and the moq authors, recorded in `NOTICE` and `VENDOR.md`. The closure must not replace it and `runtime.patch` must not edit `rs/moq-webrtc`.

`iroh-live` `747b1bd` stays. Resolved `iroh` 1.5.0 stays. The caret in the manifest is not the resolved version. Their moq dependencies follow the same `[patch]` source. They do not keep the old rev beside the closure.

Retirement and rollback are in [`proposal.md`](proposal.md). The production pin stays `4a6f52248` until the artifact gate passes and a later wiring commit moves it.

## Licensing

Carried moq files remain MIT OR Apache-2.0. Mjolnir host code that calls them stays AGPL-3.0-or-later. This preparation does not edit `NOTICE`.
