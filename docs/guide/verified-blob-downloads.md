# Verified blob downloads

The command-line client can verify a public file by a trusted BLAKE3
root and length, or follow an owner's signed release. Start with a
trusted namespace fingerprint or an independently authenticated object
pin. A URL alone does not authenticate a release.

This guide describes code in the repository. The managed host is disabled
by default. A working guest door does not establish a public download URL.
Use the local fixture below before attempting a deployment.

## Run the local proof

From the Mjolnir root, with the dependencies in the Cargo cache:

```sh
./scripts/check-blob-downloads.sh
```

This runs locked offline tests and then exercises the publisher and downloader
as separate processes on loopback. The catalog uses a temporary SQLite file,
a local journal and a memory bucket. The test constructs its own signing keys,
publishes three artifacts, verifies the public files, deletes the original
bundle, renews the signed head and downloads across a proof boundary.
Other cases check withdrawal, conflicts, restart and shared roots.

The script uses one target directory to share builds. For a focused run
pass crate directory names, for example `mjolnir_blob_cli mjolnir_blob_managed`.
Both binary integration tests still run. To populate the cache use
`cargo fetch --locked --manifest-path native/CRATE/Cargo.toml` for the selected
workspaces and the publisher and downloader. The separate B2, disk-full,
machine-specific routing and hardware tests require explicit setup.

## Download a file

Build the CLI from `native/mjolnir_blob_cli` with
`cargo build --locked --release`. Use an HTTPS gateway that serves
`bao-g16-v1`. Credentials, paths and redirects are refused. For a whole
object with two approved sources:

```sh
mjolnir-blob fetch --root "$ROOT" --length "$LENGTH" \
  --origin "$PRIMARY" --origin "$SECONDARY" --window-bytes 1048576 \
  --wire-budget "$BODY_BUDGET" --output download.bin
mjolnir-blob verify --root "$ROOT" --length "$LENGTH" download.bin
```

The budget is the maximum proof body bytes consumed across all attempts
in this invocation. Allow for the proof pairs and any retries. It is a
local transport limit. A server-side grant can impose its own cumulative
limit across invocations.

Repeat the same command after interruption. The client rechecks recorded
windows, then fetches gaps. The final name appears only after whole-file
verification. Existing destinations are never replaced. Use
`--range 16384:32768` and a separate output name for a fresh verified
slice. The end is exclusive. The client does not download extra bytes to
expand an unaligned range. A range cannot establish the whole-file digest.

## Resolve a release

```sh
mjolnir-blob fetch-publication --namespace "$NAMESPACE" --name edgebox-image \
  --role image --origin "$PRIMARY" --state-dir "$PRIVATE_STATE" \
  --wire-budget "$BODY_BUDGET" --output edgebox.img.xz
```

The state directory must be private and on a trusted local filesystem.
Use `--minimum-head-seq` when you have a trusted lower bound for the first
resolution. The client saves the selected release, checks every window under
its ID and confirms it again before making the output visible. A newer
alias does not change a resume. A withdrawn release stops the download.
To deliberately choose a new release, run `abandon-pin` with the same
namespace, name, origin and state directory, then use a fresh output name.
This preserves the rollback checkpoints.

For ordinary HTTP clients, resume using a permanent artifact URL. A mutable
alias ignores a bare Range because the previous bytes may belong to a
different release. The signed CLI addresses this by pinning once.

## Recover from provider loss

For a public object with a trusted root and length, build the CLI with
`--features mesh` and follow the [provider syntax](../../native/mjolnir_blob_cli/README.md#fetch-a-public-hash-over-iroh-and-http).
Use `fetch-mesh --public` only when every provider may learn which object
you want. Supply approved addresses in preference order. External routes
require explicit opt-in. Direct UDP needs a local bind for external peers.
A relay needs separate approval of its URL and IP. A failed proof consumes
budget. The next provider can supply the missing window without replacing
verified windows. Resume by repeating the command with the same pin and
destination. The wire limit starts again on a new invocation.

Keep using `fetch-publication` for signed releases. Hash-only providers
cannot enforce a release withdrawal. Private holder credentials and opaque
share handles have no mesh fallback.

## Check replica repair locally

The [replica pilot](../../native/mjolnir_blob_replica/) uses directories and
an explicit placement policy. The [reclamation planner](../../native/mjolnir_blob_reclaim/)
reports holds across namespaces and cannot remove data. Both run under
`./scripts/check-blob-downloads.sh`. Neither needs a storage key.

## Deployment gates

- Use the [managed isolation instructions](../../native/mjolnir_blob_managed/README.md)
  and qualify two-way bucket denials. Never forward the legacy guest listener.
- The [journal review](../../openspec/changes/add-blob-publications/reviews/2026-12-23-journal-options.md)
  explains why a successful object PUT cannot establish exclusive writer
  takeover. The [single-host sequencer](../../native/mjolnir_blob_managed/README.md#single-host-publication-commands)
  owns publication order. Keep B2 snapshots and independent recovery evidence.
  Without proof of the latest committed state, keep the host offline.
- Keep owner credentials offline. Give the isolated signing job only
  upload, release and head rights for the selected name. Never share its
  workspace with image build code. Validate artifact transfer first.
- Keep private access disabled pending adoption of the holder profile,
  authenticated session binding, patched dependencies, and actual issuer
  and revocation integration. Share handles belong only on a separate
  confidential HTTP audience.
- Follow the [cutover and rollback design](../../openspec/changes/add-blob-publications/design.md).
  Retain the previous release and its route until the rollback exercise
  and soak have passed. A new head can point to an older retained release.
  A dead release cannot be revived.
- Keep B2 canonical. Neither local replica simulation nor the
  [coding experiment](../../native/mjolnir_blob_erasure/EVIDENCE.md) proves
  production recovery.
