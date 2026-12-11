# Independent architecture review — add-rust-builder-lifecycle

> **ADVISE:** send-back
> **READER:** astra-arch-review
> **SPAWN:** T3 delegate_task fresh Astra medium

Node: `mjolnir-fj6y.1`. Disposition: `task-red`.
Initial architecture authorship remains Fable 5.2 (Claude). Sol (OpenAI)
subsequently reconciled the contract under orchestrator decisions. The user
expressly selected this fresh independent Astra medium reader despite that
amendment vendor overlap. This reader authored none of the reviewed contract.

Architecture review only: no implementation, runtime guarantees, or completed
spikes are claimed. Only this review and owed tasks were written; no banner,
ADR, implementation, branch, commit, push, fold, or delegation was changed.

## Blind independent take

Recorded before reading the full proposal, design, tasks, delta, steer, or ADR0022.

1. Pin builder identity to a durable owner/name/VM association; restart must not create another workspace accidentally.
2. Pin suspension to durable non-running intent before signaling the whole guest scope, preserving the existing rootfs.
3. Refuse treating absent GenServer registration as proof that the VMM and every virtiofsd have stopped.
4. Pin one build writer to server-owned durable fencing; client disappearance or lease expiry alone cannot prove its commands stopped.
5. Refuse automatic restart, generic revive/reboot, or trash restore bypassing builder lifecycle and admission gates.
6. Pin disposal to confirmed scope death followed by recoverable storage handling before deleting authoritative records.
7. Pin owner authentication before name lookup effects or resource mutation, including operator ownership stamping and snapshot inheritance.
8. Pin memory admission and disk accounting to retained resources across restart; failed creation must not leak reservations or destroy data.
9. Refuse a Rust OS-base catalog entry or accidental coupling to deploy layer identity; toolchains belong above the OS root.
10. Accept cold restart instead of preserving RAM as a scope tradeoff, provided workspace durability and explicit failure states are honest.

## Comparison and steelman

D6 answers the central stop-order concern: stopped intent precedes signaling,
park preserves both rootfs and StateStore, and completion requires full scope
teardown. D7 answers the dangerous lease-expiry shortcut: durable fencing
precedes termination, errors retain the lease, and process-tree death or owned
scope death is required before a successor. These are good contractual gates,
not evidence that the current substrate already supplies them.

D1/D5 provide a sensible separate authority for leases and cross-name atomic
reservations; keeping them out of rebuilt VM runtime avoids a real source-code
trap. D3/D4 preserve OS/toolchain separation and owner authorization. D9's
stopped-intent restore option fixes the builder route's current automatic
running-intent publication order. Bounded asynchronous disk measurements and
no idle park are proportionate to this scope.

I revise blind point 5 in light of explicit steer: generic authorized VM actions
are deliberately supported and builder admission is not a global generic-VM
cap. I do not require forbidding those actions or replacing the VM lifecycle.
However, their results still need a defined identity reconciliation rule, and
the builder authority must survive unreadable-store handling safely. Those two
concerns remain unanswered below.

## Material findings

### R1 — Generic restore after name reuse has no valid identity settlement

References: design D2, D9 and D11 (especially the `mj trash restore` event row);
delta requirements “owner-scoped named record”, “Disposal is recoverable” and
“Builder state follows the VM”; `lib/mjolnir/storage.ex:114` and
`lib/mjolnir/api/router.ex:430`.

Concrete sequence: dispose builder A named `desktop`; ensure creates B with
that same owner/name and a different VM id; restore A through the explicitly
supported generic trash route. That route moves A's rootfs back and republishes
its VM record without consulting the Builder coordinator. The builder restore
route's `builder_name_taken` check does not participate. Even if `:never`
subsequently leaves A stopped, its workspace is restored and its VM can be
revived directly.

D2 has no settlement for `disposed_at` set with rootfs restored under `@vms`
and the name now occupied. Clearing the marker yields two non-disposed builders
with the same owner/name; retaining it leaves a restored VM represented as a
disposed builder outside the live-name/count rules. “Live names win” only
settles lookup between a live and a genuinely disposed record, not this case.
The event row promises `stopped` or `starting` without resolving that conflict.

