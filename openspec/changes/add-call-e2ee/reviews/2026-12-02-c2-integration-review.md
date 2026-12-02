# C2 narrow integration review — exact 774a041e

> **ADVISE:** send-back
> **READER:** Codex / gpt-6-astra, fresh user-appointed review sub-agent
> **SPAWN:** user-appointed reader session; no delegation
> **CONTRACT:** 774a041e53cb621327b1100df5e2ebcd477c56ae
> **FOLLOW-UP:** mjolnir-rurh.9.7; no parent closure or source edits

The lite-06 protocol proof succeeds, but the new error handling and test shim
need the narrow repairs below. Acceptance of prior C2 code at 52620b58 / review
5d6cde70 is not reopened. No browser/native/I2/C5 acceptance follows.

## Findings

**R1 — P1: group-error handling strands the plaintext mirror group.**
`clients/call-crypto/bridge.ts:1026–1034` emits `group_ended` and closes only the
owned input group. It never finishes/aborts/removes the matching mirror producer,
unlike the clean-end path immediately above it. After one delivered frame, a
real typed `Net.Error.Stream(StreamCode.Old)` leaves the local consumer's next
`readFrame()` pending despite the reported end. Generic transport, plain forged
`Error("remote error: 52")`, `Failure("oversize")`, and `Failure("exhausted")`
take that same branch. The adjacent probe asserts these observations using the
real publisher/decrypt/mirror and injecting the error at the OwnedGroup boundary
after one actual decrypted frame. This is error-classification/cleanup evidence,
not an actual exhaustion-budget or network-disconnect simulation.

Do not charge Old to the authentication budget. Settle the mirror consistently
with its retained replay mark, and explicitly classify terminal/nonterminal
outcomes. In particular, exhausted key state is permanent for that generation;
a group-end report alone is not an unavailable/rekey state and leaves the track
admitted to receive further groups against the spent key. Preserve bounded work
and a useful report/cleanup path for exhausted, oversize, generic and connection
errors without converting all of them into authentication retries. The pinned
library exposes `Error.Stream` and `StreamCode.Old` (error.ts:178–190), so use its
type/code where a distinction is needed. Authentication classification already
uses `Failure` plus code correctly: a typed authentication failure whose message
is changed to `remote error: 52` still charges; plain Error text does not.

**R2 — P2: conversion overflow is treated as a group ending.**
`bridge.ts:456–464,1009` calls checked `Timestamp.as`, but does not catch its
RangeError at the frame conversion boundary. A valid first ciphertext whose
unauthenticated transport timestamp is `MAX_SAFE_INTEGER` seconds cannot be
placed on the authenticated 1,000,000 scale. It emits `group_ended` and discards
the following valid frame in the same group. This contradicts c2-finding.md's
stated `frame_refused: timestamp` outcome. The independent real-decrypt probe
observes no replay mark; the corresponding unscaled-to-timed refusal correctly
continues and marks authenticated index 1. Refuse overflow before the gate as a
frame refusal, preserving group identity, index, and subsequent valid frames.
There is no unsafe overflow delivery in the reviewed code; the defect is the
scope of refusal and the misleading end report, plus R1 if prior frames exist.

**R3 — P2: Bun signal shim changes in-flight abort semantics.**
`clients/call-crypto/test-writable-signal.ts:18–23` aborts its controller only in
the underlying sink's `abort` callback. That callback waits for an in-flight
write to settle. A write waiting for the signal therefore never wakes. The
pinned mock specifically uses this signal to release a backpressured write
(`net/src/mock.ts:128–139`). The adjacent signal probe produces:

- Node 26.3.0 native: `aborted: true`, abort `settled`.
- Bun 1.3.14 shim: `aborted: false`, abort `pending` after 80 ms.

Repair the test-only compatibility behavior or run these tests on a runtime
with native support. Add a held-write abort control before treating teardown or
impairment behavior as equivalent. Do not change product pins or mock protocol
semantics to make the test green. This does not invalidate the observed L1
metadata/plaintext result; it limits the harness's lifecycle evidence.

## Independent validation and accepted scope

Pinned-deps verify passed (1,379 files, moq 4a6f522). The local suite passed
Node 124/124, Bun 171/171 and TypeScript 6.0.3 strict. For exact-source probes,
`git archive 774a041e clients/call-crypto` was unpacked into /tmp and linked to
verified dependencies; concurrent author files were not included.

The exact-source lite session suite passed all four tests. In a second temporary
copy with only bridge.ts replaced by accepted 52620b58, L1 failed delivery and
L2b failed `data charged`; L3 passed. L2a was deliberately excluded from the red
run because its diagnostic getter did not exist before this change.

L1 runs actual EncryptBridge → pinned accept/connect → DecryptBridge. The
negotiated lite-06 codec reports wire TRACK_INFO 1000 against authenticated null;
only the timescale difference is reported; the mirror stays null and receives
three same-group frames. L2a observes manifest-derived windows 0 and 120, and
lite-07 has no timescale mismatch. The session transport is the pinned in-memory
pair, not QUIC/WebTransport or a relay process.

The normalization takes place before the replay gate. Null mapping uses the
exact authenticated bigint group key, not a converted numeric key. Timed mapping
uses the pinned checked conversion; unscaled-to-timed is refused. C1 continues
to receive the original authenticated group and index, not a timestamp-derived
or renumbered authentication index. The probe's valid conversion control retains
mark group 10000/index 1. Timestamp precision remains the pin's documented
number/fraction-and-track-rounding model; this is not a new exact-rational claim.

L2b currently asserts only zero resubs/no track_failed. Its logged Old outcomes
are real in the reproduced run, but the test does not assert an actual typed Old
observation or mirror completion. Strengthen it so a missing expiry cannot pass
vacuously, and include a frame delivered before expiry to cover R1.

The observed superseded-group expiry occurs before the reader's 120 ms window
can see the older frame. This establishes policy configuration, not 120 ms
real-network delivery availability. Leave the parent's window selection
unchanged until the separately owned impairment experiment supplies evidence.
No full browser/native/I2/C5 work, deployment, source fix, bead closure, or
subagent was performed. Concurrent native/C5 files and stashes were preserved.

Evidence: adjacent `2026-12-02-c2-integration-probe.ts`, its `.log`,
`2026-12-02-c2-signal-probe.mjs`, and `2026-12-02-c2-integration-validation.log`.
