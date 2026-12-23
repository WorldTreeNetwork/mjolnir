# mjolnir-blob-reclaim

Read-only planner for D12 object reclamation (`add-blob-publications`,
`mjolnir-weew.9`). It asks every supplied catalog for `root_reference` and
refuses a root while any required attestation is missing or any hold remains.

It does not delete, hide, list, or restore objects. It opens no socket, reads
no system clock, and loads no key. AGPL-3.0-or-later, in its own workspace.

```sh
cargo test --locked --manifest-path native/mjolnir_blob_reclaim/Cargo.toml
```

## What a plan means

`plan_catalogs` is the only operation. `Decision::DryRunEligible` means the
local evidence supplied at one timestamp is consistent with D12. It is not a
credential, not a marker, and not permission to change B2 or SQLite.

A candidate needs all of the following:

- The target is an object root. Publication records are never candidates.
- Inventory attestation says the catalog list is the full namespace set, and
  the exact namespace identities match. An incomplete or omitted inventory blocks.
- Receipt scan is present and fresh (within five minutes of `at`). A stale or
  omitted scan blocks. The planner does not treat a missing scan as "no receipts".
- No catalog reports `in_progress` (admission or reservation).
- No catalog `until` is still in the future (a pin, unless a fresh receipt
  explains that end). Ends inside the last 7 days are grace, not eligibility.
- No catalog `recovery_hold` is still in the future.
- Private grants and read leases are explicitly attested, and none are active
  for the root. An omitted list blocks. Explicitly ended holds retain the same seven-day grace.
- Late writes are explicitly attested as none through `at`. A seen write, or a
  witness that stops before `at`, blocks.

Omitted sections are injected as missing evidence and the plan fails closed.

## Remaining B2 version and restore gates

Not implemented here, and a dry-run plan does not pass them:

| Gate | Still required before any future hide |
|---|---|
| Versioned bucket | Operator proof that the managed bucket has versioning on. This crate never calls B2. |
| Exact version | Hide one confirmed version id of this root's object bytes, never a prefix or a journal key. |
| Hide, not delete | D12 hides the version. The bucket must keep hidden versions for 30 days. |
| Restore | A hidden version must still be restorable through that window. No restore client exists here. |
| Reclaim key | List and hide credentials stay out of this process. The serving key must not gain them. |
| Journal | Commit markers and envelopes are records. They are out of scope and must not be hidden. |
| Multipart | Incomplete multipart uploads are a lifecycle concern, not a catalog `root_reference`. |
| Race with upload | After a future hide, an upload of the same root waits or gets `503`, and no receipt may name a missing object. This planner cannot mark the catalog. |

`plan_holds` evaluates the same rules on `RootReference` values already read
from catalogs. Production code should use `plan_catalogs`, which performs the
read itself.
