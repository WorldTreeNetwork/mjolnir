## MODIFIED Requirements

### Requirement: @base is a declared catalog of OS roots
<!-- base: 57a3ec37962bfaae274567d43eeb85e09d3745c9 openspec/specs/base-images/spec.md -->

`@base/` SHALL contain OS-root templates (kernel-compatible
userspace, guest agent, networking hook). A name in `@base/` is
**declared** when it has a recipe in this repository and appears in
the catalog v1 list. A pin produced by a declared alias's recipe
is declared (archived), not unmanaged. Unmanaged is a name with no
recipe in this repository. `@snapshots/` SHALL hold frozen machines
(human-named snapshots and `deploy-*` content-addressed layers).
A snapshot SHALL be spawnable and SHALL NOT be a catalog entry.
Adding a declared name SHALL amend ADR 0009.

Catalog v1 declared names: `ubuntu-24.04`, `ci-ubuntu-24.04`,
`buzz-agent`, `arch`, `bun-microkernel`. `ubuntu-24.04` SHALL be the default for
`mj spawn`. `arch` and `bun-microkernel` SHALL NOT be defaults.

A catalog entry MAY declare its guest kind in a `guest.json` beside its tree. An entry
without one SHALL be kind `linux`. `bun-microkernel` SHALL be kind `bun-microkernel`: a
guest tree that is packed with an app into an image, never cloned and booted directly.
Its recipe SHALL produce one pin per Bun version in its hand-edited version list, named
`bun-microkernel-<bun version>-<YYYYMMDD>`, SHALL NOT overwrite an existing pin, and
SHALL point the alias at the pin with the newest listed Bun. A new Bun release SHALL
NOT produce a pin until the list is edited. The
pin's `guest.json` SHALL record the Bun version, the bun-microkernel commit, the guest
agent revision and the kernel command line.

An `@base/` subvolume that is not declared SHALL be **unmanaged**.
The system SHALL NOT delete unmanaged subvolumes automatically.

#### Scenario: Spawn default

- GIVEN no `--base` and no `--snapshot`
- WHEN `mj spawn` runs
- THEN the VM is cloned from `@base/ubuntu-24.04`

#### Scenario: Snapshot is not a catalog entry

- GIVEN a named snapshot `node-env` under `@snapshots/`
- WHEN an operator lists the base-image catalog
- THEN `node-env` is absent
- AND `mj spawn --snapshot node-env` still works

#### Scenario: Undeclared subvolume

- GIVEN `@base/tatastu-agent` exists on the host and has no recipe
  in this repository
- WHEN the catalog is listed
- THEN it is reported unmanaged
- AND it is not deleted

#### Scenario: Pin is declared, not unmanaged

- GIVEN alias `ubuntu-24.04` has a recipe in this repository
- AND pin `ubuntu-24.04-20260827` was produced by that recipe
- WHEN the catalog is listed
- THEN the pin is declared (archived)
- AND it is not reported unmanaged
- AND it is not a catalog alias operators pick as a default

#### Scenario: Microkernel base is pinned

- GIVEN the `bun-microkernel` recipe has run twice, on 2026-12-05 and on 2027-01-10
- WHEN the catalog is listed
- THEN `bun-microkernel` points at the 2027-01-10 pin
- AND the 2026-12-05 pin still exists, unchanged, and is declared (archived)
- AND both are listed as kind `bun-microkernel`

### Requirement: Toolchains are not OS roots
<!-- base: 57a3ec37962bfaae274567d43eeb85e09d3745c9 openspec/specs/base-images/spec.md -->

A language runtime (Node, bun, Python, Rust, …) SHALL NOT be a
declared `@base/` image. Humans MAY snapshot a golden toolchain
into `@snapshots/`. A change that adds `scripts/build-deploy-<lang>.sh`
or a `@base/deploy-<lang>` image SHALL be rejected against this
requirement.

`@base/deploy-node-bun` SHALL NOT be a catalog name.

