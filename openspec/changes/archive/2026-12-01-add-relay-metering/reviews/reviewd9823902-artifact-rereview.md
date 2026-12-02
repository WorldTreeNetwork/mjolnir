# Narrow artifact re-review

> **Verdict:** send-back; not ready for parent activation.
> **Target:** d982390273b81cb0a868c8678cc7bd69961895a7.
> **Prior:** 9b766745 / reviewde383dba-artifact-rereview.md.
> **Reader:** fresh user-designated review sub-agent, gpt-6-astra.

Only R2 and R4 were reconsidered. R1 and R3 remain accepted at their existing scope. Keep mjolnir-rurh.4 open. No production source, pin, closure, deployment, or owner_book activation follows from this review.

## R2 — source identity is still not enforced on consumed bytes

The committed consumer.lock hashes to 449efdac5ac45397673ec036ab21a30cd88d659f93306bcc3af21ecc580803bd. The scripts now use that lock with --locked and enforce its hash. consumer-graph.json contains 580 resolved package identities and 27 selected rows, including the nineteen redirected moq packages. This repairs the lock/resolution portion of the prior finding.

The remaining source check is not a check of the files Cargo consumes. consumer-graph.sh checks moq with git write-tree (the index), and relay/vendor with HEAD subtree identities. It then reads moq working files and copies relay/vendor working files. iroh-loopback.sh and wt-compile.sh use the same mismatch. An unstaged Rust edit, staged relay/vendor edit, or relevant untracked file can therefore be consumed under the unchanged declared identity. --locked does not detect Rust source edits.

Lightweight reproduction: construct c107fb07 using reproduce.sh --with-repair; append a comment to rs/moq-net/src/lib.rs without staging. git diff --name-only reports that file, but git write-tree still returns c107fb07d1067171991b71d53f2314f30e8e168c. The executable moq assertion still passes. This probe changed only a fresh temporary clone.

There is also a concrete normalization hole. consumer-graph.sh identifies the vendor by the substring vendor/moq-webrtc and the consumer by mjolnir_relay path text, rather than checking their resolved locations beneath the supplied scratch directory. The Python normalizer receives shift but never uses it to constrain these paths. In a synthetic metadata probe using the committed 580 identities, replacing only the vendor and consumer manifest/id paths with /foreign/vendor/moq-webrtc and /foreign/mjolnir_relay returned status 0 and produced a JSON record exactly equal to the committed consumer-graph.json. Versions and ID suffixes are retained; this finding concerns erased foreign locations, not a demonstrated erased version.

Minimum repair: verify or materialize the actual declared source trees before copying/building, including refusal of source-affecting unstaged/untracked inputs; compare copied contents where appropriate. Resolve vendor and consumer paths against their exact expected scratch roots before normalization. Use root-relative normalization for moq IDs as well, rather than the first /rs/ substring. Add small negative checks for source drift and foreign path substitution. No dependency upgrade or behavioral matrix rerun is requested.

## R4 — writer and WT compile addressed; end-report lifetime is not tested

Independently reconstructed the repair tree c107fb07 and the stripped-runtime test tree d4bde7f9b6b8b0955b5f38afc92783900cbf8493 in fresh --no-local clones of a local repository at public base 4a6f522483168ace392718d68b58a402533c897d. Both reproduce.sh invocations returned 0 with their exact expected trees. This was a local clean apply, not a fresh network acquisition. runtime-r4.patch hashes to 685b1bc93eebf5c149b3764916dacf25af6b8bbd0a4998441c303925d27088bc. Its additions are under cfg(test); removed global proof controls are not restored.

The writer regression uses the actual coding::Writer, a scripted SinkSend, a 32-byte frame, poll_write, and actual drop. It asserts reserved/settled/released/debt as 32/0/0/32 when unacknowledged and 32/32/0/0 when acknowledged, plus conservation. This addresses the requested focused writer coverage.

The setup_hold_lasts_through_the_end_report test calls actual supervise, but its first false assertion occurs before LiveHold is even constructed. Its only subsequent observation is after supervise returns. Moving drop(hold) before reported.await in supervise would still satisfy both assertions and the owner Refused assertion. Thus it does not distinguish the required lifetime from early release. The current runtime source correctly orders reported.await before drop(hold); the remaining defect is in regression coverage, not an observed runtime ordering bug.

Minimum repair: use a test-local end-report responder/handshake to leave reporting observably pending, assert the constructed hold is still alive at that point, then complete the report and assert exactly one drop. The check must fail if drop(hold) moves before reported.await. Do not restore the removed global report hook or proof controls.

Builder-reported commands/results, not rerun by this reviewer:

- d4bde7f9: moq-net lib writer test, --offline --locked --features async, WRITER_STATUS=0, 2026-12-01 17:23:12Z–17:23:23Z.
- d4bde7f9: moq-relay lib hold test, --offline --locked and no extra feature, HOLD_STATUS=0, 17:23:23Z–17:24:42Z. Passing does not resolve the observation gap above.
- c107fb07 consumer: datagram_compose --offline --locked --no-run --features spike-fixture, WT_STATUS=0, 17:27:41Z–17:29:01Z; fixture 726670e0, adapter 3ce7069d, consumer lock 449efdac. This addresses the previously missing retained WT compile record; it is not a behavioral run.

## Iroh log provenance qualification

The success file now agrees with the earlier de383dba prose: 16:59:22Z–17:00:54Z, one pass in 11.70s, binary ca487e444c82cade, mapped account 1 on rows 2/3, slots 5/3, and the untracked dialer row. It is no longer the failed run mislabeled as success.

However, the original host file is reported removed. No retained capture provenance establishes that the newly committed 770-line file is the original raw tee. Comparison with the failed log shows shared compiler diagnostics and changed construction/result sections; that is compatible with either a real second run or reconstruction and cannot authenticate raw capture. The earlier review had only a reported success, not a retained raw success file.

For this review, classify loopback-2026-12-01-ok.log as an **unverified reconstructed summary of the previously reported pass**, not authenticated raw execution evidence. This qualification supersedes the raw/tee claims in artifact.md and loopback-untracked.md for acceptance purposes. It is not a finding that the earlier pass failed, nor proof of deliberate fabrication. Minimum documentation repair: label the stored file and its references as reconstructed unless an independently retained original capture can establish provenance. No Iroh rerun or reopening of accepted R3 is requested.

## Verification boundary

Local checks only: clean patch application and tree assertions, patch/lock hashes, shell syntax, source inspection, the unstaged-source counterexample, and execution of the graph's Python normalizer against synthetic metadata. No cargo build/test, remote command, full metadata resolution, finite proof matrix repeat, source/pin change, or sub-agent was used. Existing untracked work and stashes are preserved. Remaining work is tracked by the additive review comment on the existing open bead.
