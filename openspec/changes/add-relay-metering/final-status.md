# Relay metering: final meter validation (for the parent's full gate audit)

Validation and reconciliation only: no new feature, proof matrix, or soak. Requested after the mint acceptance at `59b91d6d` (review of `850afecc`).

**Not done, by instruction:** no fold, no closing `mjolnir-rurh.4`, no deploy, no operator enable. The phase stays off by default: `MJOLNIR_RELAY_LIMITS` unset, and `MJOLNIR_RELAY_LIMITS_PHASE` not `owner_book`.

## Final independent disposition

**Full metering local product gate accepted at `c9addc9f`**, including tests `5700a620`: [independent review](reviews/reviewc9addc9f-full-product-gate.md). Independent local tests: 121 passed; source/path gates passed; focused Rust 1.95 generation test passed. Ready for parent fold/local closure; no fold or closure performed here. `.4.15` and `6d1y` remain nonblocking diagnostics with causes unidentified. Deployment, enablement and upstream publication remain unauthorized.

The validation records and missing-row inventory below are historical snapshots. Their pending labels are superseded by this disposition; builder runs remain separately attributed.

## Source identity

| Item | Value |
|---|---|
| Repository head validated | `59b91d6dcff303d7bf0569abd478f390210d1027`; relay, vendor, and carry paths clean (only the untracked `native/vendor/moq-webrtc/target/`, excluded) |
| Relay source manifest (`src` + `tests` `.rs`, sorted SHA-256 of SHA-256s) | `e28a161bd786393d53f556eefe34e9b2f4b47a9cc18fd7e73c8e6e7d8ad708fe`, identical locally and on Framework; the `.4.3` re-test recorded the same value |
| Relay `Cargo.lock` | SHA-256 `449efdac5ac45397…` (`moq-carry.sh` `EXPECT_LOCK`) |
| Carry | public base `4a6f522483168ace392718d68b58a402533c897d` + `runtime.patch` `0c1ed479…` gives tree `414417c3`; + `runtime-setup-account.patch` `2551387c…` gives tree `205fc771098e7e2a73aac400d9466a9f7c6adf61`. `moq-carry.sh` printed `MOQ_CARRY_TREE=205fc771…` and `GRAPH_MATCH names=19 iroh=1.5.0 iroh-live=747b1bd` |
| Relay changes since accepted export code `4df21d9c` | `tests/iroh_session_cap.rs` only (`6e09ed26`, `234164f1`: the `.4.3` loopback fix). No `src`, lock, carry, or vendor change |
| Elixir changes since `850afecc` | none (`git diff 850afecc..HEAD -- lib test config mix.exs mix.lock` is empty) |

## Commands run for this validation

Framework `dorje@100.121.90.25`:
- The slot was free at the read-check: no cargo or rustc running, load 1.8, last release `2026-12-01T22:14:20Z`.
- Claimed `2026-12-02T01:35:41Z` (`/tmp/mj132-slot-claimed`), released `01:42:33Z` (`/tmp/mj132-slot-released`). No process was left behind and no shared Brave process was touched.
- Staging `/tmp/mj-rurh4-enforce`, synced by `rsync --delete` from the head above. Existing target `/tmp/moq-hook-target`.

| Step | Command | Result | Log |
|---|---|---|---|
| carry | `run.sh carry` (`moq-carry.sh`) | `STATUS=0`, tree `205fc771`, `01:35:49Z` | `logs/carry-20261202T0135*.log` |
| full relay suite, once, no fail-fast | `run.sh final-full test --locked --offline --no-fail-fast -- --test-threads=1` (rustc 1.98.1, `/tmp/rust-1.98.1-root`) | **`STATUS=0`**, `01:35:49Z`–`01:38:46Z`, manifest `e28a161b…` | `logs/final-full-20261202T013549Z.log` |
| pinned toolchain | `rustup run 1.95.0 cargo check --locked --offline --all-targets` with a separate target `/tmp/mj-final-pin195` (removed after) | **`STATUS=0`**, `01:38:55Z`–`01:42:33Z`, 3 m 37 s; existing unused-import/variable warnings only | `logs/final-pin195-20261202T013855Z.log` |

