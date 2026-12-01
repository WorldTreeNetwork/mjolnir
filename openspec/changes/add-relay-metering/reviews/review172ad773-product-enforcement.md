# Product enforcement re-review: 172ad773

> **ADVISE:** send-back
> **READER:** user-designated fresh Codex review sub-agent

Exact target: `172ad773866c94cd9ac2a1f1e3faadd4872eacea`. Prior review: `a4df047f`, reviewing `a13543dc`. Scope: product enforcement R1/R2, not full metering/export acceptance. No delegates, product edits, deployment, enablement, or bead closure. Existing runtime/core and `release_tail` acceptance remain intact.

**Disposition:** R1 (`mjolnir-rurh.4.1`) remains P2 send-back. R2 (`mjolnir-rurh.4.2`) repair accepted. Parent `mjolnir-rurh.4` remains open; no stage acceptance.

## R1: lookup loses identity and generation across time

`enforce.rs:290–300` emits only owner account plus a truncated root hash. `charge` at lines 384–395 resolves that value against *current* live names and selects the sole matching name's first lease. `SessionHold::drop` removes an idle name at lines 500–513. Nothing in the handle identifies the original full root or its generation. A full digest in the current name table cannot recover information absent from the callback.

Independent deterministic probes against exact target modules reproduce:

1. **Collision without overlap:** force the existing test-only tag mask to zero; obtain A's handle; open and close A; open different same-owner B; reserve/commit 10 ingress bytes using old A's handle. B receives **10**, expected **0**. There was never simultaneous ambiguity to detect.
2. **Collision after overlap:** force the same mask; open A and B; retain B's handle; close B; reserve/commit 10 using B's old handle. A receives **10**, expected **0**. The shipped collision test instead uses A's handle after B closes, which hides this case because both handles are equal.
3. **Same-root generation reuse, no forced hash collision:** obtain A's handle; open/close A; open/close B and 64 distinct roots to replace A's book slot; verify A has no remembered slot; reopen A; reserve/commit 10 using the original handle. The new A generation receives **10**, expected **0**. A delayed reserve captures the replacement generation rather than preserving the old binding or falling back to retained accounting.

These are late **reservations**, not late settlement of an already-created receipt. Receipt generation capture still protects an existing receipt. It cannot repair choosing the wrong generation before creating that receipt. Owner quota/conservation remain intact; room attribution is incorrect. This is not a cross-owner identity bypass. Account lookup remains an internal mapping of a verified root, not a new trusted identity, and the book retains the full canonical 32-byte owner.

Both-live collision fallback does avoid crediting either room while ambiguity exists. It also discards full-root attribution for two admitted roots that fit the book. Same-root reopen without replacement intentionally routes an old handle into the current live binding (`enforce.rs:985–989`); that test is not evidence of stale-generation isolation. Neither low collision probability nor more passing transport tests establishes the required temporal identity property.

The prior pending interleaving is repaired: its shipped test passes with root ingress **10**, retained **0**. Held-cap/1,000-lookup/churn/reconnect tests pass. `handle` adds no pending name state; live names/leases are bounded by the 64-session cap, refusal occurs before inserting another name, and final hold drop removes the entry. Abandoned lookups leave no root entry. Owner admission can retain a bounded owner row, as explicitly designed; “no allocation” should mean no pending root allocation, not no owner admission. No new pending-state leak found.

**Required next work:** retain an unambiguous full-root/generation binding across stats mapping, setup admission, teardown, and delayed reserve, with bounded abandonment cleanup and no reuse while stale callbacks remain possible. Keep the passing original interleaving and add both temporal-collision cases and generation-replacement case as regression controls. A permanent collision marker alone does not address a collision whose second root arrives after all history of the first was removed, or same-root generation reuse.

If the proposed solution instead intentionally changes room attribution to “whatever unique room currently has this tag,” or collapses otherwise representable live roots, return to the parent for an explicit architecture/contract decision. The accepted carry design records full roots with slot generations; its capacity-collapse rule does not authorize hash-based identity substitution. The implementation's product-stage narrative is not approval to weaken that contract. No such decision is granted by this review.

## R2: accepted repair

Rust `admission.rs:113–121` and Elixir `quota.ex:107–116` consistently restrict owner-book pulls to `1..=4294967295`; the existing positive-number checks reject zero. Rust's boundary test accepts the maximum and starts the enforcer, and rejects the next value and u64 maximum. Elixir's boundary tests agree. An independent direct-construction probe sets pulls to `u32::MAX + 1`: `Enforcer::start` returns None and `Enforcement::from_limits` returns Closed. `mint_iroh` still ignores this cap; default off remains unchanged. No new R2 finding.

## Evidence and limits

Isolated local harness: **39 passed, 3 failed**. This is 38 shipped tests from the three exact modules, one independent direct-start overflow control, and the three independent attribution failures above. All shipped tests passed, including cap/churn, original pending interleaving, simultaneous collision fallback, and existing receipt-generation tests. Standalone actual Elixir Quota plus its shipped test file: **9 passed**. No heavy Framework job or live test was started.

The harness reuses the previous review's extracted accepted Permit/Receipt/Notice/issuer definitions and inert transport installation/session/setup stand-ins. It compiles complete target `admission.rs`, `owner_book.rs`, and `enforce.rs`, with review tests appended only to the temporary copy. It demonstrates accounting behavior, not transport integration. Initial probe compilation failed on a missing fixture `burst_ms` and an incorrect test method name; only the probe was corrected before the reported run.

Durable probe source: `review172ad773-probes.rs` beside this document. Harness and copied modules: `/var/folders/2n/bmf28cr51l7456rv53ckjv7m0000gn/T/mj-review-172ad773-tygvvry8`; final output: `/tmp/mj-review-172ad773-test.log`. Re-run with `cargo test --offline --manifest-path <harness>/Cargo.toml`. Target source prefixes were byte-checked against git. SHA-256:

- admission: `c8de0e3af04288e8c73a5b613297a4d72e29fe2594c4f579f3409f3351e6b979`
- owner_book: `a916a902ffcb26069fc92b03cb889af6f4b46b492ce56f984ff51f5bb61919b8`
- enforce: `54aef84dbfcae4eeed78c952b8f3800dededba7eb1733b4b93d27b79caaad55a`

Builder evidence records source manifest `124aa7109151f56fa0111ac37bfc0b01023571ffe08bfd1396a2f9b4624d6945`, 92 unit passes, 5 enforcement live passes plus closed/mixed/WebTransport/expiry tests, and 57 broader Elixir passes. This re-review could not independently inspect the runner or remote manifests: `ssh framework` failed with `connect to host 192.168.0.106 port 22: Operation timed out`. Those counts remain reported evidence, not independently rerun results. They do not cover the failing temporal probes.

The public-n0 `iroh_session_cap` intermittent failure remains the separately filed baseline issue `mjolnir-rurh.4.3`; it is not a new defect here and is not counted as a pass. A local deterministic endpoint fixture is a separate optional improvement. `owner_book.rs` (including `release_tail`) is byte-unchanged from the previously accepted version. Export/restart identity, full-stage acceptance, deployment, and issue closure remain outside this review.
