# Frozen moq workspace install (local isolated scratch, R2 producer prep)

- Pin: 4a6f522483168ace392718d68b58a402533c897d; bun.lock sha256 57106f14f04da60cf3627bb753d30139db54db11774751dad2a3caf44854c131 (lockfileVersion 3; unchanged after install).
- Workspace: `git archive` of the pin (package.json, bun.lock, patches, js, bench, doc, demo, test, licenses) into <scratch>/moqws/moq.
- Tool: bun 1.4.4 (newest release before the pin date; bun 1.3.14 cannot parse lockfileVersion 3), isolated prefix <scratch>/moqws/tools/bun-1.4.4, no global tool replaced.
  - bun-darwin-aarch64.zip sha256 c240d7f0ccb90c263a849fcdb09b7ee62630d921348ed6aafda86b9d577bc510
  - bun binary sha256 0a2237cdcfa0d16ef501d9acca9f0026309ef348bea7393a64e8d1e3609565cc
  - SHASUMS256.txt.asc: Good signature, Robobun F3DCC08A8572C0749B3E18888EAB4D40A7B22B59 (isolated GNUPGHOME).
- Command (isolated HOME, so no user npmrc/token is read; scripts not run):
  `env -i PATH=<bun144>:/usr/bin:/bin HOME=<scratch>/moqws/home BUN_INSTALL_CACHE_DIR=<scratch>/moqws/cache TMPDIR=<scratch>/moqws/tmp bun install --frozen-lockfile --ignore-scripts --filter "./js/*"`
- Result: 91 packages, rc 0 (install.log below).
- Tree receipt (files + links hashed, every name@version checked against bun.lock): manifest sha256 2b5a0cf305ca6152eebde70b88a70a37204ac21060bdc4c55f6bb317065fd8d7, 7896 files, 32 links, 72 distinct packages, not_in_lock []. Manifest: workspace-node_modules.manifest.gz (gunzip, then sha256 must match).

## install.log
```
1.4.4
bun install v1.4.4 (38afee6c8)
Resolving dependencies
Resolved, downloaded and extracted [1]

91 packages installed [1242.00ms]
rc=0
```
