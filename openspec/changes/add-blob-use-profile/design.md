# Design — blob-use profile

Pins below were read in the working trees on 2026-12-23. Re-read them at
implementation. Nothing here is a claim that another repository has adopted
the profile.

| Source | What it actually is |
|---|---|
| `identikey-protocol/docs/standards/identikey-capability-v1.md` | Draft agency spec. Biscuit, Ed25519 authority. Holder check is specified for the secret-redemption profile only. `token_identity = Blake3(domain \|\| 0x00 \|\| raw_token_bytes)`. `domain` is a caller string. |
| `crates/identikey-capability` | `decode_bearer` / `encode_bearer` (`biscuit:` + standard base64). `parse` rejects a `holder` fact or a rule whose head is `holder`. `holder_fingerprint` is Ed25519 only: `Blake3(dcbor({"alg":"ed25519","key": 32 bytes}))`. `authorize` injects `holder/1` and allows `right/2`. |
| `identikey-auth-challenge-v1.md` | `Challenge` keys are only `v`, `aud`, `nonce` (>= 16 bytes), `iat`, `exp`. Signing payload is dCBOR `["identikey-auth/v1", "challenge", chal_bytes]`. A `Response` proves possession. It is not a grant. |
| API Proxy `openspec/specs/blob-transfer/spec.md` | Living. No adopted profile means `AuthorizeRead`, `RenewRead`, and `BeginImport` fail closed. |
| API Proxy `crates/blob-transfer/src/auth.rs` | `#[cfg(not(test))]` returns `ProfileMissing`. Test verifier requires `profile == "synthetic-blob-use-only"`. Signing bytes are `b"identikey/blob-use/v1\0"` plus postcard `Binding`. Holder bytes in that token are a raw Ed25519 verifying key, not an auth-challenge fingerprint. `ReadScope::normalize` group-aligns ranges; `authorize_read` then rejects the proof unless the submitted scope already equals that normalized value, so a grant is not silently widened. |
| `native/mjolnir_blob_door/src/gateway.rs` | `Policy::authorize` → `Option<Grant>`. `Grant` is `length`, half-open `intervals`, `principal`, `expires_at`. `covers` does not expand. Timeout 2 s. `Ok(None)`, `Err`, timeout, and an invalid grant all become `404` `not-found`. |
| `proof_stream::effective` | Clips at EOF. Rejects a start or end that is not a multiple of 16 KiB, except an end equal to the object length. It does not round outward. |
| `openspec/specs/biscuit-runtime/spec.md` | One durable Ed25519 mint root. The biscuit crate exposes no HTTP and is not a second mint path. |

## D1. Two profiles, not one wire

The proxy test token and this profile do not interoperate, on purpose.

- A `synthetic-blob-use-only` postcard blob presented to the door is not a
  Biscuit. `Biscuit::from` fails. The door returns denial and reads no bytes.
- A `mjolnir/blob-use/v1` biscuit presented to API Proxy does not satisfy
  the test verifier, and the release build never calls that verifier.
- The door domain string is `mjolnir/blob-use/v1` (no NUL). It is the
  `domain` argument to `identikey_capability::token_identity`. It is not
  the proxy prefix `identikey/blob-use/v1\0`.
- `token_identity` hashes the exact bearer token bytes after standard-base64
  decoding. The door does not parse and re-serialize before hashing.

No code in this change writes to API Proxy or to `identikey-protocol`.

## D2. Audiences

| Audience | Credential | Holder proof |
|---|---|---|
| `mjolnir-blob-holder` | `Authorization: Bearer biscuit:<standard-base64>` | Required |
| `mjolnir-blob-share` | `Authorization: Bearer share:<64 lowercase hex chars>` | Absent |

The share credential is 32 random bytes, hex-encoded. The door stores
`Blake3(b"mjolnir/blob-share/v1" || handle)` and compares in constant time.
The handle is not a Biscuit, not a macaroon, and not placed in a URL, a
cookie, or a log line.

A biscuit on the share audience, or a share handle on the holder audience,
is denial. A secret-tokenator redeem token (`right/2`, commit domain
`mjolnir/secret-commit/v1`) does not match `blob_profile("mjolnir/blob-use/v1")`
and is denial. A proxy-use token is not a blob grant.

## D3. Authority and evaluation

Require a configured mapping of namespace and service instance to issuer
public keys. Default to an empty mapping. The door never mints. Use the
existing mint root only where explicitly configured. Verify the chain with
`identikey_capability::parse`. The library's `authorize` helper checks
`right/2` and cannot enforce this profile on its own.

The signed authority contains exactly one of each of the following facts.
Strings are UTF-8. Integers are nonnegative signed 64-bit Biscuit terms.
Reject duplicates, unknown terms, rules and third-party blocks.

