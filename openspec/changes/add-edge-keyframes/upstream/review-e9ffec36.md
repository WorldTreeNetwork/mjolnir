# Fresh narrow source recheck — e9ffec36

Verdict: **SEND-BACK: one remaining R3 prerequisite/resolution repair before the matched worklet experiment.** R1 and R2 are source-ready for bounded validation, subject to the explicitly retained gates below. Reviewed parent repair `e9ffec36535048020e39d202592e877296f0f06f` against review commit `19f147300bf02924d5a4d4340604e323b5fe87d2` (`review-e2be68f4.md`). This is an independent narrow source recheck, not full-CI acceptance.

Read root/OpenSpec AGENTS, full bd prime context, bead `mjolnir-rurh.12.1.1`, prior review, repair plan/resume, overlay and both patches, and the runner. No source edits, dependency installation, build, container, real worklet experiment, slot claim, closure, publication, or subagents. Fold and C2 lanes are untouched.

## R1 — source repaired; evaluated-expression and topology gates still owed

`nix/aggregate-modules-cer.nix:10–18` now uses an explicit escaped string: leading newline, four spaces before `cp`, six before `--`, and the shell continuation/newline. Read-only inspection of the retained Framework derivation and pinned aggregator again found the four/six evaluated-command layout versus eight/ten source indentation. `prev.lib.splitString from old.postBuild` length must equal two, so zero or multiple exact occurrences throw before replacement. This fixes the broad guard that allowed a silent no-op.

The replacement resolves the certificate first, creates a fresh `mktemp ./modules.cer.moq-XXXXXX` file, copies to that separate inode, and renames over the output name. The later append is unchanged. Standalone overlay and the added file in 0003 are byte-identical (independently checked). No lock or unrelated flake change was introduced by this repair.

This Mac has no Nix binary. No Nix expression was evaluated in this recheck. Before any VM build, retain the pinned evaluated-postBuild positive check, zero-match/indentation/command drift and duplicate-match negative controls, and regular/symlink/hardlink certificate fixtures checking bytes, append order, and unchanged input hash/mode. Python/string inspection does not satisfy those gates.

## R2 — source repaired; timing limitation retained

0004 now starts DNS in `finally` only after the first awaited fetch settles, uses `void ...then(...)` without awaiting DNS, and rethrows the caught fetch error. There is no pre-fetch DNS await, retry, sleep, host override, or weakened status/body assertion. The observed fetch rejection follows the original failure path. Synchronous listen/request/error logging can still perturb timing; the resume note explicitly discloses this. An instrumented pass would not establish a fix. The uninstrumented base/port controls remain necessary.

## R3 — P2: metadata parity is not a frozen, executable dependency prerequisite

`worklet-instrument-run.py:40–49,99–103` requires a node_modules directory and reads only `vite/package.json` and `rolldown/package.json` from the original checkout. It compares the two reported version lists with each other, never with the pinned lock. Thus equally stale installs pass; an incomplete install containing those manifests can pass despite missing executable entries. No frozen-install preparation evidence is required. The exact tracked lock hash establishes the requested dependency graph, not the installed graph.

There is a concrete second rolldown resolution to capture. Read-only inspection of the exact port lock and `js/common/package.json` found:

- Direct common dependency: rolldown **1.3.2**.
- Vite: **8.3.8**, depending on rolldown `~1.2.18`.
- Lock entry `vite/rolldown`: **1.2.19**.

The current probe records the first rolldown only. Different or incomplete Vite-internal rolldown installs could therefore pass its parity check. Moreover, all probing happens before archive/link construction; no actual module-entry resolution is recorded from the disposable source used for the test (`:54–77`). Absolute dependency links solve the relative-path bug but do not by themselves prove that copied-source resolution is valid or uses the expected executable dependencies.

Minimal repair: require retained successful frozen-install preparation evidence tied to these source/lock/Bun identities (installation stays a separate step); validate the resolved Vite and direct rolldown against the lock, plus rolldown resolved from Vite's actual entry. After constructing the disposable source and links, run a lightweight bounded resolution/load prerequisite there, recording real executable paths and versions for all three and refusing missing/wrong dependencies before any worklet test. Preserve per-tree records and parity. No fresh registry-content audit or dependency upgrade is requested. A missing/broken/stale install should be a prerequisite refusal, not four apparent worklet failures.

Independent lightweight counterexample: on local Bun **1.3.14**, two synthetic packages with version `0.0.0`, exported package manifests, and nonexistent executable entrypoints passed the runner's exact metadata probe (exit 0); importing Vite failed (exit 1). This demonstrates the probe's limited contract, not a Bun 1.4.4 reproduction or a claim about prepared host dependencies. Read-only SSH confirmed both exact Framework checkouts still lack host node_modules, so no real installed graph was available to validate.

The rest of R3 is materially repaired: canonical paths; exact commit/tree/lock/Bun checks; tracked-dirt refusal; complete git archive rather than a partial source copy; absolute links for discovered dependency directories; four labeled runs that continue after nonzero exit/runner exceptions; exclusive per-run log files and aggregate statuses; new process sessions with a 60-second wait and process-group SIGKILL on completion/timeout. The timeout bounds each test process, not all archive/setup work. These mechanisms were source-inspected, not exercised as a real four-run experiment.

## Verification and handoff

Independent local checks passed: Python syntax compilation without source-tree bytecode, shell syntax, both patch parsers, and standalone/0003 byte equality. Read-only Framework inspection confirmed the two exact HEADs, missing host installs, pinned dependency entries, and retained aggregator/derivation command text. No Nix evaluation, certificate topology fixtures, Bun 1.4.4 run, or runtime acceptance is claimed.

Return the finite R3 repair for source recheck; R1's evaluation/fixtures can be validated independently within authorized bounds. Prior failed evidence remains valid and unwaived. Base kernel derivation runtime remains **unrun**; shared derivation identity is not a failing base execution. Combined Rust investigation, strict final `nix develop --accept-flake-config --command just ci --all`, and U1/U2 remain outstanding. Keep `.12.1.1` open; do not alter fold/C2 or publish upstream.
