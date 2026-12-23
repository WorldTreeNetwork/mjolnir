# Mjolnir blob CLI

`mjolnir-blob` fetches blobs through the Mjolnir gateway's `bao-g16-v1`
proof endpoint. Build this independent Cargo workspace with
`cargo build --locked --release`. It targets Unix filesystems supported by
the sparse sink and is licensed MIT OR Apache-2.0.

Fetch a whole object using a trusted base58 BLAKE3 digest and byte length.

```sh
mjolnir-blob fetch --root "$ROOT" --length "$LENGTH" \
  --origin https://gateway.example --origin https://backup.example \
  --wire-budget "$PROOF_BYTE_LIMIT" --output image.bin
mjolnir-blob verify --root "$ROOT" --length "$LENGTH" image.bin
```

Run the same fetch again after interruption. Whole transfers resume by default
with sibling working files keyed by the destination and pin. The CLI rechecks
local records, fetches missing windows, and hashes the complete file against
the pin before publishing. A matching existing whole file succeeds after
verification. A whole-file root mismatch fails and invalidates stale journal
coverage for the next run.

Add `--range 16384:32768` to write only those bytes, starting at offset zero in
the output file. The interval is half-open. Both boundaries must align to
16 KiB, except for an end at the exact pinned length. Range transfers always
fetch fresh proofs, stage the slice beside the destination, and publish after
the entire range verifies. Use a different destination if retaining a
whole-object resume is useful. An existing range destination is refused.

Only configured origins are contacted. Origins cannot contain a path, query,
credentials, or fragment. HTTPS certificate validation applies by default.
`--allow-loopback-fixture` permits HTTP to explicitly supplied literal loopback
IPs. Raw fetch uses only the supplied root and length. Redirects, proxies and
discovery are disabled.
The CLI fetches one window at a time. For slow links or limited RAM, use
`--window-bytes 1048576` for 1 MiB windows. The default is 16 MiB. Each
window must finish within the per-attempt timeout, including its proof.
Smaller windows reduce retry costs but add proof and disk sync overhead.
The CLI uses up to 16 configured
origins, and allows up to four additional rounds per window (`--retries`).
The wire budget applies to proof body bytes consumed by the HTTP adapter
across attempts in one invocation, including failed proofs. It excludes HTTP
headers and transport overhead. A new invocation has a new budget.

Progress and errors go to stderr. Exit status is 0 for success, 1 for runtime
failure, 2 for invalid CLI syntax, and 130 for cooperative cancellation.
SIGINT and SIGTERM stop between proof groups or operations. A blocked HTTP
attempt can delay cancellation up to its configured timeout. Local recovery,
filesystem operations and the final whole-file hash run synchronously.
A process killed outright can leave a temporary range file. Range staging
files are never used as resume input. Keep the destination directory under
the downloading user's control.

## Fetch a public hash over Iroh and HTTP

From a full repository checkout, build the standalone CLI workspace with the
optional mesh feature. The path dependencies live alongside the CLI under
`native/`. Mesh builds require Rust 1.91 or later.

```sh
cargo build --locked --release --features mesh \
  --manifest-path native/mjolnir_blob_cli/Cargo.toml
```

Omit `--features mesh` for the default HTTP-only CLI. Set `CARGO_TARGET_DIR`
to a separate directory if you want to keep the two builds side by side.

Use `fetch-mesh` for a whole object that an authorized operator has classified
as public. Supply the trusted root and length and pass `--public` explicitly.
Build the approved provider directory from trusted configuration and supply
entries in preference order with repeated `--provider` flags.

```sh
mjolnir-blob fetch-mesh --public --root "$ROOT" --length "$LENGTH" \
  --provider "direct,$ENDPOINT_ID,127.0.0.1:4444" \
  --provider 'http-fixture,http://127.0.0.1:7222' \
  --output image.bin
```

