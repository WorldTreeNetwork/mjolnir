# Architecture review — add-bun-microkernel-guest

> **ADVISE:** send-back
> **READER:** grok-arch-review
> **SPAWN:** T3 delegated review, commit eedebb284cc412bb4d201bd7a821d8bbd21e4036

**Reader:** grok-arch-review, 2026-12-06. Fresh pass on `eedebb284cc412bb4d201bd7a821d8bbd21e4036` (`Specify authenticated single-use vsock delivery for Bun boots`). No product code, no commit, no push.

**Contract reviewed:** that commit. `Fresh advise after preparation (production vsock transport)` stays open.

**Order:** proposal Why; living `deploy-secrets`, `guest-lifetime`, `unikernel-guest` (entity key, guest exit); `docs/secrets-architecture.md` (managed escrow); production `lib/mjolnir/vsock/protocol.ex`, `lib/mjolnir/vsock/connection.ex`, `lib/mjolnir/vsock.ex`, `lib/mjolnir/vm.ex` (`maybe_unlock_secrets/2`, `build_running_record/1`), `lib/mjolnir/secret_escrow.ex`, `lib/mjolnir/vmm_scope.ex`, `lib/mjolnir/deploy/orchestrator.ex`, `native/mjolnir_guest_agent` (`boot_main.rs`, `protocol.rs` `InjectSecrets`, `vsock.rs` boot reject and full-agent inject). The take below was fixed before `design.md`, `tasks.md`, the deltas, and the earlier advise files. Cloud Hypervisor's guest-to-host rule (`<socket>_<port>`, CID 2) is the documented dial path the KVM spike already used.

`design.md` still has `## Unverified hypotheses`. `run` spikes H3 before act. H1 and H2 are decided.

## Verdict

Send back. Guest-dialed delivery on the Cloud Hypervisor unix socket is feasible, and it is the isolation boundary this guest needs. The foldable requirement still leaves the frame able to be parsed two ways, and a controller restart can still start Bun with an empty environment when the boot was given one.

## Blind take

1. **Pin:** deliver the app environment on every cold boot from host escrow, before Bun, and keep the bytes off the ext4 image and the kernel command line. Readiness stays the boot agent this guest speaks, plus the app port. A failed deploy keeps the previous release.
2. **Refuse:** `secrets_mode: :managed` as this guest's delivery. `InjectSecrets` exists only in the full agent. The boot binary is built without `full` and answers other requests with `ExecResponse` "Not supported in boot agent". `maybe_unlock_secrets/2` treats a reply that is not `"ok" => false` as success, and on escrow origin `:existing` it omits the entries. `discard_writes` drops any LUKS volume those entries would have lived in.
3. **Refuse:** a single-use slot keyed only by `vm_id`. `SecretEscrow` is one passphrase file per VM. CID is `MD5(vm_id)` into `[3, 0xFFFFFFFF)` and is stable across restart of that id, so it is not a boot generation. `spawn_config` persists `secrets_mode` and `owner_id`, not the map. `secrets_payload` dies with the BEAM.
4. **Pin:** the production control frame is channel byte, big-endian u32 length, payload, capped at 65536 by both `Protocol.decode_frame/1` and the boot listener. The boot agent emits an unsolicited `BootStatus` on connect. Channel 0 is JSON. The boot agent does not start the channel-2 syslog forwarder.
5. **Refuse:** authority taken from a guest-supplied vm id, app slug, or CID. The host's per-VM unix socket is the production isolation boundary for host-to-guest `CONNECT 5000`. A guest that dials the host is a different socket, and any same-uid process can connect to it.
6. **Tradeoff:** host-readable delivery matches deploy escrow, which is already plaintext JSON at mode 0600. This guest does not get the LUKS property that a root snapshot is useless without the passphrase. Snapshot and freeze are already out of scope.

## What the design already answers

