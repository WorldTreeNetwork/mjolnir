# Blob and publication commands

`mj` is an installation symlink to `mjolnir`. Both names expose the same
commands. Blob and publication commands run without a Mjolnir login or profile.

## Install from the repository

Run these commands from `native/` on a Unix host. Use a trusted installation
directory. The client launches companions by fixed filename in the directory
of its own executable. It never searches `PATH` for companions. Use regular
companion files with group and other write permissions disabled.

```sh
bin="$HOME/.local/bin"
mkdir -p "$bin"
cargo install --locked --path mjolnir_client --root "$HOME/.local"
ln -s mjolnir "$bin/mj"

# Required for downloads. The mesh feature enables the mesh command.
cargo install --locked --path mjolnir_blob_cli --features mesh --root "$HOME/.local"

# Required for publication commands.
cargo install --locked --path mjolnir_blob_publish --bin mjolnir-blob-publish --root "$HOME/.local"

# Install on the managed Linux host for server blob administration.
cargo install --locked --path mjolnir_blob_managed --root "$HOME/.local"
```

The managed binary runs as a separate process under its own AGPL license.
Hashing and verification are built into the MIT client.

## Hash, verify and get

```sh
mj blob hash ./image.img --offline --json
mj blob verify ./image.img --root "$root" --length "$length" --offline
mj blob get --root "$root" --length "$length" --origin "$read_origin" \
  --wire-budget "$budget" --output ./image.img
mj blob get --root "$root" --length "$length" --origin "$read_origin" \
  --range 0:16384 --wire-budget "$budget" --output ./image-prefix
mj blob get mesh --root "$root" --length "$length" --public \
  --provider "direct,$peer,127.0.0.1:9000" --output ./image.img
mj blob get publication --namespace "$namespace" --name edgebox-image \
  --role image --state-dir ./private-pins --origin "$read_origin" \
  --wire-budget "$budget" --output ./image.img
```

The root is base58 BLAKE3 of the stored bytes. Verification requires both the
trusted root and the trusted byte length. HTTP slices use half-open byte
intervals aligned to 16 KiB, with the end allowed at EOF. Mesh retrieval
requires public hash-only access and fetches whole blobs. External mesh
destinations require explicit authorization in the provider configuration.
Publication reads use the signed namespace and a persistent resolver pin.
Download limits, trust checks, retry behavior and output placement come from
the installed downloader. Destination files are never replaced. The publication pin persists across
invocations. To select a different role or resolve the current release again,
abandon the existing pin locally while preserving rollback checkpoints.

```sh
mj blob abandon-pin --namespace "$namespace" --name edgebox-image \
  --state-dir ./private-pins --origin "$read_origin" --offline
```

Add `--offline` to refuse a download or `--dry-run` to preview the selected
companion action without validating its inputs or starting it. `--json` emits a
success record for downloads and leaves diagnostics on stderr. For the exact
provider, origin and budget options, use `mj blob get -- --help`,
`mj blob get mesh -- --help` or `mj blob get publication -- --help`.

## Publish

```sh
mj publish plan --offline --key-file "$ci_key" --authority "$authority" \
  --namespace "$namespace" --version "$version" --build "$build" \
  --commit "$commit" --image "$image" --checksum "$checksum" --record "$record"
mj publish release --execute --key-file "$ci_key" --authority "$authority" \
  --namespace "$namespace" --version "$version" --build "$build" \
  --commit "$commit" --image "$image" --checksum "$checksum" --record "$record" \
  --ingest "$ingest_origin" --public "$read_origin"
mj publish renew --execute --check --key-file "$ci_key" --authority "$authority" \
  --namespace "$namespace" --build "$build" --commit "$commit" \
  --ingest "$ingest_origin" --public "$read_origin"
mj publish rollback --execute --confirm-lower-build --release-id "$release_id" \
  --key-file "$ci_key" --authority "$authority" --namespace "$namespace" \
  --build "$old_build" --commit "$old_commit" --ingest "$ingest_origin" \
  --public "$read_origin"
```

The publisher emits JSON by default. `release` maps to its `publish` command.
Without `--execute`, plan and release hash inputs and sign a release in memory.
`--dry-run` on these actions runs that offline plan. On renew and rollback it
previews the action without running the publisher. `--offline` and
`--dry-run` conflict with `--execute`. Renew without `--execute` cannot check
the head. The publisher limits artifacts to 16 MiB. The compatibility signer flag
`--key-file` takes a protected seed file with mode 0600. The client forwards
`--identity wallet:NAME` and `--identity file:PATH` as supplied. These flags
require an installed publisher that supports identity selection.
Use `mj publish <action> -- --help` for the installed publisher's options.

## Administer the managed blob service

Run with the service's environment and credential directory as the
unprivileged managed user. See the [managed service setup](../mjolnir_blob_managed/README.md)
for isolation, directory, namespace, listener and recovery requirements.

| Command | Managed action |
| --- | --- |
| `mj server blob status --offline --json` | Read the stopped journal frontier. Opening the journal claims a writer epoch. |
| `mj server blob init --offline` | Provision a fresh namespace journal. |
| `mj server blob serve` | Reconcile state and start the configured listeners. |
| `mj server blob apply FILE` | Submit the exact signed dCBOR envelope to the running local managed service. |
| `mj server blob inventory --json` | Reconcile and emit JSON lines for committed records. |
| `mj server blob backup --json` | Back up the stopped journal to managed storage and emit a receipt. |
| `mj server blob restore` | Stage recovery using the trusted receipt and independent frontier. Promotion is a separate operator procedure. |

Add `--dry-run` to preview a supported server action without opening state or
credentials. `--offline` supports status and init. Serve, inventory, backup,
restore and apply are refused in offline mode. Native JSON is available for
status, inventory, backup and apply. All server dry runs support `--json`.

Apply reads a regular file of at most 64 KiB plus 256 bytes and sends it
directly to `http://127.0.0.1:7225/ingest/v1/records`. It uses no proxies or
redirects. Its 30-second timeout covers the request and response, and it reads
at most 8 KiB of response data before rejecting an oversized response. HTTP
201 means the record was newly committed and 200 means those bytes were
already committed. With `--json`, apply reports `applied` and the HTTP
`status`. If the outcome is uncertain after a timeout, retry with the same
signed bytes.
