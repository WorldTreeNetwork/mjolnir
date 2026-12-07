# C3 F4: hosted-loader normalization (implementation receipts)

Scope: F4 only. This implements proposal `proposal-2026-12-06-f4-hosted-loader-normalization.md` as
amended at b45f5ce2 (architecture ACCEPT a4f4c539; criteria in review 188d2e33).
- F1–F3, F5 and all client/ingress acceptances are frozen. None of their files changed.
- `serve-built.mjs` and `call_page_wire_parity_test.exs` were not touched.
- Code commit **138358a0**: `page/{hosted-loaders.mjs, hosted-loaders.test.mjs, closure.mjs, closure.test.mjs, vite.config.ts, finalize.mjs, build.test.mjs}`.
- Log paths are sanitized to `<repo>`, `<scratch>`, `<tmp>`, `<home>`. Every log ends in its raw `rc=`.

## What changed

**Build hook (`page/hosted-loaders.mjs`, a Vite `post` transform, build only).**
- **Ids.** Only the three absolute ids `<pin>/js/<rel>.ts?worklet` are normalized:
  - `publish/src/video/capture-worker.ts`
  - `publish/src/audio/capture-worklet.ts`
  - `watch/src/audio/render-worklet.ts`

  Any other module id that carries `?worklet` (an unknown loader, `?worklet&raw`, `?worklet2`, `?worklet-blob`, outside the pin, relative) is an error. Nothing is canonicalized.
- **Template.** The incoming code must equal the pinned `vite-plugin-worklet.ts` template byte for byte, plus the one trailing newline the pipeline appends after `load()`. Any other byte is drift and fatal. The unit test compares against the template the pinned plugin's own `load()` returns (dev mode, text only), not just a copy.
- **Output.** The module becomes `export default async () => "/call/assets/__MJOLNIR_BUILD_ID__/<name>.js";`. finalize substitutes the build id exactly as before.
- **Lifecycle.**
  - Each id is transformed at most once per build.
  - All three must be seen; `seen` resets in `buildStart`.
  - `buildEnd(error)` returns without adding its own error, so the original failure stays visible.
- The pinned plugin's asset emission and every moq/application source are untouched.

**Closure (`page/closure.mjs`).**
- **Deleted:** the holder/setter/initializer base recognizer (`isBaseInit`, `isHolderClass`, `declarationOf`/`declIn`, `assignsIn`, `provenBinding`/`provenBase`, the holder/setter/class reference rules) and the old `p ? new URL(H, p).href : fallback` factory shape.
- **Constant-loader rule.**
  - Each hosted `H` has exactly one top-level declarator `F = async () => "<PLACEHOLDER>H"`: a string or an expression-free template, no parameters, expression body, async arrow.
  - It sits in the chunk holding H's pinned source module.
  - It is declared once and never reassigned: assignment, update and destructuring writes are all checked.
- **Exact site grammar** (no dataflow). In every form, calls and members are plain (not optional, not computed), `F` is lexically unshadowed at the site, and `x` is one non-spread argument.
  - **Worker:** `new Worker(await F(x))`. The callee is the unshadowed identifier `Worker`, with one argument and no options.
  - **Direct addModule:** `await X.audioWorklet.addModule(await F(x))`. `X` is an identifier, one argument, no options.
  - **`.then` delivery:** `F(x).then(async u => (await X.audioWorklet.addModule(u), !0))`. The callback is an ordinary async arrow:
    - one plain identifier parameter, not the context `X`;
    - its expression body is exactly that awaited call of the parameter followed by `!0`;
    - it is the sole argument of a plain `.then` on `F(x)`.
  - Everything else is refused. That includes blocks, defaults, destructuring, rest, loops, generators, nested callbacks, extra handlers, wrong position, `catch`, optional/computed forms, options, other results, and a missing await.
