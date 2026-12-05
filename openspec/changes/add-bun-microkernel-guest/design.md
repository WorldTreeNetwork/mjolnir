# Design: add-bun-microkernel-guest

## What the guest is

From `bun-microkernel` commit `9fba95d` plus the boot-agent work on branch
`verified-optimization`:

| Part | Value |
| --- | --- |
| Kernel | Mjolnir's `/var/lib/mjolnir/vmlinux-ch` (Linux 6.12.8, PVH), unchanged |
| Root | ext4, 4 KiB blocks, no journal, mapped `--pmem file=<image>,discard_writes=on` |
| PID 1 | `/init`, static musl, about 20 KB. Mounts `/proc`, `/sys`, `/dev`, `/tmp`; starts the boot agent when a vsock device exists; runs `/bin/bun $BUN_APP`; powers off when Bun exits, printing `bun-microkernel: exit <code>` |
| Bun | today the host's Bun binary plus its glibc loader and four libraries; under this change, the Bun release pinned in the recipe |
| Agent | `mjolnir-boot-agent` (`mjolnir-guest-agent --no-default-features --features boot`), 1.3 MB stripped. Answers ping (`"agent":"boot"`), `reseed_entropy`, `set_wall_time`, `get_vmgenid`, pty requests; refuses the rest |
| Command line | `console=ttyS0 reboot=k panic=1 quiet root=/dev/pmem0 rw rootfstype=ext4 rootflags=dax init=/init initcall_blacklist=<9 initcalls> BUN_APP=<entry>` |

The kernel passes unknown `NAME=value` words to PID 1 as environment, which is how
`BUN_APP` arrives. The same channel can carry non-secret configuration. Everything in
the guest can read `/proc/cmdline`, so it must never carry a secret.

## Measured facts this design relies on

Exploratory runs on Mjolnir host hardware (Ryzen 5 5500U, CH 53.0), 2026-12-05,
unpaired and on a busy desktop. They are evidence for the design, not acceptance numbers.

1. **The deploy bundle runs unchanged.** `examples/deploy-hello` built with
   `bun build --target=bun` (48 KB, `hono` inlined) starts on the microkernel and
   prints `listening on 3000`.
2. **There is no network without a device.** With no NIC, loopback is down and a
   fetch to `127.0.0.1` fails with `ENETUNREACH`. `ip=` naming `lo` does not help
   and stalls boot for about 12 s while IP-Config waits.
3. **The kernel's `ip=` option is enough with a NIC.** With a TAP made like
   `Network.create_tap` (proxy ARP, `/32` host route) and
   `ip=<guest>::<gw>:255.255.255.0::eth0:off`, both `lo` and `eth0` come up with no
   guest code. The host fetched `/guest` over the TAP and got
   `kind: "bun-microkernel"`, `pid1: "init"`, `ppid: 1`.
4. **Network cost.** Median launch to VM exit over 6 boots each: no NIC about
   135 ms, NIC only about 153 ms, NIC plus `ip=` about 154 ms. The device costs
   about 18 ms and `ip=` about nothing. A paired benchmark in the bun-microkernel
   loop should confirm this before the number is quoted.
5. **Core scheduling.** CH defaults to `core_scheduling=vm`. On an SMT host where no
   process holds a core-scheduling cookie, the first cookie switches core
   scheduling on, costing about 12 ms to kernel entry per launch (about 23 ms
   against 11 ms). If any long-lived process holds one
   (`prctl(PR_SCHED_CORE, PR_SCHED_CORE_CREATE, 0, 0, 0)`), the cost disappears
   and isolation is kept.
6. **DNS through `ip=`.** `ip=<guest>::<gw>:<mask>::eth0:off:8.8.8.8:1.1.1.1` makes
   the kernel write `#MANUAL\nnameserver 8.8.8.8\nnameserver 1.1.1.1\n` to
   `/proc/net/pnp`. With `/etc/resolv.conf` a symlink to it, glibc reads it but Bun's
   c-ares resolver (`dns.getServers()`, `dns.resolve*`) does not and falls back to
   `127.0.0.1`. With a regular file holding the same lines, both read it.
7. **`localhost` needs `/etc/hosts`.** Without it, `dns.lookup("localhost")` fails
   with `EAI_AGAIN` and `fetch("http://localhost:…")` fails. With a two-line
   `/etc/hosts`, both work.
8. **Memory.** The guest boots and runs Bun at 64, 96 and 128 MB.
9. **Boot agent cost.** Adding the agent and its vsock device cost 4.9–9.7% of
   launch to first Bun output in two paired runs (limit 10%), with no significant
   change in hypervisor memory.

