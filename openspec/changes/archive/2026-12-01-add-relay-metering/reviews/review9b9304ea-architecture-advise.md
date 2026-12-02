# Production carry architecture review

> **ADVISE:** send-back
> **READER:** gpt-6-astra, fresh user-designated review sub-agent
> **TARGET:** 9b9304ea7043d7d688bfc9b33058f5ae163711a0
> **SCOPE:** carry architecture and staged acceptance; docs/bead only

The direction is sound, but three concrete contract gaps prevent plan acceptance. This is not a rejection of scoped feasibility accepted at `344b4cb5` for `5e37a0dd`. That finite matrix and its scripted/injected/runtime-reported limits remain accepted. No new behavioral proof row is requested. Absence of a stripped production patch is not itself an architecture blocker: specify its later acceptance gate rather than claim the evidence bundle is the shipping artifact.

## Findings

### C1 — Separate carry construction, reproducible artifact acceptance, and product activation

`carry/proposal.md:9` proposes a private revision of the upstream URL; `carry/design.md:46–49` proceeds from this review to activation combining that revision and product wiring. Neither supplies a fetch location/packaging contract for an unpublished object nor explicitly gates the product pin on a reviewed, buildable immutable runtime artifact. A local commit at an upstream URL does not make the object accessible to clean CI. Publishing a private fork or pushing upstream is not authorized by this preparation.

The single-tree intent in `carry/runtime-vs-fixture.md:48–54` is necessary but insufficient as a resolution recipe. The actual relay manifest directly uses upstream rev `4a6f52248` and a **path dependency** on vendored webrtc (`native/mjolnir_relay/Cargo.toml:27–36`). Both iroh-live `747b1bd`'s workspace manifest and `native/vendor/moq-webrtc/Cargo.toml:34–39` also request the old upstream source/rev. Changing only direct relay dependencies leaves transitive requests unresolved against the carry. The current lock includes further moq packages such as moq-json, moq-quic and moq-sock; the nine-name inventory is not the complete resolution closure. The existing webrtc source is deliberately modified for ingest; identical revision labels alone do not preserve that delta.

Minimal amendment: state the chosen source-redirection/patch strategy for **all used packages from the old source**, retaining one webrtc path and its ingest delta; require a locked graph showing one package identity per shared moq crate across relay, iroh-live and webrtc. Keep iroh-live `747b1bd`/iroh 1.4.1 unchanged. Name a later artifact gate: exact upstream base, runtime patch/tree/commit hashes, manifest/lock changes, runtime versus instrumentation inventory, feature-off compile and integrated consumer compile. Require acquisition from a clean CI checkout without an author's local Git objects or mutable path override. An authorized fetchable private source or a reviewed reproducible repository-contained packaging route can satisfy this; choosing/publishing a new source needs its own authorization. Do not demand that build now or move the product pin to demonstrate it.

Retirement must mean replacing the carry only when the upstream replacement preserves the accepted runtime behavior and the unified graph, then removing the obsolete patches/NOTICE entry. A private rev alone is not a retirement condition. Rollback must restore the compatible manifest/lock/patch set together with the old pin and flag-off state, preserving the existing webrtc ingest work.

### C2 — Reconcile reservation lifetime, debt retention and late settlement

`carry/design.md:28` says late settlement subtracts debt only, outstanding must be zero after the session's last release, and debt lasts until a snapshot records it. The parent design's Payload bucket contract instead retains accounting ownership past session-slot release and adds observed settlement to cumulative egress exactly once. Export is a copy, not permission to erase accounting. The carry wording permits losing late-delivered totals or resetting unresolved debt on export.

Minimal amendment: explicitly preserve `reserved = settled + terminally_released + outstanding` (or give the equivalent with a separate parked-debt term), distinguishing session/pull slot release from reservation termination. Late settlement increments the settled cumulative once and reduces unresolved accounting without a second residue debit or refund. Only confirmed terminal remainder releases credit. State when an unobservable reservation becomes aggregate debt, whether any later receipt remains valid, and how stale/reused receipts cannot affect another range. Snapshotting cannot erase debt/counters or authorize receipt reuse.