| Entry | Approved route |
| --- | --- |
| `direct,PEER,IP:PORT` | Iroh endpoint ID and exact advertised UDP socket. The default accepts IPv4 loopback. |
| `relay,PEER,ORIGIN` | Iroh endpoint ID reachable only through this relay origin. Also supply `--approved-relay ORIGIN,IP` with the permitted relay IP. A literal loopback HTTP origin is supported for fixtures. |
| `https,ORIGIN` | HTTPS origin serving Mjolnir proof requests. Requires `--allow-external-network` and uses DNS and Web PKI. |
| `http-fixture,ORIGIN` | Cleartext proof requests to a literal loopback IP. |

Use up to 32 providers and 32 relay approvals. Supply bare origins and
literal IP addresses for direct sockets and relay pins. Loopback is the
default outbound policy. External addresses require `--allow-external-network`.
For a non-loopback direct peer, also supply `--bind IP:PORT` with an assigned
local IP in the same address family. Port zero selects an ephemeral port.
The bind applies to direct Iroh sockets. Relay transport uses the independently
approved origin and IP. The CLI accepts no tickets, discovery or route hints.
Use `fetch-publication` for signed release policy and a separate authorized
adapter for holder-bound downloads. Those paths never fall back to
`fetch-mesh`.

- `--object-limit` caps the pinned file length and defaults to 1 GiB.
- `--wire-budget` caps the cumulative application bytes charged per invocation
  and defaults to 2 GiB. Iroh charges the request frame, response length prefix,
  and proof bytes consumed. HTTP charges proof body bytes consumed. The budget
  includes failed attempts and excludes transport overhead and HTTP headers.
- `--window-bytes` defaults to 16 KiB and accepts multiples of 16 KiB up to 16 MiB.
- `--attempts-per-window` defaults to 3 and accepts 1–32. Each provider is
  tried at most once per window. The next window prefers the last successful
  provider.
- `--timeout-seconds` defaults to 15 and accepts 1–60 per attempt.

The CLI resumes verified whole-object extents and verifies the complete file
before publishing to `--output`. SIGINT and SIGTERM cancel Iroh I/O
cooperatively. A blocked HTTP attempt can delay cancellation to its deadline.
A durable write already in progress can finish. Restarting resets the
invocation's wire budget and rechecks the local journal.

Run the subprocess tests with `cargo test --locked --features mesh` from
`native/mjolnir_blob_cli`. The fixtures bind to loopback.

## Fetch a signed publication

Use a namespace fingerprint obtained from a trusted source and a dedicated
state directory under your control. Its parent must already exist. Use
`--minimum-head-seq` to require a minimum head sequence when establishing
a new pin.

```sh
mjolnir-blob fetch-publication --namespace "$NAMESPACE" --name edgebox-image \
  --role image --origin https://gateway.example --state-dir "$STATE_DIR" \
  --minimum-head-seq 8 --wire-budget "$PROOF_BYTE_LIMIT" --output edgebox.img.xz
```

Run the same command after interruption. It checks the pinned release by ID
before downloading and binds every proof to that release. It checks length,
BLAKE3, and the signed SHA-256 before confirming the release again and
publishing the file. A withdrawn or mismatched release fails with the pin
still in place. Keep the state directory to preserve rollback protection
across invocations. The pin is per namespace and name, so changing the
artifact role also requires explicitly abandoning the pin.

```sh
mjolnir-blob abandon-pin --namespace "$NAMESPACE" --name edgebox-image \
  --origin https://gateway.example --state-dir "$STATE_DIR"
```

Abandoning is local and preserves the authority and head checkpoints. The
next fetch can resolve a new pin. Use a fresh output path for a different
artifact. Publication finalization hashes the working file once for both
BLAKE3 and SHA-256, checks that the release remains available, and renames
the verified file without making a second copy. A failed check leaves the
working file and journal available for recovery.

## Local interoperability check

From the Mjolnir repository root, build the CLI and exercise the real
loopback gateway using generated data and a fixture grant.

```sh
cargo build --locked --release --manifest-path native/mjolnir_blob_cli/Cargo.toml
MJOLNIR_BLOB_CLI="$PWD/native/mjolnir_blob_cli/target/release/mjolnir-blob" \
  cargo test --locked --manifest-path native/Cargo.toml -p mjolnir-blob-door \
  --test proof_stream -- --ignored --exact real_cli_across_gateway
```
