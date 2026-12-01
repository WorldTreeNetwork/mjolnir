# Final narrow artifact check

> **Verdict:** send-back; artifact not ready for parent activation.
> **Target:** a6bf507e47eeaf743e55593341bf2fa124bd9082.
> **Prior:** 932f52c6 / reviewd9823902-artifact-rereview.md.
> **Reader:** fresh user-designated review sub-agent, gpt-6-astra.

Only R2 source/path identity and R4 held reporting were reviewed. R1, R3, writer coverage, and retained WT compile remain accepted at their existing scope. R4 and path normalization are now addressed. One R2 materialization repair remains. Keep mjolnir-rurh.4 open. This review does not authorize parent activation, owner_book, source/pin changes, closure, or deployment.

## R2 — declared trees cannot pass the materialization verifier

**Blocking:** `carry/source-gate.sh:74–81` treats every Git blob as a regular file. The declared moq tree contains mode `120000` at `.agents/skills`, with link text `../.claude/skills` (blob `454b8427cd757f30dc7fdb9a325d19c399770417`). `git archive` preserves that link, but `test -f` rejects it. Independently invoking `materialize_tree` on cleanly reconstructed repair tree `c107fb07d1067171991b71d53f2314f30e8e168c` and R4 test tree `521dc9d8a04ad5d71f848c66769f23b06fdfc9a9` returned **1**, both with `materialized tree missing .agents/skills`. This is an actual declared-tree failure, not hypothetical hostile input. The three recipes invoke this gate under `set -e` before Cargo, so their new path cannot reach metadata, loopback, or WT compile on those inputs.

The verifier also reads but never validates `mode`, and its extra-entry scan only sees regular files. Independent tiny-fixture probes: materialize a tracked executable `run.sh`; remove its executable bit; `verify_tree` returns **0**. Add an untracked symlink in that destination; verification still returns **0**. Changing the tracked file's bytes returns **1**, as intended. A symlink to a regular file would be hashed through its referent, rather than hashing the Git symlink blob (the link text). These are verifier gaps; no production source corruption is claimed.

Minimum repair: verify entry type and Git executable mode, hash symlink text without dereferencing, and include symlinks in the exact destination-entry comparison. Preserve the existing tracked symlink; do not change the declared tree to remove it. Add an actual declared-tree materialization success check plus focused mode/link and changed-blob negatives. Handle unsupported tree entry types explicitly. Keep source/index/HEAD refusal behavior and materialization from immutable Git objects.

The supplied `source-gate-checks.sh` independently returned `SOURCE_GATE_CHECKS=0` and `GRAPH_PATH_CHECKS=0`. Its positive source fixture contains only one ordinary Rust file, so it misses the real-tree failure and mode/link gaps. Its dirty checks correctly refuse unstaged moq Rust, staged vendor/relay changes, and untracked moq source. Archive materialization excludes ignored working files instead of consuming them. An initial call against this shared checkout correctly refused its pre-existing untracked vendor target files; those files were preserved.

## R2 path normalization — addressed

The new normalizer resolves locations against the supplied roots and uses root-relative moq identities. Independently reconstructed synthetic metadata from all **580** accepted resolved identities: the new output preserves every field of the accepted graph except its explanatory `note`, including all **27** selected rows and lock `449efdac5ac45397673ec036ab21a30cd88d659f93306bcc3af21ecc580803bd`. The supplied moq root contained `/rs/`; no first-substring truncation occurred.

Separate probes changed manifest paths and package IDs for each of `moq-webrtc`, `mjolnir-relay`, and `hang` to foreign locations: all six refused. The shipped self-check changes the vendor package in both foreign cases, so it does not independently exercise a foreign consumer; the additional review probe does. No new metadata resolution is required solely for this normalization change. Repairing the source verifier does not itself require reopening the accepted locked graph.

## R4 — held end-report coverage addressed

`runtime-r4-test.patch` SHA-256 is exactly `944cf6e5ef8dfaf4142477067d8b11e9ea80590d1e6c44027181e80fef2e8674`. Fresh local `--no-local` clones at public base `4a6f522483168ace392718d68b58a402533c897d`, followed by `reproduce.sh --with-r4-test`, clean-applied to exact tree `521dc9d8a04ad5d71f848c66769f23b06fdfc9a9`. A separate `--with-repair` clean apply reproduced `c107fb07`. These used a local repository, not a new network fetch.

The new helper and test remain within `cfg(test)`. The responder consumes the actual end-report body before waiting for acknowledgment permission. Only after constructing and passing `LiveHold` into actual `supervise` does the test observe the end body, assert zero drops and unfinished supervision, release the acknowledgment, await completion, and assert exactly one drop. The production ordering remains `reported.await` then `drop(hold)`. No global report hook is restored.

Builder-reported, not independently rerun: moving `drop(hold)` before `reported.await` failed with left 1/right 0 (`RED_STATUS=101`, 17:56:08Z–17:56:20Z); restoring exact tree `521dc9d8` passed (`HOLD_STATUS=0`, 17:56:20Z–17:56:26Z), 2026-12-01. Source inspection supports that discrimination. This resolves the prior observation gap.

## Evidence and handoff

The Iroh success references now correctly call the stored file an unverified reconstructed summary, not authenticated raw tee evidence. No reopening of R3 is needed.

Local checks: exact patch and lock hashes, two clean applies/tree assertions, shell syntax, supplied negative suite, actual-tree materialization failures, mode/link/blob probes, and graph normalization preservation/foreign-path probes. No Cargo build/test, remote execution, fresh metadata run, or sub-agent. Only this review and an additive bead comment are changed; unrelated files and stashes are preserved.

Next: repair and locally verify R2 materialization, then obtain the narrow artifact recheck. Parent activation remains a separate explicit decision after artifact readiness; this verdict grants none.
