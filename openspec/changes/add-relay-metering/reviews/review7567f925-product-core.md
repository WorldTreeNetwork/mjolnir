# Product core re-review

Verdict: **send back**, limited to the root-accounting core.

Reviewed exact `7567f925e9777eb5bbe7c1638aa78c5019ede69d`, against the R1–R5 review in `84d5c439` of `e86c3007`. User-designated fresh review sub-agent; no delegates. `mjolnir-rurh.4` stays open. Accepted runtime artifact `7c5e6da2` / acceptance `7fb9b922` is unchanged. Enforcement attachment, snapshot export, deployment, and node closure are outside this review.

## Blocking findings

### R5a — P2: root names are retained, but root byte accounting is still absent

`native/mjolnir_relay/src/owner_book.rs:140` defines a root slot containing only used/generation/sessions/root. `Live` (line 113) has no root-slot identity, and `reserve` (line 284) accepts only account/direction/range/time. Settlement, release and retirement only update owner-wide state. Consequently, after traffic on two remembered roots there is no state from which to recover either root's ingress/egress totals. Nor can a late receipt observation distinguish its original root incarnation from a replacement slot.

This remains the accounting portion of prior R5, not a request for export. Parent `design.md:77`, incorporated by `carry/design.md:9`, explicitly requires each full-root key to hold ingress/egress totals; replacement preserves owner cumulatives and starts tracking the new root. The current root test opens names around an unrelated owner receipt, so it does not demonstrate attribution.

Minimal repair: add bounded directional accounting to root slots and bind each receipt to its root-slot generation (or an explicit collapsed/no-detail identity) at reservation. Keep the single owner quota. Update matching root accounting with owner settlement/release/retirement atomically; after slot replacement, a late old receipt must still affect owner totals exactly once without crediting the new root. Preflight root arithmetic along with owner arithmetic. No serializer, observer attachment or transport change is needed for this repair.

### R5b — P2: close_root ignores the generation and can retire a live replacement

`owner_book.rs:513–524` looks up only account plus root bytes. The generation returned by `open_root` is never accepted or checked by any close operation.

Independent source probe reproduced this sequence:

1. Fill all 64 slots, including A (generation 1).
2. Close A; open B in its inactive slot; close B; reopen A (generation 66).
3. Deliver a delayed duplicate close from A's old incarnation. `close_root(account, A)` returns success and decrements the new A's sessions to zero.
4. Open C. It replaces A even though the new A session has never closed.

Thus the implemented active/inactive replacement guarantee is false under a stale lifecycle event, even though full names and slot generations are stored. Restart also reuses account and root-generation numbers; process generation must be part of the check. The separate receipt APIs already demonstrate this pattern.

Minimal repair: use a root handle containing process/account/slot generation on close, reject stale handles without mutation, and ensure duplicate session closes cannot consume another live reference (a once-only session guard or bounded token is sufficient). Test replacement, reopen, restart, and multiple sessions on one root. These are core lifetime checks, not enforcement wiring.

## Prior findings and independent verification

- **R1 release-path repair verified by source tracing:** `deploy.sh:71` invokes `build-native.sh`; its relay branch now runs the helper before Cargo (lines 29–30). Existing Forgejo CI builds client/protocol/guest-agent, not relay. The two dev-key examples now invoke preparation. Minor documentation remainder: the acceptance `cargo build --release --examples` at runbook line 134 still assumes prior preparation, and line 12 says to start inside the crate while its new snippet starts at repository root. Make those prerequisites consistent; this does not block the repaired supported release path.
- **R2 verified independently:** exported the exact commit with `git archive` into a fresh disposable directory; the real helper fetched the public base and materialized `414417c3c6e3499ff972e57ca99579f5d074ba0a`. Clean cached runs succeeded. Separate changed-file, missing-file, untracked-source, executable-mode, symlink-retarget, runtime-patch and Cargo.lock probes each exited 1. Each mutation remained intact after rejection; restoration returned success. No source in the shared checkout was modified.
- Actual patch SHA-256 remains `0c1ed479325379993540caed18ac1d5ef4a1d93d55b8595fc0fbbf5b73700070`; lock remains `449efdac5ac45397673ec036ab21a30cd88d659f93306bcc3af21ecc580803bd`. `cargo metadata --locked --offline --format-version 1` succeeded in the fresh exported source after preparation. Independently checked exactly one resolved path package for all 19 carry names, registry iroh 1.5.0, and the existing vendored WebRTC path. Metadata resolution is not compilation.
- **R3 verified:** independent nonzero-origin reserve `[200,300)`, settle 40, duplicate prefix, rejected overlapping range and stale generation, release tail 60 produced exactly reserved=100, settled=40, released=60, outstanding=0, debt=0; residue decreased by only 40. Repeated release was stale. Prefix observations are idempotent while live; arbitrary overlap is rejected.
- **R4 verified:** independent cumulative-total overflow, receipt-id overflow and overflowing-range probes compared state before/after, including residue, refill timestamp/fraction, owner totals, receipt id, global live/parked totals and counts, root contents/generations and collapse count. All refusals left that state unchanged.
- **R5 partially repaired:** fixed 64 slots, full byte strings capped at 4096, inactive replacement, checked generation/collapse increments and owner-wide shared charging exist. The two findings above prevent accepting this as the requested root-accounting core.
- All **13 shipped OwnerBook tests passed** locally, plus four independent tests: two correctness probes and two probes asserting stale-close defects. Harness used the complete unchanged source inside its module and the exact dependency-free Mode/Limits/positive/owner_cap definitions from admission.rs. `rustc --test --edition=2021`, serial execution: 17 passed in 0.69s. The second stale-close probe additionally demonstrated account reuse across restart; the primary replacement repro above does not depend on restart or a different owner.
- Default construction stays off; actual Limits code fails closed for `owner_book`. `mint_iroh` admission is unchanged. No new enforcement or export acceptance is implied. The builder's reported Framework 13-test run and metadata result are corroborating reports; this review used no Framework slot, full dependency compilation, wire matrix, runtime load or deployment.

Temporary executable probes and clean metadata are under `/tmp/mj-review7567.LkrHCp/` on the review machine. Only this review document and an additive bead comment are authored. Product files, pins, accepted runtime artifact, existing untracked files and stashes are preserved.
