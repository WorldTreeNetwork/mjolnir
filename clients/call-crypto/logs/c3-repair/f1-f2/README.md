# Review 47dd4bcc F1–F4 repairs: receipts

Scope: F1–F4 only. The parent owns F5 (HEAD upgrade denial, `page/serve-built.mjs`, wire parity
test, 3dd984ed); those files are untouched here. Code commits: **0654bf5f** (F4, client),
**1b7619fb** (F2 ingest + F3 producer, client), **6a2c7d0d** (F1/F2 release, server); test fixes
**99e2ba21** (client) and **876020a5** (server). Paths in logs: `<repo>`, `<scratch>`, `<tmp>`, `<home>`.
Every log ends in the raw `rc=`.

## F1: a call-enabled build without an artifact stops before compile (`f1-f2/`)

`scripts/build-release.sh` takes these supported signals from runtime.exs, `CallPage.require_page!`
and check-page:
- `MJOLNIR_CALL_ORIGIN`
- `MJOLNIR_CALL_TLS_INGRESS_SOCKET`
- `MJOLNIR_REQUIRE_CALL_PAGE`

If any signal is set (anything except empty, or `0` for `MJOLNIR_REQUIRE_CALL_PAGE`) and
`MJOLNIR_CALL_ARTIFACT` is not, the build exits 1 before `mix compile`. The off build is
unchanged. `require_page!` is kept for enablement after packaging.

