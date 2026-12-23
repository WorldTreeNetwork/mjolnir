# add-verified-blob-downloads

> **PENDING**

Beads `mjolnir-weew.1` through `mjolnir-weew.4` (epic `mjolnir-weew`).
Direction is [ADR 0023](../../../docs/decisions/0023-verified-blob-downloads.md).
Pins, inventories and budgets are in [`design.md`](design.md).

**Rigor:** architecture

`mjolnir-weew.2` landed as `5f45b113` while this contract was being drafted.
The delta describes that index layout and repair command. Where the contract
asks for more than the commit does, `tasks.md` keeps an open box.

## Why

The door serves whole objects only. A client that wants the middle of a large
image downloads all of it, and a restart begins again from zero. HTTP `206`
would fix the transfer but not the trust: nothing in a byte range says that it
belongs to the hash the caller asked for.

Recrypt, Hydrate and iroh-blobs already use BLAKE3 with 16 KiB Bao groups, but
they do not frame it the same way. The bytes have to be fixed before a gateway,
a shared client and API Proxy each implement them.

## What

- **Format, `mjolnir-weew.1`.** Profile `bao-g16-v1`. Storage is a raw
  postorder outboard. The wire is a raw Bao response for one group-aligned
  half-open interval clipped at EOF. Neither carries a length prefix. Root and
  length are pinned inputs.
- **Index, `mjolnir-weew.2`.** The door derives the outboard after B2 confirms
  the object and keeps it at `proof/v1/b3/{hash}.obao`, out of reach of the
  legacy `.obao` route. Acceptance does not depend on it. Repair rebuilds it
  from canonical bytes.
- **Cold reads, `mjolnir-weew.3`.** Ranged B2 reads of the data and index spans
  a request needs, with fixed request, byte and memory budgets. A partial read
  never becomes a whole-object cache entry.
- **Gateway, `mjolnir-weew.4`.** A separate read-only listener with raw
  `GET`/`HEAD` and a proof endpoint, behind a policy that denies by default.
  It ships disabled and can bind only loopback.

## Impact

- Capabilities: `blob-store` gains requirements. One requirement is modified:
  "Consume recrypt-storage; do not grow a third layout" now says where a derived
  proof index may live.
- Modules: `native/mjolnir_blob_door` (`proof`, `store`, `s3`, `cache`, `http`
  and a gateway router). No Elixir change.
- Host: index scratch space is about 1/256 of each object while it is built.
- B2: one extra object per blob larger than 16 KiB. No bucket, key or
  credential changes.
- Existing callers: overlay routes, status codes and `.obao` round trips are
  unchanged.
- ADRs: none. This implements ADR 0023.

## User journey & surfaces

A client developer or operator with a trusted root and length, against a
gateway started on loopback for a private fixture.

- **Working:** `curl -r` returns exactly the requested bytes. A proof request
  returns a body that decodes against the pinned root and length, without the
  gateway downloading the whole object from B2.
- **Empty:** a zero-length object returns an empty `200` from both endpoints.
  The client checks that the pinned root is BLAKE3 of the empty string.
- **Failed:** a missing or corrupt index is `503 proof-unavailable`, never an
  unverified substitute. A body that fails part-way is cut off short of its
  `Content-Length`.
- **Denied:** a caller without a policy decision gets the same `404` whether or
  not the object exists.
- **Off:** no gateway bind is configured, which is the default. The overlay
  door behaves as it does today.

No new UI because this is an HTTP contract. The CLI is `mjolnir-weew.7`.

## Out of scope

- Any production, overlay or public gateway bind
- Extracting the transfer library (`mjolnir-weew.5`), sparse sinks and resume
  (`.6`), the CLI (`.7`)
- Managed-bucket isolation (`.8`), publications (`.9`), the Biscuit blob-use
  profile (`.11`), grants and revocation (`.12`)
- Iroh providers and multi-source recovery (`.13`, `.14`)
- Recrypt partial decryption (`.15`) and Edgebox replicas (`.16`)
- Multi-interval proofs, other group sizes, compressed representations
- Automatic repair started by a read