## Decisions

### The host maintains the guest tree as a pinned catalog base

`bun-microkernel` is a declared `@base/` name, built by `scripts/build-bun-microkernel.sh`
like the other recipes. The recipe:

- checks out bun-microkernel at a commit recorded in the recipe;
- downloads each Bun release listed in the recipe and checks its SHA-256 (not the host's
  own Bun). The list is short and edited by hand: a Bun version is added only after it
  passes bun-microkernel's loop, and is removed when no release uses it;
- builds `/init` with musl and `mjolnir-boot-agent` from this repo's source;
- writes the guest tree (`/init`, `/bin/bun`, glibc loader and libraries,
  `/bin/mjolnir-boot-agent`, `/etc/passwd`, `/etc/group`, `/etc/hosts`) into
  `@base/bun-microkernel-<bun version>-<YYYYMMDD>`, one pin per listed Bun version;
- writes beside it a `guest.json` holding the kind (`bun-microkernel`), the Bun version,
  the bun-microkernel commit, the agent revision, and the kernel command line with its
  `initcall_blacklist`;
- points the alias `bun-microkernel` at the pin with the newest listed Bun.

A pin never changes after it is written. This follows ADR 0009 decision 6 (pins are
immutable, aliases move) for this name from its first build, whether or not
`add-base-image-pins` has landed for the Linux bases. The tree is not booted directly:
the deploy builder or `mj spawn` packs it with an app into an image.

### A catalog entry declares its guest kind

The guest kind comes from the base's `guest.json`, so asking for the base is the whole
selection. A base with no `guest.json` is `linux`, which keeps every existing base
unchanged. `--kind` stays for `unikernel`, which has no base. Passing
`--kind bun-microkernel` with a base of another kind is an error.

### One set of options across deploy, targets and spawn

| Option | `mjolnir.toml` (deploy) | `[targets.<name>]` | `mj spawn` |
| --- | --- | --- | --- |
| guest base | `[guest] base` | `base` | `--base` |
| Bun version | `runtime` | `runtime` | `--runtime` |
| command (entry) | `start_command` | `command` | `--command` |
| extra files | `[guest] files` | `files` | `--files` (repeatable) |
| port | `port` | `port` | `--port` |
| memory | `memory_mb` | `memory_mb` | `--memory` |
| environment | `mj secrets` | `[targets.<name>.env]` | `--env K=V` (repeatable) |
| source | the build's `/app` | `--path` (default `.`) | `--path` (default `.`) |

Deploy's top-level `base_image` keeps meaning the build VM's base. Targets and spawn
have no build: they pack the files already present in the source directory, so the
caller runs `bun build` first. `mj spawn --target <name> --dry-run` prints the image
contents and the command line instead of the start script.

### `runtime` picks the Bun version, and the release records the pin

The app chooses its Bun with the key it already has, `runtime = "bun@<version>"`. This
also makes the build VM's mise install the same Bun, so the bundle is built and run
by one version. The builder resolves the guest pin like this:

| Manifest | Pin used |
| --- | --- |
| no `runtime`, `base = "bun-microkernel"` | the alias's current pin |
| `runtime = "bun@1.4.5"`, `base = "bun-microkernel"` | the newest pin built with Bun 1.4.5 |
| `base = "bun-microkernel-1.4.5-20261205"` | exactly that pin |

A `runtime` version with no pin on this host fails the deploy before the build,
listing the Bun versions the host has. An explicit pin whose Bun differs from
`runtime` fails, naming both. `runtime` takes an exact version only; `bun@latest` and
ranges are refused, because a deploy should not change Bun without an edit to the
manifest.

The builder stores the pin on the release. A redeploy with the same manifest can land
on a newer pin of the same Bun version (a newer bun-microkernel commit or agent). An
app that must not move at all names the pin.

### Naming

The catalog name is `bun-microkernel`, not `bun` or `bunjs`. `runtime = "bun@…"` already
names the language runtime, and an Ubuntu service VM with Bun installed by mise is also
"a Bun VM". The catalog name says which guest boots. A shorter alias can be added later
without changing any pin.

### The build stays in Linux, and the release becomes an image file

Build steps need a shell, package managers and network, which the microkernel does not
have. So steps run as today. After the last step, the builder copies the entry file and
every match of `files` out of the build VM's `/app` (the mechanism
`add-deploy-artifacts` proposes) and packs the pin's tree plus those files, at the same
paths under `/app`, into a sparse ext4 image of about 110 MB. The image is named by a
hash over the pin and the files, and a redeploy with the same inputs reuses it.

### `start_command` is the entry

