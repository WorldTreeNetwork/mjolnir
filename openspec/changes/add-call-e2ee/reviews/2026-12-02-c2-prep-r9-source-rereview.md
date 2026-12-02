# C2/I2 .9.9 narrow source re-review

## Fresh R3 check — 2026-12-02, bc2d3ee8 versus dda7d554

**Verdict: minimal SEND-BACK for one remaining readiness deadline race.**
The prior R1/R2 source acceptance below is preserved. The earlier R3 cleanup
and premature-server-exit findings are repaired at source-review depth, but
the readiness bound still has a zero-timeout edge. Keep .9.9 open; this is not
yet source-ready for the bounded compiler gates.

### Remaining R3a edge (P1): zero remaining time disables both curl timeouts

At `clients/call-crypto/browser/lib.sh:43`, the loop tests `SECONDS` before
`alive` runs (including a command substitution and `cat`). At line 45 it
reads the clock again. If the clock reaches `deadline` between these reads,
`remaining=0`, and the upper-only clamp retains `attempt=0`. The resulting
`curl --connect-timeout 0 --max-time 0` has no request deadline. A stalled
HTTP peer can therefore hold the runner indefinitely, just as before R3a.
A scheduler delay or the ordinary integer-second boundary can produce this
interleaving; it does not require a malicious server to influence the clock.

Independent reproduction: the review-only Python probe sources the unchanged
library and uses a Bash DEBUG trap to set `SECONDS=deadline` immediately
before the remaining-time calculation. This is a **deterministically injected
clock boundary**, not a claim that the race occurred naturally in this run.
The peer is a real local TCP listener which accepts and sends nothing; curl
is real and unmodified. The trace records both timeout arguments as zero,
one connection is accepted, and the four-second watchdog is required. Only
the probe's newly created process group is killed.

**Minimal repair:** after computing remaining, break out if it is nonpositive,
then cap a strictly positive attempt at one second. Add a boundary regression
ensuring no curl invocation receives zero, and rerun the three lifecycle
cases. No R1/R2 redesign or broader lifecycle rewrite is requested.

### Independent passing evidence and scope

- `python3 clients/call-crypto/browser/lifecycle.test.py -v`: **3/3 pass**
  (real stalled TCP peer, TERM-ignoring child preserving exit 17, and server
  exit 0 after mocked readiness rejected before requested teardown).
- Additional cleanup probe: **two** real TERM-ignoring owned children,
  original exit **17**, shell returned in **2.726 s**; both child PIDs were
  absent **before** the reviewer's final safety cleanup. This checks that a
  watchdog does not hide surviving children and that grace is shared.
- Selected existing runner probes in a scratch copy: **3/3 pass** — honest
  exit 0, early fixture crash exit 1, fixture status 3 rejected with runner
  exit 1. These use mocked Playwright/fixture boundaries, not a browser.
  The shared node_modules symlink is untouched. The builder's eleven passes
  remain recorded history, not represented as eleven fresh review passes.
- `bash -n clients/call-crypto/browser/lib.sh`: pass. Inspection confirms
  saved failure status, cleanup-local `set +e`, shared TERM/KILL deadlines,
  no wait on still-live children, and removal from OWNED after normal reap.
  `stop_owned ... term` checks liveness and TERM success at the boundary;
  `wait_page` rechecks liveness after a matching response.

Reproduction and output: `2026-12-02-c2-prep-r3-review-probe.py` and
`2026-12-02-c2-prep-r3-review-probe.log` beside this report. The script succeeds
when it reproduces the remaining defect; its zero exit is **not** acceptance.
The empty readiness-file and early errexit cleanup draft failures remain in
`spikes/complete/c2-normal-trust-i2-prep.md` as development history.

Rust remains uncompiled. No local carry materialization was required for
this shell review. Host-local locked closure and the bounded compiler gates
remain future requirements, followed by separately authorized execution.
No Framework access, real browser, build, source repair, subagent, deployment,
or issue/change closure was performed. Grok's CI slot and unrelated work are
preserved. Changes elsewhere in the commit range were not re-reviewed.

---

## Prior review (preserved)

