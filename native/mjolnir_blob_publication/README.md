# mjolnir-blob-publication

Signed records for managed blob publications: format, signing and verification.
The managed service and the CLI both link this crate. It implements the record
parts of `openspec/changes/add-blob-publications` (D6 to D9, D13 and D17).

It has no network code, storage, clock or key loading. Callers pass `now` in epoch
seconds and any `identikey_auth::Signer`. It is a standalone workspace under
MIT OR Apache-2.0.

```sh
cargo test --locked --manifest-path native/mjolnir_blob_publication/Cargo.toml
uv run --no-project native/mjolnir_blob_publication/interop/vectors.py
```

## Two levels of trust

| Type | What it proves |
|---|---|
| `Signed<R>` | Canonical bytes, valid fields, and a signature by the key in the envelope. **Anyone can make one.** An `Authority` is also known to be signed by the owner of the namespace it names |
| `CurrentAuthority`, `Permit`, `Resolved` | The signer may do this, in the pinned namespace, for this name, now |

Never act on a `Signed<R>` alone.

## Example

```rust
use mjolnir_blob_publication::*;
# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let now = 1_800_000_000;
// Public test seeds. Real keys come from the caller.
let owner = SoftwareSigner::from_ed25519_seed([1; 32]);
let ci = SoftwareSigner::from_ed25519_seed([2; 32]);
let public = |s: &SoftwareSigner| PublicKey::from_identikey(&s.classical_public_key()).unwrap();
let name = PublicationName::new("edgebox-image")?;

// Owner, offline.
let authority = Authority::first(&public(&owner), now, now + 30 * 86_400, vec![Delegate {
    key: public(&ci),
    names: [name.clone()].into(),
    ops: [Operation::Upload, Operation::Release, Operation::Head].into(),
    nbf: now,
    exp: now + 14 * 86_400,
}]);
let authority = Signed::sign(&authority, &owner)?;

// CI.
let release = Signed::sign(&Release {
    ns: authority.record().ns,
    name: name.clone(),
    version: ReleaseVersion::new("2027.01.15")?,
    build: 41,
    created: now,
    commit: None,
    visibility: Visibility::Public,
    retain_until: now + 30 * 86_400,
    artifacts: vec![Artifact {
        role: Role::new("image")?,
        root: BlobRoot::from_bytes([7; 32]),
        length: 1024,
        sha256: Sha256Digest::from_bytes([8; 32]),
        media: MediaType::new("application/octet-stream")?,
        filename: FileName::new("edgebox.img.xz")?,
        encryption: None,
    }],
}, &ci)?;
let head = Signed::sign(&Head::first(&release, now, now + 7 * 86_400), &ci)?;

// Client. The namespace comes from the user, not from the server.
let namespace: NamespaceId = public(&owner).namespace().to_string().parse()?;
let verifier = Verifier::new(namespace, Policy::default());
let resolved = verifier.resolve(
    Signed::open(authority.envelope())?,
    Signed::open(head.envelope())?,
    Signed::open(release.envelope())?,
    &ResolveRequest {
        name: &name,
        accepted_authority: None, // from saved state
        accepted_head: None,      // from saved state
        minimum_head_seq: None,
    },
    now,
)?;
assert_eq!(resolved.release().id(), release.id());
# Ok(())
# }
```

## API

### Sign and open

| Call | Use |
|---|---|
| `Signed::sign(&record, &signer)` | Validates, signs, then opens its own output. Fails on a P-256 key, a faulty signer or a non-owner signing an authority |
| `Signed::<R>::open(bytes)` | Strict decode of one kind |
| `AnySigned::open(bytes)` | The same checks for an endpoint that accepts several kinds. Refuse `Upload` where records are committed: it is an intent |
| `Signed::to_text`, `from_text` | `b64:` form for `Mjolnir-Upload-Intent` |
| `.record()`, `.id()`, `.signer()`, `.envelope()` | Fields, record ID, key, exact bytes to store and serve |
| `Authority::first`, `following` | Fill in namespace, sequence and predecessor |
| `Head::first`, `following` | The same. Update, renewal and rollback all use `following` |

Text and digest types (`PublicationName`, `FileName`, `NamespaceId` and so on)
validate when constructed. IDs parse and print as base58. `Sha256Digest` and
`SourceCommit` print as hex.

### Configure

`Verifier::new(namespace, policy)` holds the owner and the time limits. There is no
default owner. `Policy::default()` has the draft D13 values, and every field can be
changed:

| Field | Default |
|---|---|
| `clock_skew` | 5 minutes |
| `max_authority_lifetime` | 400 days |
| `max_head_lifetime` | 90 days |
| `max_retention` | 400 days |
| `max_upload_lifetime` | 5 minutes, plus skew |

