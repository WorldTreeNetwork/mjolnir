## ADDED Requirements

### Requirement: Microkernel boot uses a pmem root and the boot agent

For kind `bun-microkernel` the boot path SHALL NOT clone a rootfs subvolume, inject the
full guest agent or start virtiofsd. It SHALL start Mjolnir's kernel with the release
image as `--pmem file=<image>,discard_writes=on`, a vsock device, and a TAP network
device from `Network.create_tap`. The kernel command line SHALL be the bun-microkernel
command line (pmem root, `init=/init`, the guest tree's `initcall_blacklist`),
`ip=<guest_ip>::<gateway>:<netmask>::eth0:off` for the allocated TAP, and
`BUN_APP=/app/<entry>`. The release image file SHALL NOT change as a result of a boot.

#### Scenario: Boot without a rootfs clone

- GIVEN a deployed microkernel release
- WHEN its service VM boots
- THEN no rootfs subvolume and no virtiofsd process exist for that VM
- AND the image file's hash is the same after the VM stops

#### Scenario: Network up without guest code

- GIVEN a microkernel service VM that is ready
- WHEN the host connects to `<guest_ip>:<port>`
- THEN the app answers
- AND a fetch from inside the guest to `127.0.0.1:<port>` also succeeds

### Requirement: Microkernel readiness is the boot agent and the app port

For kind `bun-microkernel`, the system SHALL treat a pong with `"agent":"boot"` as
final. The VM SHALL be ready only when that pong arrives and a TCP connect to
`<guest_ip>:<port>` succeeds. A guest that is not ready by the boot deadline SHALL fail
the deploy with the tail of its serial log, and the previous release SHALL keep
serving.

#### Scenario: Ready

- GIVEN a microkernel guest whose agent answers ping with `"agent":"boot"` and whose app listens on its port
- WHEN the boot waits for readiness
- THEN the VM is ready and the deploy cuts over

#### Scenario: App never listens

- GIVEN a microkernel guest whose agent answers but whose app exits with code 1 before listening
- WHEN the boot deadline passes
- THEN the deploy fails, its output includes `bun-microkernel: exit 1` from the serial log, and no cutover happens

### Requirement: Microkernel secrets never touch the command line

Every managed boot SHALL deliver one bounded, versioned environment frame from authorized host escrow over vsock before execing Bun. This applies to deploy, target and standalone spawn and includes the empty environment. The system SHALL persist only an owner-scoped escrow reference in spawn metadata. Values SHALL stay out of per-boot host files, command lines, responses, dry runs and host or bootstrap logs.

#### Scenario: Exclusive delivery

- GIVEN two VMs with separate environments
- WHEN each guest connects before starting Bun
- THEN its private one-shot listener verifies the same live VMM process authenticated through its API socket in the expected scope and slice
- AND only its own complete environment reaches its app, including values containing newlines or equals signs
- AND a wrong peer cannot consume the authorized delivery.

#### Scenario: Invalid or interrupted delivery

- GIVEN a missing, malformed, oversized, duplicate-key or incomplete frame, a timeout, or cancellation
- WHEN the guest attempts startup
- THEN Bun does not execute with a partial or default environment and the host closes the handoff without logging values.

#### Scenario: Controller restart

- GIVEN delivery may already have occurred when the controller exits
- WHEN a live VMM is adopted
- THEN the host never re-arms its listener or replays the environment
- AND an unfinished handoff can retry with a new VMM identity and the same boot snapshot only after confirming the previous VMM is gone.

### Requirement: Environment frame v1

The frame SHALL start with ASCII `MJE1` and a big-endian u32 body length of 2–65536 bytes. The body starts with a big-endian u16 pair count (0–128), **included** in that length. Each pair consists of big-endian u16 key length, big-endian u32 value length, key bytes and value bytes in that order. The sender SHALL finish the stream after this frame. The guest SHALL reject short and trailing data before exec.

#### Scenario: Empty map

- GIVEN the owner-scoped escrow contains an explicitly empty map
- WHEN the host sends the environment
- THEN the complete frame in hex is `4d 4a 45 31 00 00 00 02 00 00`.

#### Scenario: Validate keys and values before exec

- GIVEN a key outside `[A-Za-z_][A-Za-z0-9_]*`, a key longer than 128 bytes, a duplicate, or a key equal to `BUN_APP`, `PATH`, `LD_PRELOAD`, `LD_LIBRARY_PATH` or `LD_AUDIT`
- WHEN the host or guest validates the map
- THEN it rejects the entire map
- AND values must be valid UTF-8 without NUL, with empty strings, newlines and equals signs preserved.

### Requirement: Environment snapshots follow the boot lifecycle

A retry of an unfinished handoff SHALL read the owner-scoped snapshot recorded before the original listener bind. A new boot, including restart after guest poweroff and redeploy of the same VM ID, SHALL resolve the current authorized map into a new snapshot. Before binding, both the snapshot outside the socket directory and its reference in VM metadata SHALL be durable. A persistence failure SHALL abort boot.

#### Scenario: Rotation between attempts

- GIVEN the authorized deploy secret changes from A to B after an unfinished handoff recorded A
- WHEN that handoff retries after the old VMM exits
- THEN it delivers the recorded A
- AND a new boot after guest poweroff or redeploy resolves B, even with the same VM ID.

#### Scenario: Resolve a new boot's map

- GIVEN a deploy for an authorized owner and app
- WHEN the new boot resolves its map
- THEN target environment keys override that owner's current app secrets
- AND standalone spawn uses only validated `--env` or target `env`, without merging deploy secrets.

#### Scenario: Missing escrow fails closed

- GIVEN a missing, unreadable or wrong-owner record
- WHEN a cold boot resolves its reference
- THEN boot fails before the listener opens and the host sends no frame
- AND only a successfully read empty record authorizes the empty frame.

### Requirement: A retry authenticates the new VMM

The listener SHALL bind `<vsock socket>_5100`, which Cloud Hypervisor connects to when the guest dials host CID 2 port 5100. A retry SHALL confirm the previous VMM is dead before unlinking a stale endpoint or rebinding. Each cold boot SHALL obtain a fresh pidfd identifying the Cloud Hypervisor API socket peer, verify its executable, UID and membership in the expected scope and slice, and bind delivery to that live identity.

#### Scenario: Scope wrapper and stale endpoint

- GIVEN the scope wrapper is alive or the socket pathname is free
- WHEN the host lacks proof of the previous VMM's death or cannot identify the new API peer
- THEN it refuses to re-arm delivery
- AND the wrapper PID, scope MainPID and guest CID cannot authorize a claim.

### Requirement: A microkernel service that exits is restarted

When a microkernel guest powers itself off because Bun exited, the system SHALL record
the exit code from the serial line `bun-microkernel: exit <code>` and SHALL restart
the service under the existing restart policy and backoff. This differs from the
unikernel kind, whose guest exit is final.

After controller restart, reconciliation SHALL boot a restart-eligible guest from its recorded immutable image and establish a fresh vsock environment handoff. Absence of a Linux rootfs is expected. A missing image SHALL surface as a missing release artifact. Exec, connect, snapshot, freeze, thaw and clone SHALL return `unsupported_guest_kind` before invoking Linux-specific machinery.

#### Scenario: Crash and restart

- GIVEN a ready microkernel service
- WHEN the app exits with code 3
- THEN the record notes exit code 3 and a new guest boots from the same release image

### Requirement: Mjolnir holds a core-scheduling cookie

On a host with SMT on, the system SHALL keep one process holding a core-scheduling
cookie (`PR_SCHED_CORE_CREATE`) for as long as the application runs, so that
launching a guest with Cloud Hypervisor's default `core_scheduling=vm` does not switch
core scheduling on for each launch. The system SHALL NOT pass `core_scheduling=off`.

#### Scenario: First launch on an idle host

- GIVEN an SMT host where Mjolnir has started and no guest is running
- WHEN a guest of any kind is launched
- THEN time from launch to kernel entry is within 3 ms of a launch made while another guest is running

### Requirement: The guest gets DNS from the host

The `ip=` word SHALL carry the host's configured DNS servers for the guest's network
class, by default `8.8.8.8` and `1.1.1.1`, the same as an ordinary Linux guest. A class
configured with no resolvers SHALL pass none. Before starting Bun, `/init` SHALL copy
`/proc/net/pnp` to a regular file `/etc/resolv.conf` when `/proc/net/pnp` exists. The
pin's guest tree SHALL contain `/etc/hosts` mapping `localhost` to `127.0.0.1` and `::1`.

#### Scenario: Both resolvers see the servers

- GIVEN a microkernel guest booted with the default DNS servers
- WHEN the app calls `dns.getServers()` and `dns.lookup("localhost")`
- THEN `getServers` returns `8.8.8.8` and `1.1.1.1`
- AND `localhost` resolves to `127.0.0.1`

### Requirement: Microkernel memory defaults to 128 MB

For kind `bun-microkernel`, the memory SHALL default to 128 MB on deploy, targets and
spawn, and SHALL be at least 64 MB. `memory_mb`, target `memory_mb` and `--memory`
SHALL override the default. A value below 64 SHALL be rejected before a process starts.

#### Scenario: Default memory

- GIVEN a microkernel deploy with no `memory_mb` and no `--memory`
- WHEN the service VM boots
- THEN it has 128 MB

### Requirement: Spawn has the manifest's options

For a base of kind `bun-microkernel`, `mj spawn` and MCP `spawn_vm` SHALL accept
`--runtime`, `--command`, `--files` (repeatable), `--port`, `--memory`, `--env K=V` (repeatable) and
`--path` (default `.`), with the same meanings as `runtime`, `start_command`, `[guest] files`,
`port`, `memory_mb` and target `env`. Spawn SHALL pack the files already present under
`--path`, without a build. `mj spawn --target <name>` SHALL read `base`, `runtime`,
`files`, `command`, `port`, `memory_mb` and `env` from `[targets.<name>]`, and `--dry-run` SHALL
print the image's file list and the kernel command line without spawning. The rules
for the command, the entry and missing files SHALL be the deploy's.

#### Scenario: Spawn from a built directory

- GIVEN `examples/deploy-hello` after `bun build`
- WHEN the operator runs `mj spawn --base bun-microkernel --command "bun dist/server.js" --files 'public/**' --port 3000 --path examples/deploy-hello`
- THEN the VM is kind `bun-microkernel` with 128 MB
- AND `GET /guest` on its address reports `kind: "bun-microkernel"`
- AND `GET /static/hello.txt` answers

#### Scenario: Target and flags agree

- GIVEN `[targets.edge]` with `base = "bun-microkernel"`, `command = "bun dist/server.js"`, `files = ["public/**"]` and `port = 3000`
- WHEN the operator runs `mj spawn --target edge --dry-run` and the matching flag spawn with `--dry-run`
- THEN both print the same file list and the same command line
