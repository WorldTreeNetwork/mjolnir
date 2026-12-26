# Publication CLI

## Purpose

Operate verified downloads and signed publications with explicit IdentiKey custody.

## Requirements

### Requirement: Publication signing
The system SHALL accept a wallet identity or a protected file signer for publication operations. Preserve all v1 signatures and namespace checks and compatibility entrypoints.

#### Scenario: Publication signing
- GIVEN a wrong owner
- WHEN the user signs a successor
- THEN no record is emitted

### Requirement: Unified client
The system SHALL expose blob, publication and server administration workflows under mjolnir and mj. Keep server licensing isolated.

#### Scenario: Unified client
- GIVEN an offline invocation
- WHEN a remote service is required
- THEN fail before network activity

### Requirement: Handoff
The system SHALL exercise identity creation, signed authority changes and verification with disposable keys. Keep production services untouched.

#### Scenario: Handoff
- GIVEN a CI identity with no owner rights
- WHEN the publisher attempts an owner operation
- THEN authorization fails

### Requirement: Explicit publication signer

The client SHALL select the requested Ed25519 identity and SHALL refuse a
failed unlock, unsupported scheme, mismatched public key or missing name.
Noninteractive operation SHALL fail if a prompt is required.

#### Scenario: Same seed, different custody

- GIVEN the same disposable key in a wallet and a protected file
- WHEN each signs the same canonical publication record
- THEN both envelopes have identical bytes

#### Scenario: Missing companion

- GIVEN an unrelated program of the same name on PATH
- WHEN the required co-installed helper is absent
- THEN the command fails without invoking the unrelated program

### Requirement: Project targets

Named publication targets SHALL resolve only explicitly selected project
metadata and a single matching file for each artifact. The signer, build,
commit, service origins and execution permission SHALL come from the caller.

#### Scenario: Ambiguous local build

- GIVEN two matching images
- WHEN a named release is planned
- THEN the command refuses before signing or uploading

### Requirement: Local application

The client SHALL submit signed records only to the fixed loopback ingest
route without proxies or redirects. The host decides whether they are valid.

#### Scenario: Dry run

- GIVEN a record file argument
- WHEN apply runs with --dry-run
- THEN no connection is opened and no file contents are sent
