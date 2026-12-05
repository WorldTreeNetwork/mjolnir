## MODIFIED Requirements

### Requirement: Spawn selects a guest kind
<!-- base: 75dd005a2a4889c85f35c7367ac5bfa7ef48b406 openspec/specs/unikernel-guest/spec.md -->

The system SHALL accept guest kind `linux`, `unikernel` or `bun-microkernel` on HTTP spawn, `mj spawn`, and MCP spawn, and SHALL persist that kind in `spawn_config`. Kind `bun-microkernel` SHALL require a packed image produced from the selected microkernel base by deploy or spawn and SHALL follow the `bun-microkernel-guest` capability; it SHALL NOT require an entity key. On a new spawn with an omitted kind, the selected base SHALL supply the kind, defaulting to `linux` when the base declares none. A legacy persisted `spawn_config` without a kind SHALL still be read as `linux`. An explicit kind that conflicts with the selected base SHALL be rejected. Kind `unikernel` SHALL require a kernel path under the configured `unikernel_kernel_prefixes` allow-list and an entity key, and SHALL NOT require a base image or a snapshot. A kernel path outside that allow-list SHALL be rejected before a process starts. Kind `linux` SHALL keep the current rootfs, agent, virtiofs, and vsock boot.

The entity key SHALL be `entity_key`: the entity's 32-byte Ed25519 seed as base58 (Bitcoin alphabet, no checksum, each leading zero byte written `1`). The caller, the entity's owner, SHALL supply it; the system SHALL NOT make a key for a guest. A spawn of kind `unikernel` with no `entity_key` SHALL be rejected with the named error `entity_key_required`. A value that is not canonical base58 of exactly 32 bytes, or that is 32 zero bytes, SHALL be rejected with `entity_key_invalid`. Both SHALL be rejected before a process starts.

Spawn MAY take `allow`: a list of at most 7 entity names, each base58 of 32 bytes, none twice. Any other value SHALL be rejected with `allow_invalid` before a process starts. These are entities other than this host that may also complete a QUIC handshake with the guest, for example through a published port.

An entity's name SHALL be the 32 bytes Blake3 of the dCBOR of `{"alg": "ed25519", "key": <the Ed25519 public key>}`, written as base58 (homoiconic `unikernel/entity.zig`; identikey's fingerprint). `spawn_config`, the HTTP response and MCP SHALL carry the guest's name as `entity` and the `allow` list. They SHALL NOT carry the key. A persisted `spawn_config` that holds an older `peer_pin` SHALL be read without error.

#### Scenario: Linux spawn is unchanged

- GIVEN a spawn request with no kind and the default Linux base
- WHEN the guest boots
- THEN the boot path clones a rootfs, injects the agent, starts virtiofsd, and waits for vsock as it does today

#### Scenario: Unikernel spawn records the kernel and the entity name

- GIVEN kind `unikernel`, a kernel path inside the allow-list, and an entity key
- WHEN the guest becomes ready
- THEN `spawn_config` stores kind `unikernel`, that kernel path, `entity` equal to the name of that key, and the `allow` list, and no stored record, response, log line or event holds the key

#### Scenario: Two keys and one key

- GIVEN two unikernel guests spawned with two different keys, and a third spawned later with the first key
- WHEN each becomes ready
- THEN the first two report two different `entity` names, and the third reports the same name as the first

#### Scenario: No entity key

- GIVEN kind `unikernel` and a kernel path inside the allow-list, with no `entity_key`
- WHEN spawn is requested
- THEN the response is the named error `entity_key_required` and no hypervisor process starts

#### Scenario: Kernel path outside the allow-list

- GIVEN kind `unikernel` and a kernel path outside `unikernel_kernel_prefixes`
- WHEN spawn is requested
- THEN the response is the named error `kernel_not_allowed` and no hypervisor process starts

#### Scenario: Microkernel spawn records its kind

- GIVEN kind `bun-microkernel` and a release image from the deploy builder
- WHEN the guest becomes ready
- THEN `spawn_config` stores kind `bun-microkernel` and the image's hash, and no `entity` field
