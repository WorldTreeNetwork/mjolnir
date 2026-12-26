# Call page artifact `f7f1e7c9cdaccb98af73`

**This artifact has NOT passed an artifact acceptance review. It is for a test deployment.**
The checks below were run by the agent that produced it; no one else has reviewed it. No real
browser and no relay were used.

It replaces build `6f148e2777fde335c73b`, which `artifact.py stage` refuses since the page
sources changed in `66441396`.

| Field | Value |
|---|---|
| Built from | `664413964d908e672c4bfc97ca6927455d1328d0` (tree `a95929ba1c09904c0b06d6dbbc9a1fbbbcd2bbf0`) |
| Build id | `f7f1e7c9cdaccb98af73` |
| Tar | `call-page-f7f1e7c9cdaccb98af73.tar`, 1218560 bytes |
| Tar sha256 | `638924825f85fc95a7982bd9c8b2ab7979496198c65abe9895b80d911ffeb77c` |
| Provenance sha256 (`MJOLNIR_CALL_ARTIFACT_SHA256`) | `e510ffd95901cbece2accabf0cdd846ca2ee7d3e1ab79d37c6bcda1bcef20fc5` |
| Page manifest sha256 | `8a6248594ea2862e37b2d892b036895ca12ae06bf902cb6cc98a83d46a59ae76` |
| `node_modules.manifest.gz` sha256 | `2adfc5f8e688164955250130cbb8af8246b9410e7f42b91a3f825595e2c9fbd1` |
| Source digest | `674f24e3325c0e38f0e6272859c56730b7de882abf195839ede8510b73ba3733` |
| Assets | 17 |
| moq pin | `4a6f522483168ace392718d68b58a402533c897d` |
| Dependency tree | `pinned`, `2b5a0cf305ca6152eebde70b88a70a37204ac21060bdc4c55f6bb317065fd8d7` |
| Produced | 2026-12-26, macOS 27.0.1, Apple silicon |

## Tools

- bun 1.4.4, `darwin-aarch64`: zip `c240d7f0…c510`, binary `0a2237cd…65cc`. The zip was downloaded
  from the oven-sh/bun `bun-v1.4.4` GitHub release and matches the pin.
- node v26.3.0: binary `e033d704…aeff`, matches the pin.
- Test runner only: bun 1.3.14 (`bun` on `PATH`), TypeScript 6.0.3, Python 3.12.13.

## Command

`$S` was a private scratch directory under `/private/tmp`, with no symlink in its path. The
package cache started empty.

```sh
export TMPDIR=$S/tmp
export MOQ_GIT=/Users/dukejones/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522
export BUN_ZIP=/Users/dukejones/work/IdentiKey/call-artifacts/inputs/bun-darwin-aarch64.zip
export PRODUCER_CACHE=$S/producer-cache
export MJOLNIR_REV=664413964d908e672c4bfc97ca6927455d1328d0
export NODE_BIN=/Users/dukejones/.local/share/mise/installs/node/26.3.0/bin/node
clients/call-crypto/scripts/produce-artifact.sh $S/out/a
```

## Where the bytes are

On the Mac that built it, outside the repository:

- Artifact: `/Users/dukejones/work/IdentiKey/call-artifacts/f7f1e7c9cdaccb98af73/`
- Pinned bun zip and node binary: `/Users/dukejones/work/IdentiKey/call-artifacts/inputs/`
- Console logs: `/Users/dukejones/work/IdentiKey/call-artifacts/logs/f7f1e7c9cdaccb98af73/`

There is no copy on the host and no off-machine copy yet (runbook section 4.3 asks for both).

## Verification

- `shasum -a 256 -c SHA256SUMS` in the durable directory: 3 of 3 OK.
- `artifact.py stage` from the durable directory, with the provenance digest above: rc 0.
- `check-page.py <staged> --repo . --require`: `OK build f7f1e7c9cdaccb98af73, 17 assets, sources 674f24e3325c`.
- `scripts/typecheck-page.sh`: OK.
- `scripts/test.sh` with every optional input supplied: `ALL OK`, rc 0, no step NOT RUN.

| Step that needs an artifact or a build input | Result |
|---|---|
| `page-build` (against the staged page) | 16 of 16 |
| `page-parsers` | 171 of 171 |
| `artifact-stage` (against the durable directory) | 23 of 23 |
| `artifact-acceptance` | 11 of 11 |
| `watch-pinned` | 5 of 5 |
| `pinned-deps-mutants` | 12 of 12 |

Reproducibility: `artifact-acceptance` produced the artifact four more times (P0, P1, P2, P8). All
four have the provenance sha256 above, which covers the tar digest. The runs shared one machine and
one package cache, so this does not show reproducibility on another machine.

Notes:

- `clients/call-crypto/node_modules` was copied from the main checkout and verified against
  `pinned-deps.lock` (1379 files). It is used by the tests only; the producer does its own install.
- For `pinned-deps-mutants`, `@types/node@26.6.11` in `BUN_CACHE` came from that verified copy.
- `watch-pinned` prints `ReferenceError: GainNode is not defined` and passes: Bun has no Web Audio.
  Earlier runs print the same (`logs/c3-repair/r4-video-only/pinned.log`).

Not run: any real browser, any relay (including the installed one), a release build with this
artifact (`build-release.sh`), and anything on production.