```
blob_profile("mjolnir/blob-use/v1")
blob_aud("mjolnir-blob-holder")
blob_service("<configured stable service id>")
blob_ns("<1..128 bytes, no NUL>")
blob_grant("<issuer-generated random 32 bytes as lowercase hex>")
blob_op("read")
blob_budget(<positive cumulative byte ceiling>)
blob_epoch(<policy generation>)
blob_exp(<Unix seconds>)
```

Also require one resource from D6 and exactly one authority check pinning
the Ed25519 holder fingerprint. Reject a missing holder check even if the
presenter proves possession of some key. Optional `blob_delegate("1")`
permits a regrant request. Optional `blob_parent("<issuer grant id>")`
links a regrant to its parent. Require consistency with the issuer ledger.
An attacker must not be able to remove a holder check by retaining an
earlier unbound token.

Evaluate all blocks, with restrictive execution limits. Later blocks may
only append checks over verifier-supplied facts. V1 accepts a closed set
of predicates for holder equality, operation equality, signed target
membership, interval containment, expiry and lowered budget. Reject unknown
predicates and any checks whose effective restrictions cannot be recovered.
The verifier injects exactly one `request_op` (read or regrant), verified
holder, request target, actual selection, time and current policy epoch.
An authority fact `blob_op("read")` cannot satisfy a check requiring
`request_op("read")` during regrant. Build facts with typed arguments.
Validate all required fields and effective scope in host code too.

## D4. HTTP transport

Keep the existing gateway disabled by default. Private requests require
an authenticated confidential transport. Use loopback only for controlled
qualification. Select the audience by trusted route configuration before
parsing credentials. Reject credentials from cookies, URLs and repeated
fields. Accept one Authorization field of at most 8192 ASCII bytes. Parse
the Bearer scheme case-insensitively, require one space and enforce the
exact credential form in D2. For Biscuit, decode with `decode_bearer` and
require exact round-trip through `encode_bearer` for canonical standard
base64 padding. Never pass an unvalidated field straight to the helper.

Holder reads additionally carry one `Mjolnir-Blob-Proof` header containing
standard base64 of the dCBOR array [Response bytes, 64-byte signature].
Cap the encoded field at 32 KiB and reject noncanonical encodings. A share
cannot present this field. Require no-referrer and private, no-store,
no-transform on responses. Redact headers, challenge material, identifiers
and request targets from logs. Audit only decision category, time, an opaque
audit id and charged byte count. Principal limits use verifier-derived ids.

## D5. Holder proof

Issue a complete canonical auth-challenge v1 Challenge at the proposed
loopback challenge endpoint, never just a nonce. Use a 32-byte random
nonce, expiry within 30 seconds and an audience specific to the service
instance. Limit outstanding challenges to 64 per verifier and rate-limit
issuance without storage lookup. The local router caps each binding at eight
challenges per second, with a global limit of 64 per second in addition to the
outstanding challenge limit. Return the challenge bytes and a random
32-byte session identifier in a dCBOR pair. Bind the pair to the authenticated
transport session at issuance and verify that binding again on presentation.
A peer IP alone is insufficient. No real grants until that binding exists.
Restart discards outstanding challenges.

Require the exact issued Challenge inside the Response. Verify with
identikey-auth v1. The current qualification implementation rejects
any presentation carrying an ML-DSA signature before library verification
because identikey-auth 0.1.0 pins fips204 0.4 (RUSTSEC-2026-0682).
Never strip a signature. A patched profile may adopt PqOptional after
testing every present signature. Require
Ed25519 explicitly before calling holder_fingerprint. Inject the resulting
lowercase hex only after both signatures verify under that same classical
key. The profile signature covers the deterministic dCBOR array

```
["mjolnir/blob-use/v1", "proof", token_identity, nonce,
 "mjolnir-blob-holder", service_id, session_id, scope_digest,
 action, method, representation, root, length, start, end,
 budget, exp_unix, epoch, recipient]
```

Hashes, nonce and session id are byte strings. Other identifiers are text.
Numbers are unsigned. For read use GET or HEAD, raw or bao-g16-v1, the actual
selected half-open interval and null recipient. For regrant use action
regrant, method ISSUER, representation grant, the requested child target
and interval, and the new holder fingerprint bytes. V1 regrant supports
one child interval. Bind the effective budget and expiry. Recompute the
tuple server-side. A fallback that changes the selection needs a fresh proof.
Require atomic single-use nonce consumption through the verifier's nonce
store. Concurrent valid presentations may produce at most one grant.
An invalid second signature never authorizes a retry with a consumed nonce.

## D6. Scope and selection

Use the following closed dCBOR arrays. Intervals are sorted, disjoint,
nonadjacent [start,end] pairs. Reject noncanonical order and invalid
bounds. Root means the 32 stored-byte digest bytes. A single-object grant
has one canonical base58 blob_root, one blob_len and up to 128
blob_interval facts. Only [0,0] is valid for an empty object.

