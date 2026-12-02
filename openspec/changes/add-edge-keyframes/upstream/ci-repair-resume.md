# CI repair resume (2026-12-02)

Lane `mjolnir-rurh.12.1.1`. No publication. No product pin change. The cancelled
Framework watchers were not restarted. No container and no Nix build were
started. C2 still has the heavy slot until the parent grants it.

## What was inspected

Read-only, existing trees:

- Port `/tmp/moq-ci-8365537e` at `7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5` (tree `7e3712ec`).
- Base `/tmp/moq-base-d49-clone` at `d49d055e53bebfd6a374ea6696f5e015d287c405`.
- `js/common/worklet.test.ts` and `js/common/vite-plugin-worklet.ts` on the port tree.

Host `node_modules` is absent on both trees. The earlier Vite path lived inside
the Nix container (`/nix/work/port/node_modules`), which is not mounted now.
This Mac has bun `1.3.14`. The failing runs used bun `1.4.4`. A Mac install
would not be the matched toolchain, so no local bun install was started.

## Worklet

The failing test is `the dev server serves hosted worklets where builds emit them`.
`server.listen()` is followed at once by `fetch` of `resolvedUrls.local[0]`.
Both base and port failed in about 50 ms with `connect ECONNREFUSED 127.0.0.1:<port>`
at `afterConnect`. That is before the 404, the malformed-request 500, and the
JavaScript body assertions. The plugin middleware is not reached.

The sibling test in the same file passed. Lock
`89dd8ff5177a200e2165f16ee45814c0d03e2bdfeb2648e65f8255b5d4f82061` matched.
This is preexisting on `d49d055e`. No patch was written. Changing the expected
status or skipping the test would mask it. A bind-address change in the test
is a hypothesis (advertised `localhost` versus an IPv4 connect) and is not
landed without a bun `1.4.4` red/green pair.

## Kernel modules

Dry-run only, already recorded: both trees name
`qy7jbf61jm4758zldy1297zn3lsvv7hf-linux-6.18.64-modules` and the same
`github-runner-vm` test drv. The `cp` of `modules.cer` onto itself is that
nixpkgs derivation, not a moq source file. It was not rebuilt here.

A packaging fix that edits `flake.lock` or nixpkgs inputs is a broad flake
change. Parent decision, not applied:

1. Pin an older nixpkgs linux-modules build that does not copy `modules.cer` onto itself. That changes `flake.lock` for every CI check, not only the VM test.
2. Carry a narrow overlay that patches only that `cp`, still a flake input change, still needs review.
3. Leave `check flake` failing and do not waive it. This is the current state. It blocks strict `just ci --all`.

## Rust

`laced_opus_frames` and the earlier passthrough failure passed in isolation on
both trees and failed or were not isolated inside the full run. No combined
repro was run. The uncertainty stays.

## Waiting

Strict `nix develop --command just ci --all` needs the Framework heavy slot
after C2, the existing `/tmp/moq-nix-store` cache left in place, and a repair
series that does not yet exist. U1 and U2 stay open. Independent review is
still owed after a real series. No upstream push.

## Parent source repair after review 19f14730 (2026-12-02)

The overlay now matches the evaluated four/six-space command, including its
leading newline, and requires exactly one exact occurrence. Its replacement
uses `mktemp` before copying and renaming, avoiding a pre-existing temporary
symlink. Standalone overlay and patch contents are equal. No flake lock changed.

The worklet diagnostic starts DNS collection only after the original first
fetch settles, without awaiting it; the original rejection is rethrown. Address
and request logging remain synchronous and can perturb timing. An instrumented
pass is not a repair or proof of the cause.

`worklet-instrument-run.sh BASE PORT NEW_LOG_DIRECTORY` now checks both exact
commits/trees, tracked cleanliness, Bun/flake lock SHA-256 and Bun 1.4.4 before
running anything. It requires existing dependencies and records Vite/rolldown
resolved package paths and versions, refusing mismatched versions. It archives
the complete tracked repository configuration into disposable directories and
links existing dependency directories using absolute paths. Dependencies must
have been prepared by the frozen install; this runner does not install them or
claim a new registry-content audit. Both uninstrumented and instrumented runs
execute for each tree even if another fails. Each test process group is bounded
at 60 seconds and killed on completion/timeout; separate logs and status JSON
are retained. Missing prerequisites refuse the experiment.

Local checks passed: Python compilation, shell syntax, both patch parsers,
whitespace, exact-fragment drift/duplicate negative controls and patch/file
identity. These fragment controls used Python, not Nix. No Nix evaluation,
certificate topology fixture, Bun 1.4.4 execution, VM build or full CI ran.
Fresh source review is required, followed by pinned Nix evaluation and
regular/symlink/hardlink certificate isolation fixtures before a VM build.
The base derivation still has not been built. Strict full CI remains open.

### Remaining R3 repair after c2aadfa7

A successful separate `python3 worklet-prepare.py CHECKOUT` is now required.
It checks exact source/lock/Bun identities, runs only the explicit frozen install
with scripts disabled and a 300-second process-group bound, and saves the command,
status and log hash as a receipt. A failed preparation removes the old receipt.
This preparation has NOT run here; it is not invoked by the experiment runner.

The runner validates that receipt and its retained log before materialization.
Every disposable base/port control and instrumented source must resolve and
actually import Vite 8.3.8, direct rolldown 1.3.2 and Vite-internal rolldown 1.2.19
from Vite's real executable entry, as required by the pinned Bun lock. Missing
entries, wrong versions and load errors refuse before ANY worklet test. Real
paths and versions are recorded separately for all four disposable sources.
Python syntax passes. No frozen installation or matched Linux execution ran;
source re-review and the previously named Nix/topology gates remain owed.