**Why the pinned check ran.** A test target changed after the last accepted pinned check (the `.4.3` test file), and `--all-targets` compiles it.

**Full suite detail** (no failure, no fail-fast):

| Target | Passed | Ignored | Time |
|---|---|---|---|
| lib | 114 | 0 | 13.00 s |
| edge_tls | 1 | 0 | |
| export_alloc | 3 | 0 | |
| export_exit | 2 | 0 | |
| iroh_expiry | 1 | 0 | |
| iroh_session_cap | 1 | 0 | 3.30 s |
| locator_lifecycle | 1 | 1 | |
| mixed_admission | 1 | 0 | |
| owner_book_closed | 1 | 0 | |
| owner_book_enforce | 5 | 0 | |
| roster_bounds | 3 | 0 | |
| roster_browse | 0 | 1 | |
| roster_http | 3 | 0 | |
| webtransport | 2 | 0 | |
| doc tests | 0 | 0 | |

The two ignored tests were already ignored. No relay target failed.

**Elixir, not rerun:** no Elixir change since `850afecc`.
- At `850afecc` the builder ran `TMPDIR=/tmp/mjt mix test`: 2082 passed. The relay suite passed 114, three runs.
- The independent mint review (`59b91d6d`) reran the relay suite (114 passed) but not the full suite.
- The reviewer's earlier full-suite failure, `PublishedPortsTest` registry count, is unrelated and stays on **mjolnir-6d1y**.

## Acceptance chain (independent reviews; builder runs are separate)