| receipt | what | rc |
|---|---|---|
| f1-red.log | new `CallEnabledWithoutArtifact` tests vs HEAD 3dd984ed build-release.sh: 3 signals + missing digest FAIL, off cases pass | 1 (4 run; failures=4: 3 signal subtests + missing digest) |
| f1-green.log | same tests, repaired script | 0 (4/4) |
| probe-report.{py,diff,log} | review probe.py, report-only (diff: asserts removed; stage called with the repaired CLI and the FABRICATED provenance's own digest) | off rc 0 compile reached; 3 signals rc 1, compile not reached |

## F2: the caller supplies the expected digest; provenance must carry the pins

- **`artifact.py stage <art> <dest> --expect-provenance-sha256 <hex> --repo <root>`.**
  - provenance.json must hash to the caller's digest. build-release takes it from
    `MJOLNIR_CALL_ARTIFACT_SHA256`, separately from the directory, and the producer prints it.
  - Provenance must match the exact schema and the pins in `scripts/producer-pins.json`: moq pin and
    lock, bun version/zip/binary, node version/binary, and the platform's dependency tree.
  - `install.tree` must be `pinned`. `recorded-unpinned` is refused, and so is any platform without
    a full production pin (today only darwin-aarch64 has one).
  - Provenance `sources_sha256` must equal both the manifest's value and the release tree's.
- **Private staging.** Stage writes a new tree (dirs 0700, files 0600) under a parent that the
  caller owns and that is not group/other writable. build-release first takes ownership of `priv/`,
  because `rsync -a` keeps the sender's uid.
- **Compile check.** build-release compares `artifact.py digest priv/call` before and after
  `mix compile` and refuses the release if the two differ.
- **Not claimed:** atomic no-follow ingest. Provenance, sums and the archive are read with
  lstat + O_NOFOLLOW + fstat identity. Ancestors are not walked beyond the immediate parent, and
  `CallPage.load` is unchanged (review: not a post-compile issue).

| receipt | what | rc |
|---|---|---|
| stage-green.log | `test_artifact.py` vs retained artifact (f3/retained-*): 23 run, 0 skipped; adds missing/wrong digest, re-summed provenance vs original digest, recorded-unpinned, 16 per-pin cases, the review's relabel probe, provenance symlink, symlinked dest parent, private modes | 0 |
| release-green.log | `test_build_release_call_page.py`, ARTIFACT_REV=6a2c7d0d: 13 run, 0 skipped; adds private staged tree, wrong digest, re-summed provenance, tree changed during compile | 0 |
| probe-report.log | fabricated provenance, caller handed its own digest: stage refused (`provenance.tools keys invalid`), check-page then finds no page | stage 1 |

Behavior change: a stale artifact is now refused at stage (provenance sources ≠ release tree)
before check-page's STALE line; 876020a5 lets the test accept either refusal.

## F3: one verified Node binary, a clean environment, snapshot helpers (`f3/`)

- **Pins:** read from the snapshot's `producer-pins.json`.
- **Node:** `NODE_BIN` (default: the node on PATH) is copied into the private tree. The copy must
  match `node_binary_sha256`, and only the copy ever runs. The bun binary is checked against its pin.
- **Environment:** install, build and every helper run under `env -i` with a bounded PATH (the
  verified node and bun, /usr/bin, /bin), a private HOME/TMPDIR and `LC_ALL=C`.
- **Helpers:** tree-receipt, artifact.py and check-page run from the archived MJOLNIR_REV.

Node binary pin `e033d704…` is the darwin-aarch64 v26.3.0 binary this producer already recorded.
It is a locally measured pin; there was no network check against nodejs.org. Other platforms have
no node/tree pin, so they can only record, and ingest refuses that.

| receipt | what | rc |
|---|---|---|
| red-pre-repair-producer.{sh,log} | 3dd984ed producer, dirty clone, same-version node wrapper on PATH, NODE_OPTIONS `--require`: produce OK; wrapper ran 9×, injection reached 8 node processes, working-copy tree-receipt/artifact.py ran | produce 0 (the gap) |
| accept/run.log + accept/P*.{log,rc}, S.* | `artifact.test.sh` at 876020a5: P0; P1/P2/P8 byte-identical; P2 dirty helpers not run; P3 bun zip, P4 wrong-version wrapper, **P7 same-version altered binary**, **P7b same-version wrapper**, P5 tampered cache, P6 existing out refused; **P8** NODE_OPTIONS/NODE_PATH/npm_config injection did not reach node; S 23/23 | 0, ALL OK |
| produce-retained.log, retained-* | artifact at 6a2c7d0d used by the stage/release suites; byte-identical to that run's P0 | 0 |

An earlier acceptance run at 6a2c7d0d was also ALL OK, but its P2 tree-receipt marker re-declared
`fs` and could not have parsed, so P2 there showed only that the bytes were identical. The first
red attempt showed the same parse failure. 99e2ba21 fixes the marker. Both the red log and accept/
above come from the fixed marker.

Build id stays **fac33f223f1a29a0e9ba** because it is content-derived. The archive and provenance
digests differ from R6's because the manifest sources and `mjolnir.rev` changed.

## F4: Worker/addModule arguments are bound to their hosted factory and base (`f4/`)

A **factory** is a top-level ``F = async p => p ? new URL(`<hosted>`, p).href : <import() fallback>``
whose base is its own parameter.

Accepted sites:
- `new Worker(await F(base))`
- `X.audioWorklet.addModule(await F(base))`
- `F(base).then(async u => … addModule(u) …)`

Conditions:
- `F` is unshadowed and never reassigned.
- `base` is a reference, not a literal or computed string.
- Each hosted file is loaded at exactly one site of its own kind.

Anything else is refused.

| receipt | what | rc |
|---|---|---|
| suite-red.log | new closure.test.mjs vs HEAD closure.mjs: 23 replacement mutants accepted | 1 (33 pass / 23 fail) |
| suite-green.log | repaired closure.mjs | 0 (56/56) |
| closure-probe-report.{mjs,diff}, closure-probe-old.log, closure-probe-new.log | review closure-probe.mjs (report-only diff) with HEAD's fixture: old closure `errors: []` for all five; new closure refuses all five, control `[]` | 0 / 0 |
| real-build.log | real frozen build (working tree) through finalize with the new check: build 0cf22836cd2b89820a5e, check-page OK | 0 |
| build-policy-test.log | `page/build.test.mjs` + `policy.test.mjs` on that build: 18/18 | 0 |
| real/F0..F8.{diff,log}, real/F*.HEAD.log | count-preserving replacements in the REAL raw app chunk (`$M`/`AA`/`BP` factories; diffs split on `;`), via finalize. New: F0 control OK, F1–F8 refused. HEAD closure: F1–F7 **accepted**, and F8 (extensionless hosted name) was already refused only by reachability | new 0/1…; HEAD 0 ×7, 1 (F8) |

Not claimed: a JavaScript sandbox. The binding is syntactic, over the bundle's forms. It does not
trace `TA.url` back to `new URL("./", import.meta.url)`; it only requires the base to be a
reference rather than a literal or computed string.
