# Targeted architecture recheck — add-rust-builder-lifecycle, round 2

> **ADVISE:** accept
> **READER:** astra-arch-review
> **SPAWN:** T3 delegate_task fresh Astra medium round2

Node: `mjolnir-fj6y.1`. Disposition: `pass` for the architecture contract.

Initial architecture author: Fable 5.2, Claude. Sol, OpenAI, amended the
contract under orchestrator direction and round-one findings. The user
selected this fresh Astra medium reader with that amendment authorship
explicitly disclosed. This reader authored no contract and is not accepting
its own work. This is the requested targeted recheck, not a second blind read.

Read the first Astra review and Jev's `read-again` residue result, then the
current proposal, design, tasks, delta, steer and ADR 0022. Rechecked the
relevant living `guest-lifetime` requirements, Storage restore, generic trash
route and StateStore loader. No runtime experiment was run.

## R1 resolved: restored identity is separate from the effective name

D9 and the new delta requirement specify the outcome of the original failing
sequence: dispose A, create B with the same owner/name, generically restore A.
B keeps the effective binding. A retains its builder_id, vm_id and workspace,
clears disposal only on positive restore evidence, and has a null effective
binding with `name_conflict`. Both workspaces survive; A consumes owner capacity
and its live/starting/unknown scope consumes running capacity. A cannot acquire
a lease; old leases remain subject to D7 death proof.

The owner has an explicit owner-checked id selector for info/stop/dispose,
without granting conflicting-record start/ensure/lease. Once the name is free,
serialized settlement reuses the existing VM; multiple restored contenders
use `(created_at, builder_id)` deterministically. Full known-record observation
precedes name/capacity admission, serialized with reservations, so a check of
only the requested live name is no longer a conforming implementation.
The delta includes both the generic-restore/name-reuse sequence and ensure race.

This answers the identity and accounting rule, rather than merely promising
that views reconcile. The generic route in `lib/mjolnir/api/router.ex:430`
continues to restore through `lib/mjolnir/storage.ex:115` independently; the
contract deliberately permits that and handles the resulting state. Generic
VM operations may exceed builder admission limits; subsequent builder
admission must observe the excess without evicting either workspace.

## R2 resolved: unknown authority cannot become an empty inventory

D1 and the new unknown-authority delta requirement now require a complete,
validated inventory before opening builder admission. Undecodable identity,
duplicate binding, unreadable directory or unresolved quarantine closes the
whole store, including reads, mutations and lease acquire/release. This covers
unknown owner/name, for which a per-record reservation would be insufficient.

Quarantine preserves evidence plus a persistent blocking marker across restart;
failed marker writes do not permit startup. Runtime uncertain persistence closes
the same gate. Reopening expressly requires operator repair/reload of the full
validated inventory and settlement of possible reservations/executions. Thus
neither deleting quarantined bytes nor an automatic restart/retry is a valid
substitute for repair. Missing authority authorizes no kill, trash, resume or
recreation, and VM labels cannot reconstruct it. Authorized generic VM actions
remain outside this builder-store gate.

The source comparison matters: `lib/mjolnir/state_store.ex:372` currently treats
some directory failures as an empty map, and its malformed-record path
quarantines and returns `:ok`. Copying that behavior would violate D1 despite
its introductory “same shape” description. The new contract is explicitly
stronger. It is consistent with the living guest-lifetime rule that unreadable
authority is not permission to kill or cold-resume a guest. The corrupt-record
restart scenario and outstanding tests make the required refusal observable.

## Non-blocking consistency notes

These are editorial residue; none needs another architectural decision:

- D1's field list and the first delta requirement still describe uniqueness in
  terms of `name`. D9's explicit effective-binding/original-name distinction
  governs conflicts; duplicate original names are not duplicate authority.
  Likewise the older D2 state list is supplemented by D9's `name_conflict`.
- D11's abbreviated route order should point to D1's authority gate and D9's
  full-inventory settlement before admission. Its early name resolution cannot
  authorize a stale binding, nor can its generic capacity step prevent the
  explicitly supported id-selected stop/dispose that releases capacity.
- The older delta resource paragraph sounds like an unconditional host cap.
  D5, D9 and the revised ADR explicitly limit enforcement to builder admissions
  and preserve generic operations. Keep that scope in implementation and docs.
- Proposal preparation still says no inbound dependencies; ADR still says
  review is owed and lists only three hypotheses. Current tasks/design and the
  actual bead dependency establish fj6y.6 and H1–H4. CLI restore examples still
  omit the required disposed builder id; emit it as D9 requires.

## Gates and handoff

Checked only `Fresh advise after preparation` in tasks.md. No new material
finding or owed contract box. Existing implementation and verification boxes
remain unchecked. Acceptance does not establish runtime durability or enable
act immediately.

Root DECISION 5 and the actual `mjolnir-fj6y.1 -> mjolnir-fj6y.6` dependency
require isolated Linux fixture evidence before spikes/act. Existing production
on archbox is excluded. After that prerequisite, run must complete H1–H4,
including crash-gap fencing, before act. No macOS mock or feature-off default
substitutes for that evidence. No delegate, implementation, commit, fold,
push, branch change or production action was performed by this reader.

## Reviewed contract reference

HEAD: `96cfa3878369134a3597994ac25f652915fca70c`. The contract is uncommitted;
HEAD alone does not identify the reviewed content. SHA-256 manifest below
captures all six contract files before the sole task-marker update.

```text
6ce6910bcc57164f5c64dfb97f63235db62c60a12eb86c5f97ae7cd11d26886c  openspec/changes/add-rust-builder-lifecycle/proposal.md
a31af7c149ae5936c19bf4a37950fe6f6d252bfb6a499c386b674d708ab0a9ff  openspec/changes/add-rust-builder-lifecycle/design.md
6f9258ee2d5e24452cc242eafd04376284ded2bcfd5c0058086b356f8de11512  openspec/changes/add-rust-builder-lifecycle/tasks.md
8aeeb41887945da1c3e7ee4339054c3c99647b3632c713ac8a75c7ee09d35301  openspec/changes/add-rust-builder-lifecycle/steer.md
94594e1270dfaf68d96116552591b62db2fd77fe2f2d5a42fb5e71c8cf2a8135  openspec/changes/add-rust-builder-lifecycle/specs/rust-build-server/spec.md
92b33c575e4de778b88c6bd7b87e89e166a1a07ffff2bca1ab4c63613ddd4891  docs/decisions/0022-rust-builder-lifecycle.md
```

Manifest SHA-256 (UTF-8, LF after every line): `007215f7c0b989e0aefa454237b01e91623583c81b85d1d2bf147798b39dbb71`.
Post-review tasks.md SHA-256: `025cc38bc6538c0937904eaa27af8ef1f47cfe7c180ad91d6d4ced21ee18471d`.
