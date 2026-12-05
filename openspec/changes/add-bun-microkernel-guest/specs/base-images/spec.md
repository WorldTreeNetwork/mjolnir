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