- The KVM spike's cost gate is the H1 replacement the 2026-12-06 accept allowed. The boot agent stays on port 5000 and inherits none of the environment. The init child dials host CID 2. That matches Cloud Hypervisor: the host listens on `<vsock socket>_<port>`, and the VMM connects there. The spike's peer was the `cloud-hypervisor` pid, which is what `SO_PEERCRED` reports on that connection.
- The one shot is the listener. A foreign same-uid peer is rejected without unlinking. The listener is closed and unlinked before the frame is sent. Live adoption of a still-running VMM does not arm it again, including after an ambiguous send. A cold retry waits until that VMM is confirmed dead. Guest CID, a caller-supplied pid, and a unit name are not the check. The spec scenario requires the API-socket peer in this instance's scope and slice.
- `VmmScope.wrapper/2` starts `cloud-hypervisor` in the background of a bash scope command. The scope MainPID is bash. The API unix socket's peer is the hypervisor child, and that child's cgroup is the scope. The design's pidfd is the feasible check. A numeric pid alone is not, because pids are reused.
- Empty, newline, and `=` values are required to round-trip. Oversized, truncated, and cancelled handoffs must not exec Bun. Values stay out of `spawn_config`, argv, serial, dry-run, and API responses. The prior "secrets device" pin is withdrawn with H1; the escrow, command-line, and readiness pins are not.
- Two guests do not share a listener. The spike ran two CIDs at once, each on its own socket path. Production vsock paths are already per VM.

## Blockers

### 1. The frame length and the reserved keys are not one layout

`design.md` "Environment delivery before Bun starts" says magic `MJE1`, a u32 body length of at most 65536, then a u16 count and pairs of u16 key length plus u32 value length. "Then" is readable as the count sitting inside the body the length covers, or as a field outside that body. Host and guest can each implement one reading and fail every boot, or accept a trailing tail the other side rejects.

The reserved set is the phrase "reserved bootstrap keys". It is not in the delta. A delivered `BUN_APP` replaces the entry the command line named. `LD_PRELOAD`, `LD_LIBRARY_PATH`, and `LD_AUDIT` replace the Bun binary the pin shipped. Keys are "ASCII environment identifiers", which is wider than the deploy-secrets key rule `[A-Za-z_][A-Za-z0-9_]*`.

The delta's secrets requirement says "one bounded, versioned environment frame" and that newlines and equals signs round-trip. That is the requirement fold would keep. The bounds and the grammar have to be in that requirement.

### 2. Cold retry can exec Bun on an empty frame

The delta says a cold retry uses fresh launch identity and escrow, and that an empty environment is a valid frame. It does not say where the map for `[targets.<name>.env]` and `mj spawn --env` is stored before `vm.boot`.

Production deploy escrow is `/var/lib/mjolnir/deploy/secrets/<slug>.json`, keyed by app slug, not by VM, and authorized by `Policy.App`. Target env and `--env` never enter that file. `build_running_record/1` writes `secrets_mode` and `owner_id` into `spawn_config` and does not write the map. After a controller death, the only durable secret state for a managed Linux guest is the LUKS passphrase in `SecretEscrow` plus the volume inside the root. This guest has neither, and `maybe_unlock_secrets/2` would report success anyway.

A retry that sends the valid empty frame therefore starts Bun without the environment the boot was given. That breaks the prior pin that every boot reconstructs from host escrow, and the delta's own rule that Bun does not execute with a partial environment.

The map for all three sources has to be owner-scoped escrow before the listener is bound. `spawn_config` keeps the reference only. A missing, unreadable, or wrong-owner record fails the boot. An empty frame is sent only when the stored map is empty. This path does not call `SecretEscrow`, `inject_secrets`, or `maybe_unlock_secrets/2`.

### 3. "New endpoint" is not a path Cloud Hypervisor will dial

The same design paragraph requires a new endpoint on retry. The VMM dials only `<configured vsock socket>_<port>`. A free path, or a new CID used as the name, never receives the guest. The retry is a new pidfd and a new bind of that fixed path, after the previous VMM is confirmed dead, including unlink of a leftover socket. Doing that unlink while the old VMM still lives is a second listener on the socket the old guest will dial.

The accepted peer remains the API-socket peer, not `systemctl` MainPID.

## Not a blocker

Handoff failure in the spike exits 78 and PID 1 prints `bun-microkernel: exit 78` and powers off. Keep that when `/init` grows the frame check. A live VMM that never received a frame must not be re-armed; it becomes a cold retry only once that power-off is observed. That is already the adoption rule, provided the child exit still powers the guest off.

`deploy-secrets` still says a running guest needs a redeploy to see a new key. A microkernel cold boot re-reads escrow, so a later restart of this kind sees the new key without a redeploy. That is this capability's rule. It does not change the Linux inject path.

## Owed

V1, V2, and V3 in `tasks.md`. The fresh-advise box for this transport stays unchecked until a new reader accepts the amended contract.
