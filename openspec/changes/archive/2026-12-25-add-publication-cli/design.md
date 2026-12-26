# Intention and dependencies

Start from identikey-protocol d04d432d and Mjolnir 652e34e6.
The wallet, auth signer, capability parser and publication verifier already
exist. Retain the existing offline owner and CI file formats.

| Node | Depends on | Evidence |
|---|---|---|
| add-ikey-custody | none | wallet and file select the pinned signer |
| add-publication-signers | custody | same record and signature from either source |
| add-mj-commands | none | single client, separate privileged service |
| add-ikey-capabilities | none | attenuation preserves holder and cannot expand permissions |
| verify-cli-ceremony | all | disposable offline and connected rehearsal |

Architecture review covers key exposure, deployment trust, capability versus
authority semantics and dependency direction. Hardware backends, live grants,
production signing and migration of existing user secrets are excluded.

## Signing contract

The integration point is
`identikey_wallet::signing::resolve(reference: &str, wallet_path: Option<&Path>, non_interactive: bool) -> anyhow::Result<identikey_auth::SoftwareSigner>`.
Accept a nonempty explicit wallet name, `wallet:NAME` or `file:PATH`.
Reject unknown schemes, missing and inconsistent keypairs, and missing
names even when an active identity exists. Fail before prompting if the
caller selected noninteractive mode and local unlock cannot proceed.
Use the wallet's Ed25519 seed only for the classical v1 profile. Never
generate or substitute a PQ key. A standalone key is the existing 32-byte
seed or ed25519-seed line in a private, owned regular file. No seed values
on command lines, environment or diagnostic channels.

`ikey id public` exports public information. The legacy identity export
format is a private backup and requires explicit acknowledgement. Never
pass that backup as a delegate description.

Only the publisher graph joins the wallet and publication signer types.
Pin the wallet and the publisher-root crates.io patch for identikey-auth
to the same reviewed IdentiKey git revision in mjolnir_blob_publish/Cargo.lock.
The ikey workspace uses its local wallet/auth path packages. Independent
publication, host, proxy and verifier graphs retain their own compatible
locks. Verify the existing vectors and compare signature bytes for the same
fixture seed. Wire compatibility, not Rust trait identity, crosses processes.

## Installation contract

Install a selected set of regular companion executables in one trusted,
operator-controlled directory. Resolve from the actual executable location.
Never search PATH or execute a helper in the working directory. Refuse a
missing helper, symlink escape or unexpected file. The owner kit contains
ikey and mjolnir-blob-authority. CI never needs the owner helper. The
server binary remains separately licensed and installed. Arguments carry
references only. No implicit network activation or production key creation.
The companion approach is the initial delivery. Same-process command
consolidation can follow without changing CLI contracts.
