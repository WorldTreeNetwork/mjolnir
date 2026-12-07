# C3 F4: artifact refresh at accepted source 16983248, and gate reconciliation

**Source.** 16983248 (the accepted scope repair 18c13cda, review `2026-12-07-f4-18c13cda-review.md`).
Since the previous artifact (138358a0), the source changes are `page/closure.mjs` and
`page/closure.test.mjs` only. `closure.mjs` is a hashed page source, so the artifact had to be
re-produced.

**Edits.** None. No source, test or tooling was edited for this refresh, and accepted behavior is
unchanged.

**Logs.** Paths are sanitized to `<repo>`, `<scratch>`, `<tmp>`, `<home>`. Every log ends in its
raw `rc=`.

## Receipts

| receipt | what | rc |
|---|---|---|
| `local-suites.log` | `closure.test.mjs` + `hosted-loaders.test.mjs` at 16983248: 171/171 (149 + 22) | 0 |
| `typecheck-page.log` | **Full guarded `typecheck-page.sh`**, every guard passing. The pinned moq repo has the commit; MOQ_ROOT js equals the pin (1028 files); bun.lock sha matches; `tsc --version` is 6.0.3; strict application config OK. `TSC` points at a cached TypeScript 6.0.3 run with `node …/bin/tsc`, so there was no `npx` and no download. This completes the step that 9f4443cf could only approximate (its moq repos lacked the pin) | 0 |
| `typecheck-compiler.log` | The two cached 6.0.3 package trees hash identically (`7079e476…`). **Missing guard:** the script checks the compiler only by its version string, not by a pinned digest. The tree hash is recorded here as evidence, not enforced | — |
| `producer/acceptance.log`, `producer/acceptance/*` | `artifact.test.sh` at HEAD 16983248. P0 build `6f148e2777fde335c73b`, provenance `322beef2…8474`. Identical bytes on: P1 (second produce), P2 (dirty tree and helpers; no marker), P8 (env injection never reached node). Refused: P3 bun zip, P4 node, P7/P7b altered/wrapper node, P5 tampered cache (tree pin), P6 existing out dir. S OK. `ALL OK` | 0 |
| `producer/produce.log`, `artifact-provenance.json`, `artifact-SHA256SUMS` | a separate retained produce (`MJOLNIR_REV=16983248…`) reproducing provenance `322beef2…`. Tar sha256 `c28b39ab…` | 0 |
| `producer/digest.log` | **Independent expected digest handoff.** The expected value is P0's report from the separate acceptance run; P1, P2 and P8 reported the same value. It equals a fresh sha256 of the retained `provenance.json` | — |
| `producer/stage.log` | `artifact.py stage … --expect-provenance-sha256 322beef2… --repo .`, then `check-page --require`: OK, sources `6fcc0d651808` | 0, 0 |
| `producer/stage-wrong-digest.log` | the same artifact with a wrong expected digest is refused | 1 |
| `producer/build-policy.log` | build + policy tests on the staged page: 18/18, 0 skipped | 0 |
| `producer/release-suite.log` | `ARTIFACT_REV=16983248… scripts/test_build_release_call_page.py`: 13 OK | 0 |
| `producer/stage-suite.log` | `test_artifact.py` over the artifact: 23 OK | 0 |
| `producer/targets.log` | **All three hosted targets.** Each is in the manifest and present, and named exactly once in the app chunk as `/call/assets/6f148e2777fde335c73b/<name>`. No placeholder is left and there is no base-relative hosted `new URL`. Each file's sha256 (`b9973e7e…`, `ed626331…`, `cee73a7f…`) equals the local normalized raw build's | — |
| `producer/vs-previous-artifact.log` | **Served bytes are unchanged versus the 138358a0 artifact.** Every staged file is identical except `manifest.json`, whose only difference is `sources_sha256`. Provenance differs only in rev, tree, `sources_sha256`, `manifest_sha256` and tar sha. So the build id stays `6f148e27…`, as expected for a change confined to the checker | — |

Policy is unchanged: no diff to `security-headers.json` / `policy.mjs` since 138358a0, and the
staged `security-headers.json` equals the repo copy.

## Typecheck, recorded accurately

- **What passes.** The full guarded `typecheck-page.sh` at 16983248, using a cached tsc 6.0.3 with
  no download. Its config is strict and covers `page/{app,boot,call-session,ports,video-player}.ts`
  plus the moq `worklet.d.ts`, `vite/client.d.ts` and `@types/audioworklet`.
- **What it does not cover.** `vite.config.ts` and `hosted-loaders.mjs`. The 9f4443cf observations
  stand: TS7016 for the untyped helper (new), and TS2769 on the vite config (pre-existing). The
  helper is covered by its 22 unit guards and by the real pipeline, **not** by tsc.
- **Vite is not tsc.** The Vite build type-strips and does not typecheck.

## Gate reconciliation (current, after this refresh)

| gate | state | evidence |
|---|---|---|
| F1–F3, F5 (artifact custody, producer, stage, wire parity) | accepted 0b5bcb53, frozen | earlier receipts; this refresh reuses them unchanged |
| F4 loader normalization + closure scope | accepted (a4f4c539 architecture; 18c13cda scope; review 16983248) | f4-normalized/, f4-binding/, f4-static-scope/, f4-block-functions/ |
| Artifact at accepted source | **refreshed here**: build `6f148e27…`, provenance `322beef2…` | this directory |
| Page typecheck | guarded script passes; helper/config coverage missing; no compiler digest guard | above |
| Ingress controller (Bandit Unix listener, normalization) | accepted earlier, macOS-local | ingress-controller/, ingress-normalization/ |
| Linux distinct-identity custody | **open**; harness prepared, not run | R2 in `proposal-2026-12-07-c3-runtime-packet.md` (numeric setpriv identities, no account changes) |
| Real Worker/AudioWorklet execution under served policy | **open** | proposed R1 (normal trust attempted first; instrumented-realm execution observation) |
| Real gateway TLS → Bandit | **open; integration evidence owed**, harness prepared, not run. ~~blocked: gateway has no `unix:` backend or `require_tls`~~ (**stale, corrected**: interface landed bafaf4aa, repaired 41f27f46 + 6c2c5b80, accepted 5c0ab311) | R3 |
| C4/I1, native/media compatibility, activation/deploy, whole C3 | open | unchanged |

**Correction (later 2026-12-07).** The R3 "blocked" row above was wrong when it was committed in
1bc47fb8. A search truncated by `head` hid the gateway's unix/TLS code. The corrected packet
lists every stale claim in its §0. The original wording is kept above, struck through.

## Limits retained

- **F2 custody.** Trust rests on the caller supplying the expected digest separately. The builder
  and the release workspace are trusted custody. Ingest is not an atomic no-follow operation.
- **Platform.** Tool pins were measured on Darwin only. This artifact is darwin-aarch64 provenance.
- **No runtime acceptance.** There is no browser, Linux or gateway runtime acceptance yet.
- **History is preserved.** All historical failures and send-backs stay recorded where they are;
  nothing here supersedes them.