**Verdict: finite SEND-BACK on remaining R3 process-boundary defects.**
Reviewed `c8b09293` plus `872b3afa` against the findings recorded at
`c8de554b` in `2026-12-02-c2-prep-source-review.md`. R1's fixture source
repair and R2's codec repair are sound at source-review depth, with the
verification limits below. This does not accept normal-trust C2, I2, or full
media coverage. No source repairs, compilation, Framework access, browsers,
deployment, subagents, or issue/change closure were performed.

Read root/OpenSpec AGENTS, bd prime, .9.9, both fixture manifests and locks,
fixture README/gate/closure records, builder log, native codec/task/result
code, common.rs, complete_cross, and browser driver/helpers/runners. The
explicit user review/report grant controls this pass; the proposal's older
PENDING banner is not treated as an implementation grant.

## Remaining findings

### R3a — startup/failure cleanup can hold the run indefinitely (P1)

`clients/call-crypto/browser/lib.sh:41` calls `curl -sf` with no connect or
total request timeout. The loop's iteration count does not bound a single
curl invocation. A peer accepting a connection and never returning a response
holds `wait_page ... 60` indefinitely, while the relay/fixture remains alive.
The same problem applies to both runners.

`lib.sh:62-70` makes failure cleanup unbounded: `reap_owned` sends TERM and
then waits with no deadline or KILL fallback. A child that ignores TERM or
hangs while handling it prevents an already-failed runner from exiting.
The bounded `stop_owned` implementation does not cover these early EXIT paths.

Independent mocked-boundary evidence in `2026-12-02-c2-prep-r9-review-probe.log`:

- Calling the actual `wait_page` with a one-second bound and stalled mock
  curl still had not returned after the reviewer's three-second watchdog.
- An intentional setup failure with a live owned TERM-ignoring child printed
  FAIL but did not exit; the same watchdog was required to terminate it.

The watchdog killed only each probe's own new process group. These probes
exercise shell lifecycle behavior, not network/media performance.

**Finite repair:** bound each HTTP attempt within an overall readiness
deadline; give EXIT cleanup a bounded TERM grace period, escalate only owned
live children to KILL, and reap them while preserving the original failure
status. Add negatives for a nonresponding page peer and TERM-resistant child.

### R3b — an already-dead page server can be counted as clean shutdown (P2)

`lib.sh:52-57` ignores a failed TERM and accepts the child's earlier exit 0
(also an earlier 143). Neither runner checks Vite liveness after the driver
before `stop_owned vite term ...`. Thus a page server can die after its one
readiness response and still satisfy the wrapper's successful-exit contract.
For C2, already-loaded pages can continue on their relay connections without
Vite, so driver success does not itself prove server liveness.

The independent helper probe starts an owned server stand-in which exits 0,
confirms `alive vite` is false, then calls the actual `stop_owned vite term 1`.
It prints `vite exit 0` and returns **0**. This is a helper-level reproduction;
no actual browser or full media-run failure is claimed.

**Finite repair:** distinguish an observed premature child exit from an exit
caused by requested teardown; require the server alive at the shutdown
boundary and fail on its earlier termination. Add a post-readiness server-exit
negative, including status 0, to the mocked runner coverage.

## R1 — fixture closure source repair

Both workspace roots explicitly patch the shared MoQ crates to the reviewed
carry `205fc771098e7e2a73aac400d9466a9f7c6adf61`. The tables include
`kio-macros`, `qmux`, `moq-e2ee`; the native-media spike also includes
`moq-audio` and `moq-video`. WebRTC points to `native/vendor/moq-webrtc`.
Independent TOML inspection finds **zero git-source MoQ entries in either
lock**. Harness registry versions are unchanged; the spike adds the documented
21 registry identities and removes none. Product pins are unchanged.

The recorded full locked/offline resolve results show 631 selected packages
for harness and 771 for spike/native-media, exactly one intended identity for
each present shared crate and vendored WebRTC, and iroh-live
`747b1bd0567d2f6b019a89633c04e6561ccac460`. Both manifest and lock SHA-256
values independently match their recorded JSON. The runtime/successor patch
hashes independently match `0c1ed479...` and `2551387c...`. The README gives
the materialization recipe, withdraws the invalid git-archive recipe, and
correctly excludes the old build-running/git-pin harness script from this gate.

