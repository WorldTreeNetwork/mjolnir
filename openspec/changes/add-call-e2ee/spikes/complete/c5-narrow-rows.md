# C5 narrow rows: wrong kid, high unauthenticated group, shared-vector invocation (2026-12-02)

This is not the full C5 gate. The accepted bridge, C1 and owned reader are
unchanged; no bug was found. Test: `clients/call-crypto/c5-tamper.pinned.test.ts`.
Evidence: `logs/c5-tamper.log`.

## Rows

| Row | What it shows |
|---|---|
| T1 wrong kid, natural | kid is bound into the opaque path (`pathInfo`), so a kid-2 reader's C1 refuses the real kid-1 announcement as `invalid`. Zero connects, zero events, zero generations derived. |
| T2 wrong kid, relay-aliased | An adversarial relay serves the real kid-1 ciphertext under the kid-2 reader's own path and physical names. Manifest authentication fails (`probe_failed`) and the candidate is barred. There is no acceptance, snapshot, mirror, C1 track state or plaintext. After the bar lapses, the re-probe fails again on the **same** consuming generation (one binding), so spent opens are not reset. |
| T2 positive control | The identical aliasing with a **kid-1** reader is accepted and mirrors plaintext. T2's failure is due to the kid alone. |
| T3 high unauthenticated media group | A real group is relabelled to start 2^52; the nonce binds the real start. The result is `track_failed` with `Failure:authentication` and exactly one charged resubscribe. The mark never reaches 2^52, and the next real group is marked and mirrored (no `too_old`). |
| T4 high unauthenticated manifest group | The manifest track fails authentication. No snapshot is applied at 2^52, later real snapshots still apply, and the instance stays accepted. |

**Mutant** (scratch copy only): `OwnedGroup.read` passes off an
authentication failure as a frame, with a valid timestamp for the track.

| Row | Mutant outcome |
|---|---|
| T2 wrong kid | KILLED: never reaches `probe_failed` (reported as accepted) |
| T3 | KILLED: the mark advances to 2^52 |
| T4 | KILLED: the manifest failure is never observed |
| T1, T2 control | Unaffected by construction (no authentication failure path) |

A first mutant with an undefined timestamp did not kill T3: the bridge's
mirror-timestamp check refused the forged frame before the gate. It was
replaced by the faithful version above.

## Shared vectors

**JS (run, light).** The pinned `js/e2ee/src/vectors.test.ts` passed 7 tests
and 182 expects. It ran against the verified lock tree with
`drafts/moq-e2ee-01-wip.json` taken by
`git show 4a6f522:drafts/moq-e2ee-01-wip.json` (sha256 `b3327368…`), in the
staged layout `<root>/js/e2ee/src` plus `<root>/drafts`.

**Rust (prepared, not run; a Cargo build).** The suite embeds the same JSON
(`rs/moq-e2ee/src/tests.rs:41`). On a clean `git archive` of
`4a6f522483168ace392718d68b58a402533c897d`:
```
cargo test --locked -p moq-e2ee --lib tests::
```
It needs the heavy slot or an authorized build host.

**Browser (prepared, not run).** The same JSON and the pinned primitives run
in a page and are compared in Chromium and Firefox. This needs the browser
slot.

## Still open in C5

- Browser and Rust vector runs.
- Native relay interop on the product adapter.
- Bridge-level replay of an older group with current timestamps (covered by
  C1 tracker rows only).

## Maintained entrypoint (parent follow-up to review 7402276f)

`scripts/test.sh` now includes `c5-tamper.pinned.test.ts` and invokes
`scripts/test-vectors.sh`. The vector wrapper first verifies installed source
against the existing dependency lock, stages that verified e2ee source in the
upstream layout, and reads the JSON from the exact Git commit. It checks the
full reviewed SHA-256 before invoking Bun. It downloads nothing and changes
neither the installed dependency tree nor its lock. A missing pinned source
refuses before vector execution. This maintains the accepted JS evidence only;
Rust/browser vectors and the other full-C5 gates above remain open.