| Stage | Exact source | Review (commit) |
|---|---|---|
| Architecture (C1–C3, carry proposal) | `eb88c59b` | `revieweb88c59b-architecture-advise.md` (`e6da96fc`) |
| Runtime artifact / materialization | `7c5e6da2` | `review7c5e6da2-materialization.md`, accepted for activation (`7fb9b922`) |
| Product core (owner book) | `22946d50` | `review22946d50-product-core.md` (`a00fbff2`) |
| Enforcement and setup-account successor (product wiring for `owner_book`) | `13f96fd5` | `review13f96fd5-product-successor.md` (`51fa5b66`) |
| Relay export (R1–R5) | `9a130124`, code `4df21d9c` | `review9a130124-product-export.md` (`8631977f`) |
| `.4.3` loopback test fix | `234164f1` (test `71bc5cf4…`) | closed; `evidence-rurh-4-3.md` |
| Mint export (R1–R5, lifecycle, D1) | `850afecc` (on the parent's `f44f3df9`) | `review850afecc-product-mint-export.md` (`59b91d6d`) |

## Contract rows (spec `specs/relay-metering/spec.md`) and their current evidence

Legend:
- **covered:** an existing test asserts the row
- **seam:** covered in parts by tests that join at a named interface, with no single end-to-end test
- **missing:** no explicit test

| Requirement / scenario | Evidence | State |
|---|---|---|
| Limits off until the flag; flag on with a missing number | relay `admission`/`enforce` `enforcement_phase_is_explicit`, `bare_true_refuses_and_off_does_not_count`, `owner_book_closed::invalid_owner_book_refuses_both_transports`; mint `quota_test` "limits off is not a bucket", "full flag without the phase refuses" | covered |
| Mint env rewrite does not refill a spent bucket | `quota_repair_test` "off and invalid config keep the last row…", `quota_test` "a lower rate clamps residue and does not grant a fresh burst" | covered |
| The tenant is the verified owner; sibling rooms do not evade; a header is not the tenant | `admission::both_roots_share_one_owner_and_another_owner_is_separate`, `enforce::concurrent_rooms_charge_their_own_root`, `owner_book_enforce::session_cap_spans_both_transports`; `mint_test` "…the header owner is not an argument" | covered |
| The mint reserves before it reads the key: over the rate; a signing failure returns the token once; a broken signer cannot stampede; another owner still mints | `quota_test` "success, attempt, and inflight are taken together and refunded once", "a second owner is refused at the cap…"; `quota_repair_test` (attempt limit, caller death, concurrent checkouts); `mint_test` "a signed mint is verifiable and a bad key shape releases the reservation" (route, `mint_iroh`) | covered at the `Quota` API; **seam** for the route under `owner_book` (see missing 2) |
| Session reservations: fifth session of a capped tenant; pull cap does not drop the publisher; info order; same-session retry; datagram demand; a rejected setup takes no slot; cleanup | `owner_book_enforce` `session_cap_spans_both_transports`, `pull_cap_refuses_the_request_and_keeps_the_session`; `mixed_admission`, `iroh_session_cap`, `iroh_expiry`, `webtransport`; `enforce` session/pull/held-setup tests. The R1/R2/R3 info, retry, and datagram rows are carry tests accepted in `reviewca725278`, `review01bb4b09`, `review8da8b6b2`, `reviewfb1ce987`/`reviewaeb28012` | covered (wire rows by the accepted carry tests, not this suite) |
| Payload bytes match the reserve: measured transfer; a chunk bigger than the bucket; an empty bucket | `owner_book_enforce::known_n_on_webtransport_and_iroh` (exact N = 32 on both transports, per root, conserved), `egress_refusal_aborts_only_that_reader_and_refills`, `cancelled_reader_resolves_every_egress_byte_once`; `enforce::over_rate_refuses_only_that_owner_and_refills`; `owner_book` byte-cap and release-tail tests | covered; tolerance 0 on loopback, not a real-network measurement |
| Owner cardinality bounded: many tracks one row; no fresh burst; a live room is not replaced | `owner_book::owner_caps_one_and_4096_do_not_evict`, `full_roots_collapse_without_a_byte_bypass`, `replacement_retains_completed_release_and_parked_totals`; `enforce::held_setups_at_the_cap_survive_lookups_churn_and_reconnects` | covered |
| Export is a bounded snapshot; snapshot after a finished transfer (the fixture reads totals from the snapshot) | `known_n_on_webtransport_and_iroh` assembles `export::construct` output through `export::Assembler`, reads N per root and owner, finds no token; `export` lib tests (bounds, backpressure keeps the two newest, partial write, shutdown, cancellation); `export_alloc`, `export_exit`; mint `quota_export_test` | covered (relay fixture reads an in-process constructed snapshot; the stdout path is covered separately by `export_exit` and the export lib tests: **seam**) |
| Restart shows a new generation and zero totals | relay: `export_exit::generations_are_distinct_across_processes_and_after_abort`, `export::process_generation_is_unique_or_refused`; mint: the "restart: a new quota incarnation…" and probe 2 tests | generation covered; relay zero totals after restart hold by construction (in-memory book), **missing** as an explicit post-restart export row (missing 4) |
| Datagram directions and mint reservations distinct | carry datagram tests (accepted reviews above); mint dual-bucket `quota_test` | covered |
| Whole export snapshots bounded and identifiable; mint identity survives storage rollback | `export` lib and `export_alloc` tests; `quota_export_test` R1 rollback, nonce, format-2, assembler, compact-copy tests | covered |
| Owner configuration respects export capacity (MAX_OWNERS 1, 4096 accepted; 0, 4097, non-integer refused; last-valid kept) | relay `admission` (`None`, `0`, `4097`, `oops` fail closed; `1` accepted), `owner_book` (4097 is an error, 1 and 4096 do not evict); mint `quota_test` (0 and 4097 refused, 1 and 4096 parse, owner_book 4097 refused), `quota_repair_test` last-valid | covered except **missing** 1 |

**Missing explicit rows** (as identified at `8227bed0`; **now tested at `5700a620`, review pending**, see "Rows added at 5700a620" below):
1. **Mint non-integer `MAX_OWNERS`.** No mint test feeds a non-integer `MAX_OWNERS`. The relay side has `oops`. The mint parser refuses other non-integers (for example `MAX_PULLS ""`).
2. **Mint HTTP route under `owner_book`.** No route-level test of `Mint.issue` returning 429 `mint_limited` / `mint_attempt_limited` under `owner_book`. The route test runs under `mint_iroh`; the `owner_book` gates are tested through `Quota.checkout`/`decide`.
3. **Route-minted tokens reaching the mint export.** No test mints N tokens through the real route and reads `admitted = N` in an assembled mint snapshot. The exporter tests drive the same `{:gate, …}` call that `Quota.checkout` makes.
4. **Relay restart with zero totals.** No relay test restarts a relay that carried traffic and reads zero totals plus a new generation from the export. Generation distinctness across processes is tested, and the book is in-memory.

## Rows added at `5700a620` (builder evidence; independent review pending)

The user asked for all autonomous checks to be finished before the full gate audit. The four rows above are now explicit tests on existing harnesses. There is no product change, and no bug was found.

| # | Test | What it asserts |
|---|---|---|
| 1 | `test/mjolnir/relay/quota_test.exs` "owner cap 0 and 4097 are refused and 1 and 4096 parse" | `MAX_OWNERS` `oops`, `""`, `1.5`, `4096x`, `-1`, `0x10` are refused on `mint_iroh` and on `owner_book` (relay parity: `admission` refuses `oops`) |
| 2 | `test/mjolnir/api/relay_mint_router_test.exs` "owner_book on the real route: per-minute successes, then 429 mint_limited; another owner still mints" | The real `Router` endpoint with JWKS user auth, the real key fixture, and `relay.env` under `owner_book` (3/min): statuses `[200, 200, 200, 429, 200]`, body `{"error":"mint_limited"}`, another owner 200; no minted token in the captured log |
| 3 | same file, "owner_book on the real route: the mint export snapshot carries those cumulatives" | Route mints (2/min: 200, 200, 429, then another owner 200), then an exporter on the same application `Quota` reads the real `relay.env` path. The assembled snapshot row is `admitted 2, ok 2, failed 0, cancelled 0, refused_limited 1, inflight 0`, the other owner 1/1, and the marker `per_min 2`. No token in the export or the log. The application's own exporter is paused for the test, so one exporter writes the counters. |
| 4 | `native/mjolnir_relay/tests/owner_book_enforce.rs` `relay_restart_after_traffic_exports_a_new_generation_and_only_its_own_totals` | Two relay lives as separate OS processes (the test binary re-executed), each with the product wiring and `main`'s generation source (`next_process_generation(state_dir)`, then `from_limits_with_generation`), on the same state directory. The first life carries N = 48 and exits without a clean shutdown; the second carries M = 7 for the same owner. |

**Test 4 results on Framework:**
- First life: generation `1796176209279`, 1 owner, settled 96, ingress/egress 48/48.
- Second life: generation `1796176209280`, 1 owner, settled 14, ingress/egress 7/7.
- The persisted record equals each life's generation.
- So the totals restart from zero, and no receipt of the first life is replayed.
- A mutant that pins both lives to generation 7 fails (`STATUS=101`, Framework copy only, restored by hash).

**Runs:**
- Framework, slot `2026-12-02T01:49:24Z`–`01:54:23Z` (claimed with no cargo/rustc running; released):
  - focused `STATUS=0`
  - full relay suite, once, no fail-fast, rustc 1.98.1, manifest `189961fac788…`: **`STATUS=0`**. lib 114; `owner_book_enforce` 6 passed (was 5); every other target as above.
  - pinned 1.95.0 `check --all-targets` **`STATUS=0`** (a Rust test changed).
  - Logs: `logs/rows-full-20261202T015027Z.log`, `logs/rows-pin195-20261202T015232Z.log`, `logs/restart-focused2-20261202T014959Z.log`, `logs/restart-mutant-fixedgen-20261202T015009Z.log`.
- Local, `TMPDIR=/tmp/mjt`:
  - `mix test test/mjolnir/relay test/mjolnir/api/relay_mint_router_test.exs`: **121 passed**
  - `mix test`: **2084 passed**, 82 excluded

## Task reconciliation

**`tasks.md`:**
- **Line 16** ("implement relay payload buckets on a private moq rev"): checked. Product core `22946d50` and enforcement `13f96fd5` are on the carry tree `205fc771`, with no fork.
- **Line 20** ("include accepted boundary cases in staged implementation tests; positive hook spike first"): checked. The hook spike was accepted at `5e37a0dd`, the boundary cases sit in the accepted product-stage tests, and the run above passed them.
- **Line 17** ("Fixture reads a snapshot. Fold only after it is green. No deploy"): **left unchecked**. The fixture half is satisfied (`known_n_on_webtransport_and_iroh`), but fold is the parent's step and not done.
- **Line 22** (MAX_OWNERS): **left unchecked** pending independent review of row 1 at `5700a620`; every case now has a test.

**`carry/tasks.md`:**
- **Line 18** ("Clean-CI artifact record accepted"): checked. `review7c5e6da2` accepted the artifact for activation (`7fb9b922`).
- **Line 19** ("Product wiring acceptance for phase `owner_book`"): checked. `review13f96fd5` accepted the enforcement and successor stage.

## Beads (recommendations; nothing closed here)

- **`.4.9`, `.4.10`, `.4.11`, `.4.13`, `.4.14`:** recommend the parent close them. Their repairs are accepted in `review850afecc` (`59b91d6d`).
- **`.4.12`:** recommend splitting it.
  - Close the R4 policy/residue repair; compact copy and policy projection are accepted.
  - The remaining item is split to **`mjolnir-rurh.4.15`** (`discovered-from` `.4.12`): one worst-case mint build failure with a 10 s deadline, before build-kill logging, cause unidentified.
  - No cause is asserted, and `.4.12`'s history is unchanged.
- **`.4.3`:** already closed (loopback fix). It passed again in the full run above.
- **`mjolnir-6d1y`** (the `PublishedPortsTest` registry-count flake): unrelated to metering; stays open.
- **`mjolnir-rurh.4`:** stays open for the parent's full gate audit and fold.

## Build entry points, rollback, enablement

- **Build.**
  - `scripts/build-native.sh relay` selects the relay toolchain from `rust-toolchain.toml` (1.95.0), runs `moq-carry.sh` (hash, graph, and tree gates), then `cargo build --release` into `/var/tmp/mjolnir-relay-cargo`.
  - `scripts/deploy.sh <host> --relay` is the only path that installs, starts, or removes the relay (`scripts/relay-deploy-remote.sh`).
  - The mint and exporter ship with the controller release (`--app-only`).
- **Rollback.**
  - Relay: restore `native/mjolnir_relay/rollback/pin-4a6f52248/Cargo.toml` and `Cargo.lock` (lock SHA-256 `1845e7c1…`), the public pin without the carry, and rebuild.
  - Controller: the previous release (`docs/runbooks/edge-relay.md`, "Controller deploy and rollback").
- **Enablement.** Nothing is enabled.
  - **Off by default:** `owner_book` limits and both exports stay off until an operator sets `MJOLNIR_RELAY_LIMITS=true` and `MJOLNIR_RELAY_LIMITS_PHASE=owner_book` with valid numbers.
  - **Needs a separate decision:** that operator step is not authorized by this change.
  - **Unchanged:** `mint_iroh` stays the partial phase.

## Retained limits (from the accepted reviews, unchanged)

- **Mint (single node and process):**
  - One exporter per Quota, enforced by production structure only.
  - Node-local worker names.
  - A stuck holder disables that export class until its operation returns.
  - Shared stdout with Logger is unbounded.
  - The mint's own per-request `relay.env` read is unbounded against a filesystem stall.
  - The nonce is probabilistic, not rollback-proof in an absolute sense.
- **Relay:**
  - Export is best-effort, not durable.
  - Cancellation saturation is a stated tradeoff.
  - Logging is best-effort and bounded.
- **Historical:** the unexplained worst-case build failure (see `.4.12` above).

## Pre-fold packaging (authorized after `c21f6833`)

**Finding (parent pre-fold check).** `native/mjolnir_relay/moq-carry.sh` read `CARRY=$REPO/openspec/changes/add-relay-metering/carry`, so archiving this change would break the relay build. `reproduce.sh` also hashed the historical test overlays even on the production path.

**Repair.** Packaging only, with no functional runtime change.
- **New product path:** `native/mjolnir_relay/carry/` (no `Cargo.toml`, so no nested workspace). It holds byte-identical copies of:
  - `runtime.patch` (`0c1ed479…`)
  - `runtime-setup-account.patch` (`2551387c…`)
  - `consumer-graph.json` (`ea0b2a64…`)
  - `source-gate.sh` (`d974d295…`)
  - `verify-tree.py` (`c5cd59b6…`)
- **`reproduce-runtime.sh`:** the production-only (no-flag) branch of the accepted `reproduce.sh`: the same base, the same patch hash, webrtc and scratch-feature refusals, `--fuzz=0`, and expected tree `414417c3`.
- **Provenance:** recorded in `carry/README.md` there.
- **References updated:** `moq-carry.sh` (`CARRY=$HERE/carry`), `NOTICE`, and the runbook's design pointer (now ADR 0021 and this change record). `scripts/build-native.sh` already calls `moq-carry.sh`, unchanged.
- **Not changed:** the accepted hashes and trees in `moq-carry.sh`, and this change's `carry/`, which keeps the full history (reviews, evidence, overlays, `reproduce.sh`). Its evidence scripts resolve paths relative to themselves, so they survive the archive move.

**Verification.** Framework slot `2026-12-02T02:11:54Z`–`02:12:10Z`, rustc 1.98.1, no cargo build.

The disposable copy `/tmp/mj-prefold-20261202T020958Z` held only `native/mjolnir_relay` and `native/vendor/moq-webrtc` from this working tree: **no `openspec/` at all**. The shared live staging was not renamed. The copy was deleted after the checks.

| Check | Result |
|---|---|
| Fresh `bash native/mjolnir_relay/moq-carry.sh` | Fetched the base, then printed `GRAPH_MATCH names=19 iroh=1.5.0 iroh-live=747b1bd`, `APPLIED … tree=414417c3… runtime=0c1ed479…`, the successor tree `205fc771…`, and the final `MOQ_CARRY_TREE=205fc771098e7e2a73aac400d9466a9f7c6adf61`. The script runs `set -euo pipefail`, so that final line is reached only on success; this exit code was not captured separately. |
| Cached rerun | exit 0, `MOQ_CARRY_TREE=205fc771…` |
| `cargo metadata --locked --offline` package graph (name, version, source, path relative to `native/`), sorted and SHA-256 | copy: 716 packages, `34637121dde934f5…`; live staging (old carry path): 716, `34637121dde934f5…`. **Identical.** |
| Tamper: one byte appended to the copied `runtime.patch`, no cached checkout | exit 1 (`runtime.patch hash 52279154…`), no checkout created |
| Restored | cached exit 0 |
| Hashes after the checks | `runtime.patch` `0c1ed479…`, `runtime-setup-account.patch` `2551387c…` |

**Rerun with the committed bytes.** After the checks above, a provenance comment in `reproduce-runtime.sh` changed (final SHA-256 `0913140a…`), so a second disposable copy (no `openspec/`) was checked. Slot `02:13:27Z`–`02:13:34Z`; the copy was deleted.
- Fresh `moq-carry.sh`: **exit 0**, `APPLIED … tree=414417c3…`, `MOQ_CARRY_TREE=205fc771…`.
- Cached: **exit 0**, `MOQ_CARRY_TREE=205fc771…`.

No full test matrix was rerun: packaging only, and the Rust source manifest is unchanged (`189961fa…`, the copies are outside `src`/`tests`).

## Fold-ready scope (for the parent's fresh folder; not folded here)

- **Change:** `openspec/changes/add-relay-metering`, folding into a living `relay-metering` spec from `specs/relay-metering/spec.md` (its delta text already marks the full local acceptance).
- **Product code staying in place:**
  - `native/mjolnir_relay` (including `carry/`)
  - `lib/mjolnir/relay/{quota,quota_export,mint}.ex`
  - `lib/mjolnir/application.ex`
- **Docs:** `docs/decisions/0021-relay-metering.md` and `docs/runbooks/edge-relay.md` point at the change record; update their links to the archive path at fold.
- **Checks before archiving:**
  - `bash native/mjolnir_relay/moq-carry.sh` from a tree without the change directory (as above)
  - `grep -rn "openspec/changes/add-relay-metering" native scripts NOTICE Justfile` returns nothing
- **Beads:**
  - Close at fold: `.4` and the accepted repair children `.4.9`, `.4.10`, `.4.11`, `.4.12` (policy repair; diagnostic split), `.4.13`, `.4.14`.
  - Keep open: `.4.15` and `mjolnir-6d1y` (nonblocking diagnostics).
- **Not in scope:** deploy, operator enable (`MJOLNIR_RELAY_LIMITS` / `owner_book`), upstream publication.