The guest has no shell. `start_command` must be `bun <file>` or `bun run <file>`, and
`<file>` is the entry passed to `/init` as `BUN_APP=/app/<file>`. Anything else fails the
deploy naming the command. One key says what runs on both guest kinds.

### Networking and DNS: the kernel's `ip=`, with Mjolnir's existing TAP

The boot path reuses `Network.create_tap` and `allocate_ip`. The command line gains
`ip=<guest_ip>::<gateway>:<netmask>::eth0:off:<dns0>:<dns1>`, with a gateway and netmask
the TAP's proxy ARP answers for. The guest gets `lo` and `eth0` with no guest network
code. The boot agent's `configure_network` stays refused.

The DNS servers are the same as an ordinary Linux guest's (`mjolnir-network-setup`
writes `8.8.8.8` and `1.1.1.1`), and they come from host configuration, so a future
network class with no public resolver passes none. The kernel puts them in
`/proc/net/pnp`. Because Bun's c-ares resolver ignores a symlink to that file (fact 6),
`/init` copies it to a regular `/etc/resolv.conf` before starting Bun, when it exists.
The root is writable for the life of the boot, so this works without an image change.
The pin's tree carries `/etc/hosts` with `localhost` (fact 7). That is about 15 lines
in bun-microkernel's `/init`, and its cost goes through that repo's loop.

### Memory

The default for this kind is 128 MB, against 256 MB for a Linux service VM and 512 MB
for a Linux spawn. The guest runs at 64 MB (fact 8), and the 64 MB above that is
headroom for the app. `memory_mb`, `--memory` and target `memory_mb` override it, with
a floor of 64 MB for this kind.

### Secrets: a second read-only device, never the command line

The Linux kind mounts LUKS-escrowed `/secrets` and injects values through the full
agent. The boot agent refuses `inject_secrets`, and the command line is readable by
everything in the guest. The proposal:

- Mjolnir writes the app's secrets as an env file into
  `<socket_dir>/<vm_id>.secrets`, mode 0600, and attaches it as a second
  read-only pmem device (or virtio-blk). This copies how the unikernel kind
  delivers its entity key.
- `/init` reads that device before starting Bun, adds each `NAME=value` to Bun's
  environment, and never writes the values to the serial log.
- Mjolnir removes the host file once the guest is ready, on boot failure and on
  stop. Cloud Hypervisor keeps its open descriptor, so the guest is unaffected.

This needs a change in bun-microkernel's `/init` (about 40 lines). Its cost goes
through that repo's verified-improvement loop.

### Readiness, exit and restart

Ready means both of these:

- the boot agent answers ping with `"agent":"boot"`, which `wait_for_agent`
  accepts as final for this kind;
- a TCP connect to `<guest_ip>:<port>` succeeds.

The serial log is kept as the guest's only log, like the unikernel kind, and
`mj logs` reads it.

When Bun exits, the guest powers off. Unlike the unikernel kind, a microkernel
service is restarted by the existing restart policy, because a deployed service is
expected to come back. A crash loop surfaces through the same backoff.

### The core-scheduling cookie belongs to Mjolnir

The application starts a small process that calls
`prctl(PR_SCHED_CORE, PR_SCHED_CORE_CREATE, 0, 0, 0)` and sleeps for the BEAM's
lifetime (a port program or a forked helper). This benefits every guest kind, not
only this one. `core_scheduling=off` is rejected, because SMT is on and it would
drop the isolation between guests.

## Open questions

Decided 2026-12-05: new Bun releases do not make pins automatically; the recipe's
version list is edited by hand. Apps choose a version with `runtime`.


1. Pins accumulate. How many does the host keep after the alias moves? The
   recommendation is every pin a live release records, plus the last two.

## Unverified hypotheses

- **H1, secrets device.** A second read-only pmem device holding an env file is read
  by `/init` in under 1 ms and adds under 2% to launch-to-ready. Confidence: medium.
  Verification: a bun-microkernel verified-improvement cost check with a
  `max_ready_regression_percent` of 2. Synthesis path: if it fails, fall back to the
  boot agent receiving secrets over vsock before `/init` starts Bun.
- **H2, network cost.** The NIC plus `ip=` costs about 18 ms (finding 4). Confidence:
  medium, because the run was unpaired on a busy host. Verification: a paired cost
  check in bun-microkernel. Synthesis path: if it is larger, look at virtio-net
  initcalls and IP-Config's carrier wait.
- **H3, end-to-end.** A Mjolnir deploy of `examples/deploy-hello` on this guest is
  ready (TCP connect succeeds) in under 250 ms from the hypervisor's start.
  Confidence: medium. Verification: timestamps in deploy progress on the acceptance
  run.
