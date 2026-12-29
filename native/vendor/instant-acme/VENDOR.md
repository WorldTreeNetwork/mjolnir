# Vendored instant-acme

Origin: `https://github.com/djc/instant-acme` release `0.7.2` (crates.io, Apache-2.0). Source copied from the local cargo registry `instant-acme-0.7.2`. Licence file: `LICENSE` (Apache-2.0), unchanged.

## The change

`Challenge.token` in `src/types.rs` is `#[serde(default)]`. A challenge object with no `token` field deserializes with an empty token. Because the same type is the answer to `set_challenge_ready`, that function in `src/lib.rs` now returns an error when the answer has an empty token, as upstream did by failing to parse. That check is stricter than upstream in one case: an answer with an explicitly empty token (`"token": ""`) parsed upstream and is an error here; an omitted token was an error in both. `Order::challenge` (not used by the gateway) returns the challenge as parsed. Nothing else in the crate changed.

Let's Encrypt staging adds a `dns-persist-01` challenge on every authorization. Its keys are `issuer-domain-names`, `status`, `type`, and `url`. Upstream 0.7.2 and 0.8.6 both declare `token: String` as required, so serde rejects the whole authorization with `missing field `token`` and every order fails. Production does not offer this challenge yet.

The gateway still refuses to use a challenge whose token is empty. The default only lets the authorization parse.

## Drop

Delete this directory and the `[patch.crates-io]` line in `native/Cargo.toml` when an upstream release accepts a challenge that has no `token` field. Then point `instant-acme` at that release and refresh `native/Cargo.lock`.
