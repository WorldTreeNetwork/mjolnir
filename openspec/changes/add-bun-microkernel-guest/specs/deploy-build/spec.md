## ADDED Requirements

### Requirement: The manifest asks for a guest base

`mjolnir.toml` MAY contain a `[guest]` table for `mj deploy`, with `base` (a catalog alias
or pin) and `files` (globs relative to `/app`). `[targets.<name>]` SHALL accept the same
`base` and `files` keys. The guest kind SHALL be the kind the catalog records for that
base; no table means `linux`, as before this change. A `base` that is not in the host's
catalog SHALL fail the deploy before any build VM starts, naming the base, and SHALL NOT
fall back to `linux`. A present guest table SHALL require a nonblank string base. Entry and file patterns SHALL be relative to the source root and reject absolute paths and parent traversal before build or upload. Packing SHALL refuse symlink escapes, including on snapshot-cache hits. Unknown keys in `[guest]` that the host does not know SHALL be
ignored. Top-level `base_image` SHALL keep meaning the build VM's base.

For a base of kind `bun-microkernel`, `start_command` SHALL be `bun <file>` or
`bun run <file>`, and `<file>` SHALL be the entry. Any other command SHALL fail the
deploy before the build, naming the command.

`runtime = "bun@<version>"` SHALL select the newest pin built with exactly that Bun
version. With no `runtime`, the alias's current pin SHALL be used. A `runtime` version
with no pin on the host SHALL fail the deploy before the build, listing the Bun
versions the host has. A `base` naming a pin whose Bun differs from `runtime` SHALL
fail, naming both. `runtime` SHALL be an exact version; `bun@latest` and ranges SHALL
be refused for this kind.

#### Scenario: No guest table

- GIVEN a manifest with no `[guest]` table
- WHEN the operator deploys
- THEN the service VM boots as kind `linux`, exactly as before this change

#### Scenario: Base not in the catalog

- GIVEN `[guest] base = "bun-microkernel"` on a host whose catalog lacks that name
- WHEN the operator deploys
- THEN the deploy fails naming `bun-microkernel`
- AND no build VM starts
- AND the previous release keeps serving

#### Scenario: Command that is not Bun

- GIVEN `[guest] base = "bun-microkernel"` and `start_command = "node dist/server.js"`
- WHEN the operator deploys
- THEN the deploy fails before the build, naming the command

#### Scenario: runtime picks the Bun

- GIVEN pins for Bun 1.4.5 and Bun 1.5.0 on the host, the alias on 1.5.0, and `runtime = "bun@1.4.5"`
- WHEN the operator deploys with `[guest] base = "bun-microkernel"`
- THEN the release records the newest Bun 1.4.5 pin
- AND `GET /guest` reports `bun: "1.4.5"`

#### Scenario: Bun version the host lacks

- GIVEN pins for Bun 1.4.5 and 1.5.0 only, and `runtime = "bun@1.3.0"`
- WHEN the operator deploys
- THEN the deploy fails before the build, naming 1.3.0 and listing 1.4.5 and 1.5.0

#### Scenario: Explicit pin and runtime disagree

- GIVEN `runtime = "bun@1.5.0"` and `[guest] base = "bun-microkernel-1.4.5-20261205"`
- WHEN the operator deploys
- THEN the deploy fails before the build, naming 1.5.0 and 1.4.5

### Requirement: A microkernel release is a packed image that records its pin

For kind `bun-microkernel`, the builder SHALL resolve `[guest] base` to a pin before the
build. After the last build step succeeds, it SHALL copy the entry and every match of
`files` out of the build VM's `/app` and SHALL pack an ext4 image from the pin's guest
tree plus those files at the same paths under `/app`. A missing entry SHALL fail the
deploy naming the path. The image SHALL be named by a hash over the pin and the files
and SHALL be reused when the hash matches. The release SHALL record the pin. Deploy
progress SHALL print the alias and pin, the image size, the entry and the number of
extra files.

#### Scenario: Bundle and static files packed

- GIVEN `start_command = "bun dist/server.js"` and `files = ["public/**"]`, and a build that creates both
- WHEN the build finishes
- THEN the image contains `/app/dist/server.js` and `/app/public/hello.txt`
- AND it contains no `node_modules`
- AND the release records the pin, for example `bun-microkernel-1.4.5-20261205`

#### Scenario: Entry not built

- GIVEN `start_command = "bun dist/server.js"` and build steps that do not create it
- WHEN the build finishes
- THEN the deploy fails naming `dist/server.js`
- AND no cutover happens

#### Scenario: Alias moved between deploys

- GIVEN a release built on pin `bun-microkernel-1.4.5-20261205`, and the alias since moved to a newer pin
- WHEN the operator redeploys with `[guest] base = "bun-microkernel"`
- THEN the new release records the newer pin
- AND an app whose `[guest] base` names `bun-microkernel-1.4.5-20261205` keeps that pin

## MODIFIED Requirements

### Requirement: Build steps are content-addressed layers
<!-- base: c82f5cb0e285a86b1ccef75c78024198ca77e412 openspec/specs/deploy-build/spec.md -->

The deploy builder SHALL run each build step in order on one ephemeral
build VM and snapshot the result to `deploy-<key>`, where `key` is
SHA-256 over the parent layer key, the step command, and the step's
input hash. The first step's parent is the base image. When every layer
key already exists, the builder SHALL boot no VM and SHALL reuse the
final Linux build snapshot. When some exist, it SHALL resume from the
deepest cached layer and run only the remaining steps.

For a microkernel service the builder SHALL associate the image digest with the final layer key, resolved guest pin, entry and file selection. On a full hit it SHALL reuse the matching image, or repack from the final snapshot on the host if the mapping or image is missing. Packing failure SHALL fail the deploy before cutover.

#### Scenario: Full hit boots nothing

- GIVEN every layer key for the app's steps exists under `@snapshots/`
- WHEN the operator deploys
- THEN no build VM boots
- AND a Linux service starts from the existing release snapshot
- AND a microkernel service starts from its packed ext4 image

#### Scenario: Resume from the deepest hit

- GIVEN layers 1 and 2 exist and layer 3's key does not
- WHEN the operator deploys
- THEN the build VM boots from layer 2
- AND only steps 3 and later run
