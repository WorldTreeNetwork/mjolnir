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

The signing key is a file, mode `0600`, owned by the user. It is not an
argument. Tests generate their own seeds.

```sh
cargo test --locked --manifest-path native/mjolnir_blob_publish/Cargo.toml
```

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
- Renewal and rollback currently take the same input bundle as publishing.
  Renewal alerts are reported through exit status, not sent externally.
- The default head lifetime is a draft maximum, subject to delegate expiry.
  Rotation and the deployment schedule are operator decisions.