`inspect-closure.py` uses locked/offline full metadata and selected resolve
nodes, checks duplicate/source identities, rejects git MoQ, checks the carry
index tree and the six API symbols consumed by enforce.rs. Its tree check is
not a replacement for the materializer's clean/consumed-file verification;
run that recipe before using the gate on the compiler host.

**Independent metadata limit:** this review checkout has no
`native/.moq-carry`. Both gate attempts stop at metadata exit 101, missing
`native/.moq-carry/rs/hang/Cargo.toml`; no lock was relaxed or changed. The
successful 631/771 results remain **builder-reported scratch-mirror evidence**,
not relabelled as this review's rerun. Materialization and successful locked
metadata remain prerequisites at the host used for the bounded compiler gates.

The builder log reports the parent-approved fetch downloaded exactly
`safe_arch 1.2.0`, cache count 2613 to 2614, with spike lock unchanged at
`5670baa589a720a17971596cca10e85b8d1cd7021497ed93e1363adf3fe16714`.
Independently, the cached crate's SHA-256 equals the locked checksum
`42c6efa15875e6ecb39ca61fb0b0c1a40b84fac5a5ffe71eef7d1000c8eb3f5f`, and
`c8b09293..872b3afa` changes no lock. No fetch was repeated; the historical
download count is attributed to the builder's log.

## R2 — emitted codec and owned catalog task

`Playback.codecs` is now separate from semantic `manifest` names. The
post-playback assignment touches only `manifest`; `playback_json` serializes
both, and complete_cross uses it for the successful native result. The codec
comes from decrypted catalog plaintext using the same credential/epoch as
playback, not from the requested CODEC environment value.

The catalog task has an AbortOnDrop owner covering normal return, playback
error, and outer timeout/cancellation. It scans at most 32 groups, returns
explicit subscribe/group/frame/parse/no-codec errors, and is awaited for at
most ten seconds after playback; timeout requests abort. Join failure is
reported. The cross fixture additionally bounds read_and_play to 60 seconds.
The source tests cover extraction, malformed/no-codec catalogs, serialized
names plus codecs, error propagation and timeout cancellation. **None of these
Rust tests has been compiled or run in this review.** This is source readiness,
not proof that the selected media APIs compile or emit/decode frames.

## R3 repairs that now work, and checks performed

Fresh mode-0700 run directories and random nonces replace reused evidence
paths. Admission carries the run nonce. Certificate, admission and native JSON
publication use partial-file rename; certificate publication failures are
fatal. The driver compares exact run ID, publisher path and epoch before
accepting integral decoded frame count and a nonempty emitted-codec list.
Missing/malformed/error/foreign/stale evidence fails closed.

Independent Node tests pass **6/6**. The actual `i2-cross.sh` and `drive.mjs`
with mocked fixture/page-server/Playwright boundaries pass the supplied
**11/11** probes: honest, stale nonce, foreign path, missing codec, partial JSON,
missing result, early fixture crash, bad fixture exit, foreign admission,
wrong page, and occupied port. Copies in scratch preserve the shared checkout's
node_modules link. The added reviewer probes expose R3a/R3b above.

The earlier `2026-12-02-c2-prep-result-probe.py` now observes driver exit 1
at the missing nonce. Its historical assertion expecting the vulnerable exit 0
raises AssertionError. That is expected rejection of the old repro; it is not
a passing modern regression suite or an additional source defect. The 11-row
suite tests path/nonce checks with a valid modern boundary setup.

Firefox no longer supplies `ignoreHTTPSErrors`; normal mode remains pinned
serverCertificateHashes with no fallback bypass flags. The separate native
`tls.insecure=true` hop is explicitly documented and is not browser-trust
evidence. Accepted bridge.ts, reader-policy.ts, owned-reader.ts and manifest.ts
are byte-identical from `c1361949` to the reviewed head. The corrected history
that the earlier Firefox attempt omitted the hash is preserved.

Handoff: keep .9.9 open for the two finite R3 repairs. R1/R2 do not require
another redesign; host-local locked closure and the parent's bounded compiler
gates are still required before execution. No claim here covers normal-trust
C2, Firefox-to-native I2, real devices, impairment, full C5, or full media
acceptance. C5 and Grok/CI lanes, unrelated artifacts and stashes are preserved.