- **Refused:** any other string naming a hosted file; any `new URL(<module>)`; any `?worklet-blob` / `\0mjolnir-call:no-worklet-blob` graph member (closure, and finalize's forbidden-member gate); `__vite__mapDeps` naming a hosted file.
- **Retained unchanged:** inventory, reachability, unknown-edge, import/dynamic-import, CSS, shell, and the hosted JS dependency checks (hosted scripts may import nothing).

**Target-independence wording.**
- The ignored loader argument still evaluates. For example, `TA.url` on an undefined holder throws before any load, as the observations below show.
- The targets are constant whenever the unchanged loading path executes.
- The root-relative targets resolve against the document. The shell allowlist excludes `<base>`, and the policy sets `base-uri 'none'`.

## Receipts

| receipt | what | rc |
|---|---|---|
| `hosted-loaders-suite-green.log` | 22 plugin guards. All three templates are equal to the pinned plugin's own `load()` output, accepted with and without one trailing newline. Refused: changed byte, two/leading newlines, CRLF, tab→spaces, other name, already-normalized input, cross-entry template, 6 unknown ids/variants, a missing loader, a second build missing one, a duplicate transform. An earlier error is preserved, and the plugin is build-only and `post` | 0 |
| `hosted-loaders-mutants/H1..H6.{diff,log}` | the plugin with one guard removed each time: no per-build reset; buildEnd masks the original error; the drift guard trims; an unknown `?worklet` passes through; duplicate transform allowed; missing loader not checked. Each mutant is killed | 1 each |
| `closure-suite-red-vs-HEAD.log` | new `closure.test.mjs` against HEAD a4f4c539's `closure.mjs`: 95 of 132 fail, including both normalized positives (the old checker cannot recognize constant loaders) | 1 |
| `closure-suite-green.log` | 132/132: real-shape positives (direct and real `.then` forms), 37 mutants, 79 count-preserving replacements (constant loader, Worker, direct addModule, `.then` grammar), 8 irrelevant-base positives | 0 |
| `real-build-page.log` | `scripts/build-page.sh` (pin verify, Vite with the plugin, finalize + closure, check-page) on the frozen workspace: build `3be1c7f44bf65f94cf79`, check-page OK, sources `6d76bd6519d7` | 0 |
| `real-build-policy.log` | `build.test.mjs` + `policy.test.mjs` on that page: 18/18, 0 skipped. The spot check now requires one constant versioned target per hosted file and no base-relative hosted `new URL` | 0 |
| `real-bytes.log` | The normalized raw app chunk sha256 `2538184e…` is **byte-identical** to the architecture-review prototype. The three hosted worker/worklet files are byte-identical to the pre-normalization build. bundle.json has 0 blob modules | — |
| `real-probe.mjs` | the probe (below) | — |
| `real/N0-control.log` | retained real raw normalized bundle through product finalize + check-page `--require`: OK, build `3be1c7f44bf65f94cf79`. Each site's loader delivers its constant versioned target | 0 |
| `real/B1..B10.{diff,log}` | review 79792576's nine real base mutations (verbatim anchors) plus 47dd4bcc F6 (literal base at the Worker call). All are **accepted** by finalize + check-page. They are expected to pass, and each comes with independent target evidence: all three site-bound loaders deliver `CONSTANT versioned target …` for every foreign value. This is evidence about the actual targets, **not** a claim that the mutated programs are equivalent | 0 each |
| `real/F1..F8, L1..L8, W1..W2, C1..C13 .{diff,log}` | 30 count-preserving real-chunk negatives (F6 moved to B10, as above). Each is refused by finalize for its intended reason (listed in each log): the 47dd4bcc replacements; loader parameter/block/non-async/unmanifested/reintroduced `new URL`/reassigned/shadowed/expression template; Worker options/not awaited; and `.then` var-initializer, for-of, async generator, nested callback, parameter overwrite, wrong position, extra handler, optional/computed `then`, addModule options, `!1`, optional addModule, default parameter | 1 each |
| `real-pre-normalization/control.{diff,log}` | positive control for the probe itself: the 542f9060 raw build (app `2e3fea62…`). New finalize refuses it (`forbidden graph members: \0mjolnir-call:no-worklet-blob`). Its three loaders show `delivery DEPENDS on the free-name value`: the foreign base reaches the load | 1 |

**The probe's target observation is independent of `closure.mjs`.**
- **Method.** The pinned acorn parses the mutated real chunk. For every Worker/addModule site, the delivering expression is executed in `node:vm` with its source text unchanged: the `new Worker(…)`, the whole `F(x).then(…)` call, or the awaited direct call. That uses:
  - recording `Worker` / `audioWorklet.addModule` stubs;
  - the program's own top-level declarator for the loader, evaluated from its text;
  - every other free name bound in turn to `undefined`, a foreign string, a foreign `{url}`, and a foreign URL object.
- **Verdict.** The verdict requires every delivered URL to be exactly a constant versioned hosted target, with no foreign value reaching a load. An earlier draft compared samples only with each other, so a single successful sample read as "same". The pre-normalization control exposed this and it was fixed before these receipts were taken.
- **Hazards shown.**
  - C1, C2 and C5 deliver `"/evil.js"`.
  - L1, L5 and C4 let the foreign value reach the load.
  - C3 and C6 never call addModule.
  - W2 hands Worker a Promise.
- **Grammar-only refusals.** C7–C13, L2, L8 and W1 still observe constant targets. They are refused because their shape is outside the pinned grammar, which is the accepted policy: reject unknown forms rather than prove their behavior.
- **Limits.** L6/L7 (reassignment, shadowing) are refused statically; the extraction does not model them. This executes the extracted site and loader only, not the whole program.

## Producer, stage, release (at 138358a0)

All under `producer/`, produced from the committed revision with the pinned toolchain (bun 1.4.4, node v26.3.0 `e033d704…`, tree pin `2b5a0cf3…`).

| receipt | what | rc |
|---|---|---|
| `acceptance.log`, `acceptance/P*.{log,rc}`, `acceptance/S.{log,rc}` | `artifact.test.sh` at HEAD 138358a0. P0 clean produce, build `6f148e2777fde335c73b`, provenance sha256 `cd1a938f…a50a24`. Identical bytes on: P1 (second produce), P2 (dirty tree and dirty helpers; no marker ran), P8 (node env injection never reached node). Refused: P3 tampered bun zip; P4 wrong node; P7 altered same-version node; P7b wrapper node; P5 tampered cache (tree pin); P6 existing out dir. S (staging unit tests) OK. `ALL OK` | 0 |
| `produce.log`, `artifact-provenance.json`, `artifact-SHA256SUMS` | a separate retained produce (`MJOLNIR_REV=138358a0`): build `6f148e2777fde335c73b`, provenance `cd1a938f…` | 0 |
| `digest.log` | **The expected digest comes from somewhere other than the artifact.** It is the value reported by the separate acceptance run (P0/P1/P2/P8). It was compared with a fresh sha256 of the retained `provenance.json`, and they are equal | — |
| `stage.log` | `artifact.py stage … --expect-provenance-sha256 cd1a938f… --repo .` then `check-page.py --require`: staged from `138358a05a84`, check-page OK (sources `6d76bd6519d7`, the same as the local build) | 0, 0 |
| `stage-wrong-digest.log` | control: the same artifact with a wrong expected digest is refused | 1 |
| `targets.log` | in the staged page (build-id substituted): all three hosted files are present and in the manifest. Each is named exactly once in the app chunk, as `/call/assets/6f148e2777fde335c73b/<name>`. No placeholder is left and no base-relative hosted `new URL` remains. Each hosted file's bytes equal the local raw build's | — |
| `build-policy.log` | build + policy tests on the staged page: 18/18, 0 skipped | 0 |
| `release-suite.log` | `ARTIFACT_DIR=… ARTIFACT_REV=138358a0 python3 -m unittest scripts/test_build_release_call_page.py`: 13 OK | 0 |
| `stage-suite.log` | `scripts/test_artifact.py` over the artifact: 23 OK | 0 |

Policy is unchanged: `security-headers.json` and `policy.mjs` have no diff between a4f4c539 and 138358a0, and the staged `security-headers.json` is byte-equal to the repo copy.

## Limits (unchanged, restated)

- **Browser execution is a later gate.** No real Worker/AudioWorklet was started. The observations use stubs.
- **F2 custody limits are unchanged.** Trust rests on the caller supplying the expected provenance digest separately from the artifact directory. The builder and the release workspace are trusted custody.
- **Typecheck not run.** `typecheck-page.sh` fetches TypeScript through `npx -y`, so it was not run here. The real Vite build exercises `vite.config.ts`. `hosted-loaders.mjs` is plain JS covered by its unit suite.
