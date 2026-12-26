# Unified identity and publication operations

IMPLEMENTED · mjolnir-eayb · capability `publication-cli`

## Why

Unify signing and blob workflows before creating the Edgebox namespace.

## What Changes

- Accept a wallet identity or a protected file signer for publication operations. Preserve all v1 signatures and namespace checks and compatibility entrypoints.
- Expose blob, publication and server administration workflows under mjolnir and mj. Keep server licensing isolated.
- Exercise identity creation, signed authority changes and verification with disposable keys. Keep production services untouched.

No live activation, production keys or new wire formats.
