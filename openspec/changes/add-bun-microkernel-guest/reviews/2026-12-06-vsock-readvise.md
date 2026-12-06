# Architecture review — add-bun-microkernel-guest

> **ADVISE:** send-back
> **READER:** grok-arch-review
> **SPAWN:** T3 delegated review, commit 32fcd226144cd3db692432d24713a7e7822b1804

**Reader:** grok-arch-review, 2026-12-06. Fresh recheck of `32fcd226144cd3db692432d24713a7e7822b1804` (`Pin environment framing, durable escrow and VMM identity on retry`) against the send-back in `reviews/2026-12-06-vsock-advise.md`. No product code, no commit.

**Reviewed revision:** `32fcd226144cd3db692432d24713a7e7822b1804`. `Fresh advise after preparation (production vsock transport)` stays open.

**Order:** proposal Why; living `deploy-secrets`; production `lib/mjolnir/vmm_scope.ex` (`wrapper/2`), `lib/mjolnir/vm.ex` (`maybe_unlock_secrets/2`, `build_running_record/1`), `lib/mjolnir/secret_escrow.ex`, `lib/mjolnir/hypervisor/cloud_hypervisor.ex` (`vsock_path/2`), `lib/mjolnir/deploy/orchestrator.ex` (`secrets_spawn_opts/2`), `native/mjolnir_guest_agent` (boot bin, `InjectSecrets` under `full`). Then the prior three blockers, then `design.md` and `specs/bun-microkernel-guest/spec.md`.

`design.md` still has `## Unverified hypotheses`. `run` spikes H3 before act. H1 and H2 are decided.

## Verdict

Send back. V1 and V3 are one layout and one endpoint. The empty-frame hole from the last send-back is closed. A later cold start can still keep a map that `mj secrets` has already changed, because the delta never says which starts re-resolve.

## What this pass pins

1. **Pin:** one environment frame, count inside the body. Empty map is the ten bytes `4d 4a 45 31 00 00 00 02 00 00`.
2. **Pin:** the boot's map is an owner-scoped snapshot taken before the listener is bound. A missing, unreadable, or wrong-owner record sends nothing. `SecretEscrow` holds a LUKS passphrase, not this map.
3. **Refuse:** `maybe_unlock_secrets/2` and `InjectSecrets` on this guest. The boot agent is `--features boot`. `InjectSecrets` is `#[cfg(feature = "full")]`. An unexpected inject body returns `:ok` (`vm.ex` around the `{:ok, other}` clause).
4. **Pin:** the listen path is `<vsock socket>_5100`. Production vsock sockets are `{socket_dir}/{vm_id}_vsock`. Guest dial is CID 2 port 5100, which is the spike's path.
5. **Pin:** identity is a fresh pidfd of the API-socket peer. `VmmScope.wrapper/2` is bash; it backgrounds `cloud-hypervisor` and `wait`s on that child. Scope MainPID is bash.
6. **Tradeoff:** the snapshot is host-readable, same posture as deploy escrow at mode 0600. This guest does not get the LUKS property.

## V1 — closed

`specs/bun-microkernel-guest/spec.md` requirement "Environment frame v1" is one reading.

- Magic `MJE1`, big-endian u32 body length 2–65536, u16 count 0–128 **included** in that length, then pairs of u16 key length, u32 value length, key bytes, value bytes.
- The empty scenario's hex is length 2 plus count 0. A parser that leaves the count outside the body rejects that frame.
- Short and trailing bytes are rejected before exec. Design's "the count and exactly that many pairs together form the body" is the same rule: a padded body is trailing.
- Keys match `[A-Za-z_][A-Za-z0-9_]*`, are at most 128 bytes, and are distinct. The regex already rejects an empty key. Values are UTF-8 without NUL and keep empty strings, newlines, and `=`.
- The named reserved keys are `BUN_APP`, `PATH`, `LD_PRELOAD`, `LD_LIBRARY_PATH`, and `LD_AUDIT`. Host or guest rejects the whole map.

Design still says "ASCII environment identifiers". That phrase is wider than the regex. The delta is the grammar. It does not reopen V1.

## V3 — closed

Requirement "A retry authenticates the new VMM" binds `<vsock socket>_5100` and says Cloud Hypervisor connects there when the guest dials host CID 2 port 5100. A retry unlinks and rebinds only after the previous VMM is confirmed dead. A free path, a new CID, the wrapper pid, and the scope MainPID do not authorize a claim. Each cold boot takes a new pidfd of the API-socket peer and checks executable, uid, and membership in this instance's scope and slice.

That matches `VmmScope.wrapper/2` and the code comment that unit names alone are not membership evidence. Live adoption still must not re-arm the listener. The spike's exit 78 stays the guest's failure path when `/init` grows the frame check; the delta already refuses exec on a bad frame.

## V2 — empty frame closed, source of a later boot not closed

These parts of the owed escrow text are now in "Cold boot uses the recorded environment":

- The exact validated map is stored in owner-scoped escrow, outside the socket directory, before the listener binds.
- Spawn metadata keeps the reference. `build_running_record/1` today writes `secrets_mode` and `owner_id`, not the map. Values stay out of that record.
- Deploy resolution is the authorized owner and app, with target env applied as overrides. Direct spawn stores its validated env, including an explicit empty map.
- A missing, unreadable, or wrong-owner record fails before the listener opens and sends no frame. The empty frame is legal only for a record that was read and is empty.
- The design names the bypass of `SecretEscrow`, `inject_secrets`, and `maybe_unlock_secrets/2`.

The hole is which start is allowed to resolve again.

The same delta still says all three of the following:

- A cold retry "uses fresh launch identity and escrow" after the previous VMM is gone (scenario "Controller restart").
- Cold retries "read the original record, even after the app's current secrets change."
- After controller restart, reconciliation "establish[es] a fresh vsock environment handoff."

Design limits a retry to a failed pre-ready boot. The delta does not. "Cold boot uses the recorded environment" can be implemented as: the first start writes the snapshot, and every later start of that VM, including a powered-off restart and a redeploy of the same id, reads it and ignores `mj secrets`.

Living `deploy-secrets` says a running guest picks up a new key on redeploy, and the previous review's non-blocker was that a later microkernel restart re-reads authorized escrow and sees that key. The sentence that freezes the original record "even after the app's current secrets change" is right for an unfinished handoff. Applied to every cold start, a revoked key stays in the guest.

`persist_running_state/1` logs a StateStore failure and continues. That swallow is the wrong pattern for this reference: if the reference does not land, the next start has no record and must fail closed.

## Owed

V4, in `tasks.md`. One sentence in the `bun-microkernel-guest` delta:

A retry of a boot whose handoff did not finish reads the snapshot stored before that boot's listener was bound, and does not re-resolve. A new boot, including a restart after the guest powers off and a redeploy, resolves the current authorized map into a new record before it binds. Deploy's map is the owner-and-app secrets with target env keys overriding. Spawn's map is the validated `--env` or target `env`, with no deploy-secrets merge. A missing, unreadable, or wrong-owner record still fails closed and still does not send the empty frame.

V1, V2's empty-frame rule, and V3 stay as written. The fresh-advise box stays open until a new reader accepts that sentence.