```
member = [root, length, intervals]
manifest = ["mjolnir/blob-manifest/v1", members]
scope = ["mjolnir/blob-scope/v1", service_id, namespace, resource,
         budget, epoch, expiry, may_delegate]
```

Use resource [0, member] or [1, BLAKE3(manifest bytes)]. The latter is one
blob_manifest fact in lowercase hex instead of all single-object facts.
Resolve from an issuer-authenticated snapshot with 1..128 unique members
sorted by digest bytes and at most 128 intervals in total. Reject unknown
or mismatched snapshots. Never traverse nested references. Compute
scope_digest as BLAKE3 over canonical effective scope bytes.

Select once using the gateway's raw and proof rules. Use trusted metadata
to evaluate conditional headers and full-response fallback. Reject any
disclosure outside the intersection of all restrictions. Never expand a
grant to cover a verification group. Proofs disclose sibling hashes. Use
independent encrypted objects where those hashes are confidential.
An authorized length disagreement may return 409 only after scope checks.
No authority or an out-of-scope request returns the normal missing-object
404 before any origin, index or cache read.

## D7. Delegation

Same-holder attenuation keeps the authority grant id. The raw token identity
changes and is used only for presentation binding. A different holder needs
a fresh issuer decision with the parent's proof and delegation permission.
Re-evaluate every restriction for regrant and reject any unsupported check.
Only the issuer may replace the holder binding. Narrow the child to the
approved resource, interval, time and budget with delegation disabled.
Register the child and its ancestor linkage atomically before returning
the signed root. Deny on missing lineage, cycles or depleted capacity.
The audit record binds the parent token identity, session, nonce, holder,
recipient, child scope digest, effective parent ceiling and expiry. Do not
persist bearer credentials. Parent and child spend from the same ancestor
pool. Apply the attenuated parent ceiling even when its original registration
allows more. Replace only the authority holder check. Reject later holder
or operation checks that cannot survive the handoff. Carry all other checks
unchanged or refuse issuance. Carried target checks can disclose other
roots to the recipient. Do not approve such a transfer across a boundary
that forbids that disclosure.

For D5 the scope digest is the child's. The parent token identity binds the
exact parent presentation. Idempotence means at most one child per issuer,
namespace, parent grant id and request nonce, including across restart.
Do not resend a lost token. Require a fresh challenge and issuer decision.
Never use raw token identity as a separate spending account.

## D8. Revocation and renewal

Check live epoch and every ancestor grant on each request. Revoke by stable
grant id, covering all attenuated encodings and descendants. Any individual
token revocation invalidates its grant family conservatively. Fail closed
on stale, missing or inaccessible state. Bind a response to a renewable
lease of at most five seconds and never beyond capability expiry. Recheck
at window boundaries and before expiry during streaming, otherwise stop
delivery and drop the source. A lease refresh cannot change holder, scope,
session, audience or counter. A new request requires fresh proof. Already
delivered bytes and keys cannot be recalled. The current fixed Grant does
not implement renewal. Extend the policy interface before activation.

## D9. Accounting

Ledger keys are issuer, namespace and stable grant id. Atomically reserve
against every ancestor and the effective child ceiling. Append-only Biscuit
restrictions cannot reset spent bytes. Lowered budgets compare against
cumulative spend, including prior reservations. Share handles consume the
same parent pool. Use one durable linearizable ledger across workers or
disjoint prepaid leases. A process-local mutex alone cannot enforce this.
Reject missing state after restart, arithmetic overflow and races that would
exceed any ceiling.

Authorize metadata first. Reserve before storage access for the actual body.
HEAD and conditional no-body responses cost zero body bytes. Raw costs the
selected length. Proofs reserve the exact encoded size from the checked
tree plan, including every 64-byte pair. Charge retransmissions. Settle
idempotently with a unique reservation id. Charge the entire reserve on
disconnect, crash or ambiguous completion. No refund without authoritative
proof of zero delivery. The existing gateway needs a reservation and
settlement hook extending through body drop.

The shared profile permits large objects up to the signed integer bound.
Use configured deployment quotas and 16 MiB proof windows. Preserve API
Proxy's 1 GiB object, 2 GiB session and five-minute deadline only in its
restricted adapter. None of those is a universal object or transfer limit.


## D10. Managed route boundary

The managed process maps a configured private audience to a namespace and
managed storage. Reject headers claiming proxy provenance on direct
connections. Never infer identity from loopback or forwarded IP. The managed
process must authenticate the TLS terminator and receive channel binding over
an authenticated internal transport, or terminate TLS itself. Issue challenges
on that same channel at GET /storage/auth/v1/challenge. Until then use injected
session fixtures and keep production denied. Do not expose writes there.
Use one immutable response plan for the signature, actual interval, authorization,
reservation, lease and delivery. Active grants and leases pin both stored bytes
and proof indexes. A publication withdrawal cancels release-bound access and
does not silently convert it to another public or private grant.