The declared `bun-microkernel` OS root contains a static init, a boot agent and a pinned Bun runtime for service execution. It SHALL remain opt-in and SHALL NOT serve as a Linux build toolchain.

#### Scenario: New toolchain image proposed

- GIVEN a change that adds `@base/deploy-python` or rebuilds
  `@base/deploy-node-bun` as the deploy default
- WHEN it is reviewed
- THEN it is rejected against this requirement

### Requirement: Catalog image boots without inject
<!-- base: 57a3ec37962bfaae274567d43eeb85e09d3745c9 openspec/specs/base-images/spec.md -->

A declared Linux image's recipe SHALL install `/usr/local/bin/mjolnir-agent`,
`/etc/systemd/system/mjolnir-agent.service`, and a
`basic.target.wants` symlink, then fail the build if any are
missing (unless `ALLOW_NO_AGENT=1`). `inject_guest_agent` SHALL be
a refresh of the binary in a clone when `:guest_agent_bin` names an
existing path. A clone of a declared Linux image SHALL answer the vsock
ping when inject is a no-op.

For `bun-microkernel`, the recipe SHALL require executable `/init`, `/bin/bun` and `/bin/mjolnir-boot-agent`. Its packed guest SHALL answer the vsock ping without injection.

#### Scenario: Fresh image, inject path missing

- GIVEN a newly built `@base/ubuntu-24.04` from the current recipe
- AND `:guest_agent_bin` is unset or the path does not exist
- WHEN a VM is spawned from that image
- THEN `/usr/local/bin/mjolnir-agent` exists in the clone
- AND the guest agent answers vsock within the boot timeout

#### Scenario: Recipe omits the unit

- GIVEN a Linux recipe run that writes the binary but not
  `mjolnir-agent.service`
- WHEN the recipe finishes
- THEN it exits non-zero
- AND the subvolume is not a successful catalog image

### Requirement: Declared live images match current recipes
<!-- base: 57a3ec37962bfaae274567d43eeb85e09d3745c9 openspec/specs/base-images/spec.md -->

A declared alias on a host SHALL point at the output of that
name's current recipe, including a current guest agent. **v0**
(single tenant): the alias subvolume MAY be replaced in place
after snapshotting the previous tree to
`@snapshots/<name>-pre-rebuild-<date>`. After an in-place alias
rebuild the operator SHALL delete every `@snapshots/deploy-*`
layer via `mj snapshot rm` / `DELETE /api/snapshots/:name`
(sidecar `.json` included). Layer metadata records no parent, so
the chain under the rebuilt alias is not separable; a surviving
name fails the next re-snapshot with `{:snapshot_exists, _}`.
Raw `btrfs subvolume delete` SHALL NOT be the path (it leaves
the sidecar the planner lists from). D6 (`add-base-image-pins`)
removes this step. `deploy-node-bun` SHALL NOT be rebuilt.
Unmanaged names SHALL NOT be rebuilt by this requirement. Running
`@vms/<uuid>` clones SHALL NOT be destroyed by a base rebuild.

The `bun-microkernel` alias SHALL move between immutable pins. Moving it SHALL preserve Linux deploy snapshots and every pin referenced by an existing release.

#### Scenario: Stale ubuntu is rebuilt

- GIVEN `@base/ubuntu-24.04` last built on 2026-06-23
- AND the current recipe and `mjolnir-agent` are newer
- WHEN the operator rebuilds `ubuntu-24.04`
- THEN `@snapshots/ubuntu-24.04-pre-rebuild-<date>` exists
- AND `@base/ubuntu-24.04` contains the current agent
- AND a spawn from that image answers vsock without inject
- AND every `@snapshots/deploy-*` layer is deleted via
  `mj snapshot rm` / `DELETE /api/snapshots/:name`

#### Scenario: Retired image is not rebuilt

- GIVEN `@base/deploy-node-bun` exists
- WHEN declared images are rebuilt
- THEN `deploy-node-bun` is not passed to a recipe
- AND it remains until `remove-deploy-node-bun` deletes it
