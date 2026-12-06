# add-bun-microkernel-guest

> **ACTIVE BUILD**

## Why

A Bun service deployed today boots a full Linux service VM: a virtio-fs root, systemd,
the full guest agent and a shell running `start_command`. The bun-microkernel project
(`~/work/WorldTree/bun-microkernel`) boots the same Mjolnir kernel with a pmem ext4
root, a 20 KB static `/init`, Bun, and Mjolnir's boot agent. It reaches the first line
of Bun output in about 109 ms from launch, with every boot optimization checked by real
runs and a paired benchmark. Nothing in Mjolnir can select it: `mjolnir.toml` ignores
unknown keys, so an app that asks for it quietly gets the Linux VM. This change makes
it a base the host maintains and pins like `ubuntu-24.04`, which an app or a spawn
asks for by name.

## What

- `bun-microkernel` becomes a declared `@base/` catalog name with a recipe in this
  repo. The recipe produces immutable pins named for their Bun version and build date
  (`bun-microkernel-1.4.5-20261205`); the alias moves, and pins never change.
  Capability: `base-images`.
- A catalog entry declares its guest kind. Asking for the `bun-microkernel` base
  selects the microkernel boot; nothing else does. Capability: `base-images`.
- `mjolnir.toml` gains `[guest] base = "bun-microkernel"` (an alias or a pin) and
  `files`. The existing `runtime = "bun@<version>"` picks which Bun the guest runs. The entry file comes from `start_command`. `[targets.<name>]` takes the
  same `base` and `files`, and `mj spawn` takes them as flags, so the three surfaces
  have the same options. Capability: `deploy-build`.
- The build still runs in an ordinary Linux build VM. Afterwards the builder packs the
  pinned guest tree plus the app's files into an ext4 image, and the release records
  the pin. Capability: `deploy-build`.
- A new boot path starts that image as a pmem DAX root with a vsock device for the
  boot agent and a TAP network configured by the kernel's `ip=` option, including DNS
  servers. Deploy secrets arrive over a single-use per-boot vsock connection before Bun starts.
  The default memory is 128 MB. Capabilities: `bun-microkernel-guest` (new),
  `unikernel-guest` (the guest-kind list).
- Host TAP checkout is implemented in `ed251339`. See [host measurements](evidence/host-tap.md). Capability: `vm-network`.
- Mjolnir holds a core-scheduling cookie for its lifetime, so the first guest launch on
  an idle host does not pay about 12 ms to switch core scheduling on.

## Impact

- Capabilities: ADDED `bun-microkernel-guest` and `vm-network`; ADDED requirements in `deploy-build`;
  MODIFIED `base-images` "@base is a declared catalog of OS roots"; MODIFIED
  `unikernel-guest` "Spawn selects a guest kind".
- Modules: `Deploy.Manifest`, `Deploy.BuildPlan`, `Deploy.Builder`,
  `Deploy.Orchestrator`, `VM` (`build_config`, a boot path beside
  `do_boot_unikernel`, `wait_for_agent`), `Network` (TAP reuse), base catalog listing,
  the application supervisor (the cookie holder), the `mj` client (`spawn` flags), and
  MCP `spawn_vm`.
- New recipe: `scripts/build-bun-microkernel.sh` and a `just` target.
- ADRs: amend ADR 0009 (a new declared name, and catalog entries that declare a guest
  kind); amend `ARCHITECTURE.md` (a third guest kind, and a release that is an image
  file rather than a snapshot layer).

## User journey & surfaces

A developer with a Bun app adds `[guest] base = "bun-microkernel"` to `mjolnir.toml`
and runs `mj deploy`. Reference app: `bun-microkernel/examples/deploy-hello`, whose
`test.sh deploy bun-microkernel` is the acceptance check.

- Working: progress prints `guest: bun-microkernel → bun-microkernel-1.4.5-20261205`,
  then `image: <size> (entry dist/server.js, N extra files)`, then
  `service VM ready in <ms> ms`, and the URL as today. `GET /guest` on the reference
  app reports `kind: "bun-microkernel"`. `mj bases` lists the alias and its pins.
  `mj spawn --base bun-microkernel --command "bun dist/server.js" --path .` boots the
  same guest from a local directory.
- Empty: no `[guest]` table deploys exactly as today.
- Failed:
  - On a host without that catalog name, the deploy fails before the build with
    `base "bun-microkernel" is not in this host's catalog`.
  - A `start_command` outside `bun <file>` and `bun run <file>` fails, naming the command.
  - A `runtime` Bun version the host has no pin for fails, listing the versions it has.
  - A guest that does not answer on its port by the deadline fails the deploy with the
    tail of its serial log, and the previous release keeps serving.
- Off: not applicable. Nothing falls back to Linux.

## Out of scope

- `mj exec`, `mj connect` and terminals into a microkernel guest. The guest has no
  shell. Tracked in the bun-microkernel README, "What the host must provide".
- Snapshot, freeze, thaw and clone of a microkernel guest. The boot agent already
  answers reseed, wall-clock and vmgenid requests, but the guest kernel lacks the
  vmgenid sysfs node. Not tracked yet.
- Native addons that need libraries other than glibc. Not tracked yet.
- Persistent writes. The root is mapped with `discard_writes`; an app that needs
  state uses a host service (Postgres, Redis, blob store).
- Running the build itself in a microkernel guest.
- A `bun` or `bunjs` alias for the catalog name (see design, "Naming").
