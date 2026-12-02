# Relay metering: final meter validation (for the parent's full gate audit)

Validation and reconciliation only: no new feature, proof matrix, or soak. Requested after the mint acceptance at `59b91d6d` (review of `850afecc`).

**Not done, by instruction:** no fold, no closing `mjolnir-rurh.4`, no deploy, no operator enable. The phase stays off by default: `MJOLNIR_RELAY_LIMITS` unset, and `MJOLNIR_RELAY_LIMITS_PHASE` not `owner_book`.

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

**Missing explicit rows** (identified, not added; no new proof matrix by instruction):
1. **Mint non-integer `MAX_OWNERS`.** No mint test feeds a non-integer `MAX_OWNERS`. The relay side has `oops`. The mint parser refuses other non-integers (for example `MAX_PULLS ""`).
2. **Mint HTTP route under `owner_book`.** No route-level test of `Mint.issue` returning 429 `mint_limited` / `mint_attempt_limited` under `owner_book`. The route test runs under `mint_iroh`; the `owner_book` gates are tested through `Quota.checkout`/`decide`.
3. **Route-minted tokens reaching the mint export.** No test mints N tokens through the real route and reads `admitted = N` in an assembled mint snapshot. The exporter tests drive the same `{:gate, …}` call that `Quota.checkout` makes.
4. **Relay restart with zero totals.** No relay test restarts a relay that carried traffic and reads zero totals plus a new generation from the export. Generation distinctness across processes is tested, and the book is in-memory.

## Task reconciliation

**`tasks.md`:**
- **Line 16** ("implement relay payload buckets on a private moq rev"): checked. Product core `22946d50` and enforcement `13f96fd5` are on the carry tree `205fc771`, with no fork.
- **Line 20** ("include accepted boundary cases in staged implementation tests; positive hook spike first"): checked. The hook spike was accepted at `5e37a0dd`, the boundary cases sit in the accepted product-stage tests, and the run above passed them.
- **Line 17** ("Fixture reads a snapshot. Fold only after it is green. No deploy"): **left unchecked**. The fixture half is satisfied (`known_n_on_webtransport_and_iroh`), but fold is the parent's step and not done.
- **Line 22** (MAX_OWNERS): **left unchecked**. Missing row 1.

**`carry/tasks.md`:**
- **Line 18** ("Clean-CI artifact record accepted"): checked. `review7c5e6da2` accepted the artifact for activation (`7fb9b922`).
- **Line 19** ("Product wiring acceptance for phase `owner_book`"): checked. `review13f96fd5` accepted the enforcement and successor stage.

## Beads (recommendations; nothing closed here)

- **`.4.9`, `.4.10`, `.4.11`, `.4.13`, `.4.14`:** recommend the parent close them. Their repairs are accepted in `review850afecc` (`59b91d6d`).
- **`.4.12`:** recommend splitting it.
  - Close the R4 policy/residue repair; compact copy and policy projection are accepted.
  - Move the remaining item to its own diagnostic bead, worded exactly: "one worst-case mint build failure with a 10 s deadline, before build-kill logging, cause unidentified; not reproduced in 6 later full runs or 400 stressed repetitions; build kills now logged (`error_logger: true`)."
  - No cause is asserted.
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
