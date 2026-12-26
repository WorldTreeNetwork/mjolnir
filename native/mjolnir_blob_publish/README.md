# mjolnir-blob-publish

Standalone publisher for one Edgebox image publication. It signs records with
`mjolnir-blob-publication` and speaks the managed ingest routes:

- `POST /ingest/v1/challenges`
- `PUT /ingest/v1/objects/{root}` with `Mjolnir-Upload-Intent`
- `POST /ingest/v1/records` for a release or a head

`plan` is the default. It checks the three files, signs the release, and does
not open a socket. A head is not signed offline, because its sequence depends
on the current publication.

`publish --execute` uploads the image, the `sha256sum` file and the build
record, commits that release, downloads all three from the public origin, and
checks BLAKE3 proofs plus the commit and digest. It moves the head only when
the current release has a lower build number. On `409` it reads the public
head again and applies the same rule. An older build keeps the release.

The signing key is a file, mode `0600`, owned by the user, or a named ikey
identity. It is not an argument. See [SIGNERS.md](SIGNERS.md). Tests generate
their own seeds.

The build needs `identikey-protocol` checked out beside this repository until
its dependency is pinned to a git revision.

```sh
cargo test --locked --manifest-path native/mjolnir_blob_publish/Cargo.toml
```

## Owner tool

`mjolnir-blob-authority` creates keys and signs authority, withdrawal and
recovery records on an offline machine. It is a separate binary so that CI
never installs it. Follow [OFFLINE.md](OFFLINE.md).

## Safe defaults

- No `--execute`: origins are refused, so a plan cannot look connected.
- HTTPS only, unless `--loopback`, which allows `http://127.0.0.1` or
  `http://[::1]` and no hostnames.
- No redirects, no proxy, per-request deadlines from 1 to 240 seconds.
- The delegate must have exactly `upload`, `release` and `head` for this one
  name. `withdraw` is refused.
- Public visibility only. Retention is 30 days. A new head must remain valid
  for at least 30 days and is signed for at most 90 days, or until the delegate expires.
- Build number `0` is refused. Rollback requires `--confirm-lower-build`.

## Qualification limits

- The managed router mounts the records endpoint in local tests. It is
  disabled on production hosts. Use a protected, isolated publishing job.
- The image is streamed through the hashers, uploader and permanent-URL
  verification. The proof walk uses release-bound windows of up to 16 MiB.
  The CLI caps an artifact at 1 GiB and defaults to a 2 GiB cumulative
  proof-body budget. Raw readback is separate. The upload must fit within
  the signed intent lifetime, including the service's durable verification.
- The checksum line must use the image basename. The manifest must use
  Edgebox format_version=1 and bind git_commit, image and image_sha256.
- Renewal and rollback do not read the image bundle and do not sign a release.
  They require the build and commit of the release the new head will name.
  Rollback also requires `--confirm-lower-build`. A sequence conflict does not
  sign another rollback. Renewal alerts are reported through exit status, not sent.
- `--head-ttl-days` defaults to 90 and cannot exceed 90. A signed head must
  still have 30 days left after authority and delegate caps. The default is a
  draft maximum. Rotation and the deployment schedule are operator decisions.

## Maintenance commands

Use the trusted authority and delegate files with the exact namespace,
origins and target build provenance. The key file contains a raw 32-byte
test or delegate seed, or `ed25519-seed:` followed by 64 lowercase hex
digits. Keep it outside the workspace. Use a protected runner for live use.

```sh
mjolnir-blob-publish renew --execute --check \
  --key-file "$KEY_FILE" --authority "$AUTHORITY_FILE" --namespace "$NAMESPACE" \
  --ingest "$INGEST_ORIGIN" --public "$PUBLIC_ORIGIN" \
  --build "$CURRENT_BUILD" --commit "$CURRENT_COMMIT"
```

Omit `--check` to sign a renewal for the same retained release. For an
operator rollback, use `rollback --execute --confirm-lower-build` and
`--release-id` with the older release's `--build` and `--commit`. Recheck
the target after any conflict. The operator must use a fresh authority
file after a rotation. Expired current heads require
[owner recovery](OFFLINE.md#recover-a-head).