`expires` itself is set by the signer in each record. The policy is only an upper
bound. A client with a shorter bound than the service refuses heads that the service
accepted, so set both together.

Windows are half-open: a record is refused from the second it expires. Skew only
allows for dates slightly in the future.

### Service

| Step | Call |
|---|---|
| Load the authority | `verifier.authority(signed, now)` returns `CurrentAuthority` |
| Accept an upload | `authorize_upload(&intent, &UploadRequest { audience, root, length }, now)` |
| Commit a release | `authorize_release(&release, now)` |
| Commit a head | `authorize_head(&head, now)`, `check_head_target(&head, &release)`, `check_advance(current, &head)` |
| Serve a head | `authorize_head(&head, now)` again. This is what stops a removed or expired delegate |
| Commit an authority | `verifier.authority(..)` and `check_advance(current, &next)` |
| Commit a withdrawal | `authorize_withdrawal(&withdrawal, now)` and `check_withdrawal_target(&withdrawal, &release)` |
| Recover a receipt | Prove possession of a key, then `permit(&key, &name, Operation::Upload, now)` |
| Replay a commit marker | The same calls, with the marker's acceptance time as `now` |

`check_advance` returns `New` or `Unchanged`. `SequenceConflict` carries the current
sequence and ID for the `409` body. Run it inside the transaction that advances the
sequence.

The service must still do these itself:

- Spend each nonce once, before reading the body.
- Check receipts, proof indexes, pins, quotas, withdrawal and `allow_restricted`.
- Refuse a different envelope for a committed release or withdrawal ID. Compare
  `envelope()`. `check_advance` does this for authorities and heads only.

### Client

`verifier.resolve(..)` runs the D17 checks. Before requesting an artifact, durably
save `authority_checkpoint()` under the namespace and `head_checkpoint()` under the
namespace and name. On `VerifyError::Conflict`, keep both envelopes.

Then pin the release ID, root and length. Before each start, resume and final
publication, fetch the release by ID and call `check_pinned_release`. Do not resolve
again.

With no saved state, an old head that has not expired is accepted. Only
`minimum_head_seq` closes that gap.

### Errors

`EnvelopeError` means bad bytes, `VerifyError` means a good record that is not
acceptable here and now, `SignError` means signing failed. Messages contain no text
from the input. `Debug` output hides nonces.

## Wire format

```text
record_bytes = dCBOR map, with "v": 1 and "kind"
payload      = dCBOR(["mjolnir-blob-publication/v1", kind, record_bytes])
signature    = Ed25519(payload)
record_id    = BLAKE3(payload)
envelope     = dCBOR({"pub": {"alg","key"}, "rec": record_bytes, "sig": {"alg","sig"}})
```

`record_id` covers neither the signature nor the signer. A client that pins an ID has
pinned the content, whoever signed the copy it received.

D8 lists the fields. It leaves some details open, and this crate fixes them as follows.
Review these before the first production signature, because a later change needs a new
record version:

| Item | Rule |
|---|---|
| `delegates[].key` | 32 raw bytes. `{alg, key}` appears only in the envelope |
| `names`, `ops` | Strictly ascending by bytes, no repeats, at least one |
| `ops` values | `head`, `release`, `upload`, `withdraw` |
| `delegates` | May be empty. One entry per key. The owner key is refused |
| `commit` | 20 or 32 raw bytes. Omit it if unknown |
| `role` | Same pattern as `name` |
| `version` | `[A-Za-z0-9][A-Za-z0-9._+-]{0,63}` |
| `visibility` | `public` or `restricted` |
| `reason` | 1 to 256 printable ASCII characters. It is public |
| `aud` | 1 to 255 printable ASCII characters without spaces, compared exactly |
| `encryption` | `{scheme, params?}`. `scheme` matches `[a-z0-9][a-z0-9./-]{0,63}`. `params` is 1 to 1,024 opaque bytes |
| Repeated `root` in a release | Allowed if length and SHA-256 also match |
| Envelope size | 64 KiB record plus 256 bytes |

A client also refuses a head at exactly the next sequence whose `prev` is not the head
it accepted. D17 allows gaps, and those are still allowed.

## Vectors

`tests/vectors/v1.json` has all five kinds and a negative case for each rejection rule.
`interop/vectors.py` writes it with its own CBOR encoder and different BLAKE3 and Ed25519
libraries. The Rust tests build the same records from typed values and compare every
byte. The Python side checks encoding and signing. It does not implement a verifier.

All seeds in the vectors and tests are public.

## Not here

Commit markers (D10), the framing of the `resolve` response (D14), the receipt format and
the signed request for receipt recovery (D5). The design does not fix the bytes of the
last three.
