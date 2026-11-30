# lite-06 profile on the scratch relay

Successor of review `d8c0f593`, which accepts `8390c00d` as WebTransport ingress identity only. This is not a production change. Pin `4a6f52248` is unchanged. The ten frozen patches, moq account-owner `68b65c9ea7502118b024ef88d5076c7faede6b100275e3a37136b0388c13b506`, and product export `d33850750cb193991f26417b17bdb4e03a26b0487676643692e01389c5ed258a` are byte-identical. Datagram and pull refusal are not this run.

`set_lite06_only(false)` is the process default. `Relay::load` copies `listen.version` only when the flag is already on, so a relay loaded earlier keeps negotiating every version. Iroh reads the flag on each handshake.

Iroh scopes the origin to the grant `t/<owner>/**` and does not rebase a relative name the way the WebTransport cluster does. The known-N broadcast on Iroh is `t/<owner>/known-b`. WebTransport keeps the relative name `known-a`.

The Iroh adapter is scratch-only. It calls `account_session` for the billed root, then `with_stats` on the subscriber producer, the publisher consumer, and `Handshake::with_stats`. A missing book still uses the fallback session. An unmapped root closes the handshake before SETUP OK. `last_account` records the account id of that session for the fixture.

## What ran

Framework, one offline job, existing `/tmp/moq-hook-target`, rustc 1.98.1 on `PATH`, `CARGO_BUILD_JOBS=1`, `--offline`. `CARGO_BEGIN 2026-11-30T21:11:29Z`, `CARGO_END 2026-11-30T21:12:10Z`, `CARGO_STATUS=0`. Test `lite06_profile_charges_known_n_on_wt_and_iroh` passed, 1.68s. Binary `/tmp/moq-hook-target/debug/deps/lite06_profile-1f40e57d0590ce18`. Slot released with `CARGO_STATUS=0`. Scratch trees removed. `/tmp/moq-hook-target` kept.

Earlier the same day, a relative Iroh name left both lite-06 sessions open and `follow` timed out at 8s (`CARGO_STATUS=101`, `2026-11-30T20:53:19Z`–`20:53:53Z`). The absolute grant path is what the passing run announces.

## Matrix

| Path | Flag | Result |
|---|---|---|
| WebTransport `moq-lite-05`, no payload | off | `established()` is `Ok`. Book stays empty. |
| Iroh `moq-lite-05`, no payload | off | Session stays open (`closed` does not fire within 500ms). Book stays empty. |
| WebTransport `moq-lite-05` on a relay loaded with the flag | on | `MoqNet(Stream(Cancel))`. QUIC has no lite-05 ALPN, so this is before SETUP. |
| Iroh `moq-lite-05` | on | Handler returns `moq_net::Error::Version` before SETUP when the ALPN is not `moq-lite-06`. Client `session.closed()` is `Cancel`. |
| WebTransport `moq-lite-06`, one publisher, two readers, 32-byte object | on | Ingress notes `[32]`. Egress notes `[32, 32]` on that owner's id. |
| Iroh `moq-lite-06`, one publisher, one reader, other owner, 32-byte object | on | Ingress notes `[32]`. Egress notes `[32]`. The first owner's notes stay `[32]` and `[32, 32]`. |

Same owner still shares one id from the full 32-byte table. The other owner's id is distinct. The cap, overflow, and shared-prefix proof is not repeated.

`with_versions(lite-06)` alone did not stop an Iroh lite-05 session: `Client::connect` returns before the peer answers, and the router still mounts every MoQ ALPN. The explicit ALPN check refuses it. Dropping that connection without waiting on `session.closed()` looks like success.

## Artifacts

- `moq-4a6f52248-lite06-profile.patch` `50d677cebb4e2b8886bfd371c43f14c8b987fb722a154d6aa1660525b455ecec`
- `mjolnir-lite06-iroh.patch` `c87c324b46c43d34b14d7027d06b80863ddc171034bc116870e05e6226658aa4`
- `lite06-profile.rs` `073218b01c3511c77c825b876f48ebc923d5baa8038b7328e6d2ce91b782f8ba`

Not a full gate. Pull lifetime, datagram composition, and export stay later.
