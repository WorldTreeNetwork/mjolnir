# Architecture review — add-bun-microkernel-guest

> **ADVISE:** accept
> **READER:** grok-arch-review
> **SPAWN:** T3 delegated review, commit fb9664e484aeb48707418f9e5b464a76f717c1a2

**Reader:** grok-arch-review, 2026-12-06. Fresh recheck of `fb9664e484aeb48707418f9e5b464a76f717c1a2` (`Define escrow freshness for retries, restarts and redeploys`) against the V4 send-back in `reviews/2026-12-06-vsock-readvise.md`. No product code, no commit.

**Reviewed revision:** `fb9664e484aeb48707418f9e5b464a76f717c1a2`.

**Order:** proposal Why; living `deploy-secrets`; production `lib/mjolnir/vm.ex` (`build_running_record/1`, `persist_running_state/1`) and `lib/mjolnir/deploy/orchestrator.ex` (`secrets_spawn_opts/2`). Then the owed V4 sentence against `specs/bun-microkernel-guest/spec.md` and the environment section of `design.md`. V1–V3 were re-read only to see whether this commit reopened them.

`design.md` still has `## Unverified hypotheses`. `run` spikes H3 before act. H1 and H2 are decided.

## Verdict

Accept. The delta now has one binding rule for which start re-resolves, and the scenarios fail the two wrong implementations named in the last send-back: freezing every later boot, and sending the empty frame when the record is missing.

## What this pass pins

1. **Pin:** an unfinished handoff retries the snapshot taken before that listener bind. A secret change after that snapshot stays out of the retry.
2. **Pin:** a new boot writes a new snapshot of the current authorized map before it binds. Restart after the guest powers off, and redeploy of the same VM id, are new boots.
3. **Pin:** deploy's map is that owner's current app secrets, with target env keys overriding. Spawn's map is the validated `--env` or target `env`.
4. **Pin:** a missing, unreadable, or wrong-owner record fails before the listener opens. The empty frame is sent only for a record that was read and is empty.
5. **Pin:** the snapshot outside the socket directory and the metadata reference are both durable before bind. A persistence failure aborts that boot.
6. **Tradeoff:** the snapshot stays host-readable, same posture as deploy escrow at mode 0600.

## V4 — closed

Requirement "Environment snapshots follow the boot lifecycle" is the owed sentence.

A retry of an unfinished handoff reads the owner-scoped snapshot recorded before the original listener bind. A new boot, including restart after guest poweroff and redeploy of the same VM id, resolves the current authorized map into a new snapshot. Before binding, the snapshot outside the socket directory and its reference in VM metadata are durable, and a persistence failure aborts the boot.

### Unfinished handoff and new boot

Scenario "Rotation between attempts" is the discriminator. The authorized deploy secret moves from A to B after the unfinished handoff recorded A. The retry after the old VMM exits delivers A. A new boot after guest poweroff or redeploy resolves B, including when the VM id is unchanged.

That split matches the restart requirement. "A microkernel service that exits is restarted" restarts a guest that powers off because Bun exited, which is after the handoff finished. Scenario "Crash and restart" is that later boot. Reconciliation's fresh vsock handoff for a restart-eligible guest is this new boot, so it resolves the current map.

Scenario "Controller restart" keeps the other case: a live VMM is adopted without re-arming the listener, and an unfinished handoff retries with a new VMM identity and the same boot snapshot only after the previous VMM is confirmed dead.

Design's "A failed pre-ready boot may retry as a new boot" is the relaunch procedure in the next sentence: unlink, rebind, and a fresh pidfd of the API peer. The map rule is the paragraph above it, and the rotation scenario fails a relaunch that resolves B.

### Current owner-authorized map

Scenario "Resolve a new boot's map" binds the composition. For a deploy of an authorized owner and app, target environment keys override that owner's current app secrets. Standalone spawn uses only validated `--env` or target `env`, with no deploy-secrets merge.

Living `deploy-secrets` still authorizes the app file by `Policy.App` (`owner_id`) and still requires a redeploy before a Linux guest sees a new key. This delta is the microkernel exception already recorded as a non-blocker: a new boot of this kind, including a poweroff restart of the same id, resolves the current map. `secrets_spawn_opts/2` remains the Linux `:managed` enroll path. This guest does not use it.

### Fail-closed durability

Scenario "Missing escrow fails closed" binds the read. A missing, unreadable, or wrong-owner record fails the boot before the listener opens, and the host sends no frame. Only a successfully read empty record authorizes the empty frame.

The write is the requirement's own order. Both artifacts exist before bind, and a persistence failure aborts the boot. `persist_running_state/1` logs a StateStore error and returns `:ok`. That swallow does not satisfy this requirement. `build_running_record/1` still stores `owner_id` and `secrets_mode`, not the map; the value stays in the owner-scoped snapshot, and spawn metadata keeps the reference.

## V1–V3

This commit does not reopen them. "Environment frame v1" and "A retry authenticates the new VMM" are unchanged. The controller-restart scenario now says the unfinished retry uses the same boot snapshot, which is the V4 rule rather than a new identity check. Design's "ASCII environment identifiers" is still wider than the key regex. The delta remains the grammar.

## Tasks closed by this accept

Checked only:

- Fresh advise after preparation (production vsock transport)
- Reconcile the production transport contract with the vsock findings before implementation

Implementation tasks stay open.