Required contract change: define the identity, name-index, accounting and
lease settlement for generic restore/revive of a disposed builder, including
name reuse and concurrent ensure. Preserve the authorized generic action and
both workspaces; do not silently overwrite either record or destructively
undo restore. The author must choose and state the supported conflict outcome
and how the owner addresses it. Add a scenario that distinguishes it from the
builder restore route's refusal. This changes an identity/transition rule,
not a wording preference. The running-limit bypass through generic operations
is already an accepted scope limit and is not itself this finding.

### R2 — Quarantine can erase the authority needed for admission fencing

References: design D1 (JSON authority, ETS mirror, unreadable files quarantined),
D5 (unknown reservations consume capacity), D7 (durable lease/recovery fence),
and the Builder Store/startup tasks. Compare the living `guest-lifetime`
requirement that unreadable authority must not be treated as permission to
resume or destroy a guest.

Concrete sequence: a builder has a live scope and an open lease or unfinished
reservation; the service restarts and its builder JSON is unreadable. D1 says
to quarantine it, but does not say what authority remains in the rebuilt
indexes, whether startup admission waits for full inventory, or what refuses
ensure when owner/name/vm_id cannot be decoded. VM labels explicitly cannot
supply authoritative identity. D5's unknown-state accounting works for a known
record/reservation; it does not specify how a quarantined, undecodable record
continues to occupy a name or capacity. Dropping it from ETS can therefore
admit another named workspace or lose an outstanding reservation while the
original scope survives.

Required contract change: define a fail-closed startup/admission rule for
unreadable builder files or an unreadable/incomplete store inventory, including
unknown owner/name and outstanding lease/reservation state. Quarantine must
not make authority equivalent to absence or permit recreation; no automatic
kill/trash is justified by this uncertainty. State the condition that permits
normal admission to resume and add a restart/corrupt-record scenario. The
implementation mechanism is the author's choice; a new database or parallel
VM lifecycle is not requested. This changes the durability/admission gate.

## Non-blocking observations

- The ADR's unconditional memory-bound statement is broader than D5's explicit
  generic-operation exemption; the latter is the reviewed scope. Align the
  explanatory statement when amending, without broadening enforcement.
- The startup task says to finish disposal and leave everything else to derived
  state, whereas D7/D11 require retrying fencing and interrupted restore and
  provisioning. Carry those already-required transitions into the task when
  preparing implementation; this is not a separate design objection.
- CLI restore examples omit the required disposed builder id. Keep that id in
  the actual emitted recovery command. This is a nit, not a send-back gate.

## Verification boundary

H1–H4 and all implementation tests remain owed. `run` must spike the unverified
hypotheses before act. Runtime crash experiments require a dedicated Linux
KVM/BTRFS instance with no unrelated work; this macOS review ran none. Missing
runtime evidence is not a failure of this pre-implementation review, and the
feature-off/defaults language is not a substitute for those gates.

Fresh advise after preparation remains unchecked. The two owed boxes below
are contract amendments, not instructions for this reader to implement fixes.

## Contract reference

Reviewed HEAD: `96cfa3878369134a3597994ac25f652915fca70c`.
The contract files are uncommitted, so HEAD alone does not identify this review.
The following SHA-256 values identify their exact reviewed bytes, with
`tasks.md` captured **before** this reader appended owed boxes.
Aggregate SHA-256 over the UTF-8 manifest below (each line ends in LF):
`86ac8571ac663416f0cbaefa32e13154144d3c640b449a9ca83a087783c49e72`.

```text
6ce6910bcc57164f5c64dfb97f63235db62c60a12eb86c5f97ae7cd11d26886c  openspec/changes/add-rust-builder-lifecycle/proposal.md
1efb757af2fce245341b482eb3f681b28e70a342f74446aa4653318b107ac251  openspec/changes/add-rust-builder-lifecycle/design.md
b2cd59c23474f98aaa98d41d82422bdebaf8d91c38d8b8c4bcaba0c1d1d422da  openspec/changes/add-rust-builder-lifecycle/tasks.md
8aeeb41887945da1c3e7ee4339054c3c99647b3632c713ac8a75c7ee09d35301  openspec/changes/add-rust-builder-lifecycle/steer.md
b15f54a95bbe2baa3c6c9cfdb504533a01b1691b12c925e89a51c3c7218301e5  openspec/changes/add-rust-builder-lifecycle/specs/rust-build-server/spec.md
00e3fa1e51bceee69d3bc9942a99c61aec4c75a7b053f5c01c906afc333956db  docs/decisions/0022-rust-builder-lifecycle.md
```
