# add-blob-publications

> **PENDING**

Beads `mjolnir-weew.8`, `.9` and `.10` (epic `mjolnir-weew`). Direction is
[ADR 0023](../../../docs/decisions/0023-verified-blob-downloads.md). Depends on
[`add-verified-blob-downloads`](../add-verified-blob-downloads/proposal.md) and
on the sink and CLI from `mjolnir-weew.6` and `.7`. Record formats, limits and
the cutover runbook are in [`design.md`](design.md).

**Rigor:** architecture (security). **Blast:** a new B2 credential, a new
guest-reachable write listener, and the public Edgebox download host.

Nothing in this change is built. `design.md` § Shipped and proposed separates
what exists at `71ac545f` from what this change asks for.

## Why

Any guest can read or write any object in the blob door if it knows the hash.
That is the contract for guest storage, and it is wrong for releases: a hash
says what the bytes are, not who may publish them, for how long, or whether a
newer version exists.

Edgebox works around this with a small Python server and a shared bearer token.
The `latest` pointer is one unsigned file. It can go backward unnoticed,
it keeps no earlier release, and it cannot resume a download.

## What

- **Isolation, `mjolnir-weew.8`.** A separate process, OS user, B2 bucket, key,
  cache and index for managed objects. The legacy door and its cross-guest
  behaviour stay as they are, and neither store consults the other.
- **Proof of upload, `mjolnir-weew.8`.** Publishing needs a signed upload intent
  and the complete bytes, even when the object is already stored. Knowing a
  hash gives no right to publish it.
- **Signed records, `mjolnir-weew.9`.** Four immutable records in canonical
  dCBOR, signed through `identikey-auth`: authority, release, head and
  withdrawal. A release pins 1 to 16 objects. A head names one release with a
  sequence number, a link to its predecessor and an expiry.
- **Retention and recovery, `mjolnir-weew.9`.** Pins are counted rows with a
  stated end condition. A single durable host sequencer orders records.
  B2 stores blob bytes and version-pinned journal backups. Loss of the
  sequencer stops service until recovery can prove completeness.
- **Resolver, `mjolnir-weew.9`.** The CLI checks the chain from a pinned
  namespace, remembers the highest sequence it accepted, and pins one release
  for the whole download.
- **Edgebox cutover, `mjolnir-weew.10`.** CI publishes the image, checksum and
  build record as one release. The four existing URLs keep working. The route
  switches by gateway configuration and can switch back. `image-http` and its
  token retire only after the parity and recovery evidence exists.

## Impact

- Capabilities: ADDED `blob-publications`. MODIFIED `blob-store`: two
  requirements now say that they govern the guest store, and that managed
  storage has its own process and key.
- Code, after accept: a permissively licensed record crate, a managed service
  binary, a policy and presentation extension to the read gateway, a resolver in
  `mjolnir_client`, a systemd unit and an install script.
- Edgebox, separate repository: `.forgejo/workflows/raspi-image.yml`,
  `infrastructure/raspi/image/bin/publish-blob`, and later removal of `serve/`.
- Host: new user, state and cache directories, one loopback port, one overlay
  port with a TAP-only firewall rule, and one gateway drop-in route.
- B2: a new bucket and two keys, made by an operator. The installer cannot make
  them. The key it reuses today is limited to one existing bucket.
- Existing callers: overlay routes, status codes, `.obao` round trips and
  `blob_door_url` do not change.
- ADRs: none. This implements ADR 0023.

## User journey & surfaces

- **Browser visitor:** opens `/edgebox/latest.img.xz` and gets the same file
  with the same name as today. A browser can now resume it.
- **curl user:** the `latest` URL refuses to resume with the same error as
  today. `/edgebox/latest` now lists a permanent URL that does resume.
- **`mj` user:** gives the namespace fingerprint and a name. A restart continues
  the same release even if `latest` moved.
- **CI:** uploads three files, commits a release, verifies it through the public
  gateway, then moves the head. A failure at any step leaves `latest` alone.
- **Operator:** rolls back by signing a new head that names an older release.
- **Empty:** no release yet is `404`, as today.
- **Expired:** a head nobody renewed is refused by the client and answers `503`
  on the `latest` URLs. Permanent release URLs keep working.
- **Withdrawn:** `410` for that release. No older release is substituted.

No new UI because the surfaces are HTTP routes and the CLI.

## Out of scope

- Read grants, shares and revocation for restricted objects (`.11`, `.12`).
  Restricted publications stay disabled here
- Publishing rights delegated between namespaces. Upload the bytes instead
- Iroh providers, mirrors and replicas (`.13`, `.14`, `.16`)
- Encryption itself and partial decryption (`.15`)
- Post-quantum signatures on records, and key rotation that keeps a namespace
- Listing or search of publications
- Changing how the Edgebox image is built

## Edgebox release decisions

The owner selected a dedicated offline Edgebox release identity and a
delegated CI signing key. Keep the owner key off CI and the Mjolnir host.
Pin its public fingerprint independently. The owner authorizes and revokes
CI keys. Losing the owner key means a new namespace and client pin.

Renew the signed head weekly for 90 days. Never exceed the authority expiry.
Once the signed head expires, return `503` for mutable aliases until recovery.
Permanent releases retain their own retention and withdrawal rules.

The proposed signing job runs no build code. Confirm that the runner can
transfer the image to this isolated job before installing the delegate.
No production key or namespace has been provisioned by this decision.