Give concrete count/byte bounds for retained live reservation/receipt state and an explicit fixed-size aggregate policy for permanently unresolved debt, with checked overflow behavior and refusal at capacity. The 64 live-session cap and a refilling byte bucket alone do not bound retained state across reconnects. Preserve the accepted checked/widened refill and fractional-credit rules; a fixed owner row must not conceal an unbounded token registry. These are product-contract obligations already called out in the finalcheck, not a demand to repeat Writer/FETCH proofs. Rollback/restart must terminate the old accounting generation, not refund or settle old tokens into the new book; final snapshot is best effort and a restart loses in-process counters.

### C3 — Explicitly inherit the accepted export contract

`carry/design.md:42` bounds a batch and pending snapshot count but calls export a complete generation. A process generation contains many snapshots. These words do not distinguish partial batches from two snapshots in the same generation, and two pending snapshots do not bound bytes without a whole-snapshot bound.

The required contract already exists in parent `design.md:172–182`: 16 MiB construction accounting including copied data and encoded JSON; reserved all-owner summaries at most 4 MiB; omitted room detail before overflow; serialized whole snapshot at most 16 MiB; batches at most 4 MiB including headers; at most two completed pending, one constructing, one transmitting; bounded serializer/output overhead and output timeout; process_generation plus increasing snapshot_id, batch_index/total_batches and final completion marker; no cross-snapshot merge; partial output discarded; once-per-snapshot export_failures without changing account totals. Minimal repair is a normative link adopting that exact section, with the carry summary explicitly subordinate to it. Preserve root/slot generations, truncation metadata and final best-effort export. This asks for no new export design or runtime evidence before architecture acceptance.

## Preserved decisions and staged implementation acceptance

Full canonical 32-byte owner identity, 4096 hard maximum/no eviction, at most 64 full-root breakout slots, owner-wide quotas, setup-owned admission before SETUP OK, and request-local terminal Unauthorized fit the accepted contract. The u64 observer account must remain a collision-free handle for the full identity, never a truncated owner hash. Keep the parent's room replacement/collapse event semantics, rather than interpreting “sets rooms_collapsed” as a boolean.

The runtime/instrumentation inventory correctly excludes scratch bins, injection, trace accessors, report barriers and historical refusal generation from production/default builds. MIT OR Apache-2.0 for moq/webrtc and host AGPL boundaries match the repository's VENDOR/NOTICE records; preserve attribution when the actual carry lands. No new lite-06 wire field; enforce the supported profile before listen. Loopback Iroh acceptance does not become a public-network claim.

Implementation acceptance must cover the product book and integration, not substitute the fixture Book: checked refill and zero-residue admission, bounded retained accounting, cross-transport session/pull enforcement, independent-owner counters, and bounded complete export. Preserve flag-off behavior and the accepted `mint_iroh` partial phase. Before adding a full phase, name its exact supported configuration and matching relay/mint validation; omitted/unknown phases and invalid numbers must keep refusing new work. Do not silently reinterpret the current partial flag as full enforcement. Existing accepted boundary fixtures are regression inputs, not a reopened proof matrix.

Gates remain separate: (1) amend C1–C3 and fresh architecture accept; (2) explicit parent authorization for carry construction/integration scope; (3) concrete immutable artifact acceptance and CI acquisition/identity verification **before product pin movement**; (4) staged product implementation acceptance. Publication requires separate authority; deploy, fold and bead closure remain outside this review. Keep `mjolnir-rurh.4` open.

## Validation and limits

Read carry files, amended proposal/design/tasks, ADR 0021, accepted finalcheck, living relay/auth contracts, actual relay/vendor manifests and lock, local pinned iroh-live workspace manifest, VENDOR and NOTICE. Independently matched all 31 script entries (order, strip level, lengths and SHA-256) to the accepted finalcheck manifest and repository bytes. `sh -n carry/apply-evidence.sh` passes. No clean overlay application or Cargo build was rerun; prior compile/runtime evidence retains its attributed status. The apply script validates overlay hashes, not a stripped runtime tree; its archive allowance and lack of dirty-tree rejection also mean callers must supply an independently verified pristine base. Do not use its success message as artifact acceptance.

Only this review and owed review tasks are changed; findings are tracked on the existing bead. No source, pin, vendor, deployment, upstream publication or closure; unrelated work preserved.
