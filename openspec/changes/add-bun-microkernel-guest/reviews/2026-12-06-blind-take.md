# Blind take — add-bun-microkernel-guest

Written before `design.md`, `tasks.md`, the spec deltas, and `reviews/2026-12-05-advise.md`.
Reviewed tree: `33da6884092c93eed0cdf3bc988f6a4678a5c319`.
Sources: `proposal.md` Why and What; living `base-images`, `unikernel-guest`, `deploy-build`, `deploy-secrets`; `docs/architecture.md` guest and `@base/` sections; ADR 0009 as of its parent (the one-line bun-microkernel sentence is part of the commit under review, not prior law); `lib/mjolnir/vm.ex` `build_config` / `do_boot` / `do_boot_unikernel`; `lib/mjolnir/cloud_hypervisor/config.ex`; `lib/mjolnir/deploy/manifest.ex`, `orchestrator.ex`, `runtime.ex`; `lib/mjolnir/network.ex` and `network/tap_pool.ex`.

## What I would pin

1. Catalog exception, not a fifth debootstrap. Living `base-images` forbids a language runtime as a declared `@base/` image and requires every declared recipe to install systemd `mjolnir-agent` and boot without inject. `bun-microkernel` is legal only as a closed exception: an opt-in OS root whose recipe ships a static init, a boot agent, and a pinned Bun, and whose guest kind is not `linux`. Amending only the catalog name list leaves the change illegal. Pin/alias immutability is explicitly not living truth (`add-base-image-pins` still remaining). This change has to say where an image-file pin lives and how a same-day rebuild cannot overwrite it. A date suffix alone collides.

2. A third boot path. `build_config` and `do_boot` know `:linux` and `:unikernel` only. Linux clones a btrfs subvolume, injects the agent, and waits on vsock. Unikernel hardcodes 1 vCPU, 512 MiB, no vsock, and uses initramfs as the entity key. Cloud Hypervisor config has virtio-fs, vsock, net, and rng, and no pmem device. The catalog base must select the new kind before `clone_rootfs`. An image-file base on the Linux path must fail before a clone. Kind `unikernel` stays "no base". HTTP, `mj spawn`, and MCP today enumerate only `linux` and `unikernel`.

3. Deploy artifact fork. The orchestrator still defaults the build base to `deploy-node-bun`, caches `deploy-<key>` snapshot layers, and `Runtime.start` boots that snapshot, writes a systemd unit, and gates on LUKS secrets. The microkernel path keeps that Linux build VM and that step cache, then packs an image whose identity covers the resolved pin, the file set, and the entry. A full step-cache hit must not boot the build snapshot as the service and must not skip a pack whose inputs changed. No `[guest]` table keeps today's path, including that default. 128 MB is this kind's service default only.

4. Secrets and readiness are per boot. Living `deploy-secrets` covers the host escrow file only. Injection today is systemd plus LUKS, and the orchestrator refuses to start a service whose secrets would land in plaintext on a snapshottable rootfs. This guest has `discard_writes`, no systemd, and a second read-only device. Every boot, including a restart of an already deployed guest, must rebuild that device from the escrow and must not put secret bytes on the ext4 image or the kernel command line. Deploy readiness is the app port plus the boot agent this guest actually speaks, not the Linux vsock agent and not a systemd start. Failure keeps the previous release and includes a file serial-log tail.

5. The core-scheduling cookie is host-global and absent from the tree. Holding it for the BEAM lifetime covers every child the application spawns. The contract has to say what a refused prctl does, and that Linux and unikernel boots still behave when it is held. The ~12 ms claim is not a reason to hang the cookie on this guest's boot path alone.

6. Fail closed on the manifest. `Manifest` ignores unknown keys, so `[guest] base = "bun-microkernel"` deploys a Linux VM today. A present `[guest]` table with an unknown catalog name, a `start_command` outside the accepted Bun shapes, or a Bun version with no pin fails before the build. The accepted command shapes have to say whether arguments and `package.json` script names are refused. `files` and `mj spawn --path` have to refuse paths that escape the source root. `runtime = "bun@…"` must not also prepend a mise install step for this kind.

## What I would refuse

Folding this guest into `do_boot_unikernel` or the Linux virtio-fs path. A silent fallback to Linux. Making `bun-microkernel` the deploy default, or a toolchain layer on Ubuntu.

## One tradeoff

Pack a throwaway ext4 per release and give up snapshot, freeze, exec, and a shell. The boot that is fast is pmem DAX with `discard_writes`, not a virtio-fs clone. The cost is a third boot path and a release identity that is an image file plus a pin, not `deploy-<key>`.
