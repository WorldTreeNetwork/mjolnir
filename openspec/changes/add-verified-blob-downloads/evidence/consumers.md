# Consumer qualification — `mjolnir-weew.1`

Recorded 2026-12-23. Initial inspection used the revisions below. Integration runs follow at the end.

## Revisions read

| Consumer | `git rev-parse HEAD` | Lock pin used for the bytes |
|---|---|---|
| Hydrate `~/work/WorldTree/hydrate` | `c0925ac2cb841dbf4377f14ceb2ac9ff6699f139` | `bao-tree` 0.16.1 |
| Recrypt `~/work/IdentiKey/recrypt` | `0be9ed9a56bf4d7fd846e0c923980471dec88526` | `bao-tree` 0.16.0 |
| API Proxy `~/work/IdentiKey/api-proxy` | `da5f39027dbc964278fcd7e9f539f608cc291166` | `iroh-blobs` 0.103.1 (`IROH_BLOCK_SIZE` = chunk log 4) |

`src/hash.rs` in Hydrate last changed in `bfdb31e` (2026-09-01). The installed binary at `~/Library/Application Support/hydrate/bin/hydrate` is dated 2026-09-09. The test does not use it. It runs the binary built from the checkout above.

## Commands

```
cargo build --manifest-path ~/work/WorldTree/hydrate/Cargo.toml --bin hydrate
# /tmp/bao0160 : bao-tree =0.16.0, outboard_post_order, chunk log 4,
# then clear the sink when len <= 16384. Wrote tests/consumers/fixtures/bao-tree-0.16.0/
HYDRATE_BIN="$HOME/work/WorldTree/hydrate/target/debug/hydrate" cargo test --locked --manifest-path native/blob_conformance/Cargo.toml --test consumers -- --include-ignored
```

Two opt-in tests require HYDRATE_BIN. The other five run without sibling checkouts.

## What was executed

**Hydrate, real binary.** `hydrate hash <file>` for each acceptance length `0, 1, 16383, 16384, 16385, 32769, 49153, 100000` on `object_bytes`. `b3` decodes to the profile root and `obao_bytes` equals the postorder index length, including 0 at or below 16 KiB.

`hydrate hash --range 0,16384` on the 16,385-byte object returns a group `b3` equal to BLAKE3 of those 16,384 bytes. That value is not the file root. `range_groups` is not a tree proof.

**bao-tree 0.16.0, the function Recrypt calls, not Recrypt.** A one-shot program (command above) wrote root and index files. `postorder_outboard_matches_0160_fixtures_and_0161_call` checks them against `derive` and against `outboard_post_order` on bao-tree 0.16.1 (this crate, Hydrate's pin). Roots and index bytes match for every length above.

**API Proxy wire and index, equivalent local code.** iroh-blobs stores `PreOrderMemOutboard` (`store/mem.rs`, `PreOrderMemOutboard::create` with `IROH_BLOCK_SIZE`). `preorder_index` is that call on bao-tree 0.16.1. For 16,385 bytes (one parent) the bytes match postorder. For 32,769 bytes the length matches and the bytes do not. `AtBlobHeader::next` reads 8 little-endian size bytes before the Bao body (`get.rs`). `iroh_prefixed` / `adapt_iroh` reproduce that framing: the prefixed buffer does not decode, and the stripped body does when the pinned length matches.

## Source inspection, not an execution

**Recrypt `encrypt_streaming`** (`crates/recrypt-core/src/hybrid/mod.rs`) runs async `outboard_post_order` on ciphertext, then replaces the outboard with an empty `Vec` when `ciphertext.len() <= 16 * 1024`. There is no function that hashes caller-supplied stored bytes. The nonce comes from `OsRng`, so the shared vectors cannot be fed through `encrypt_streaming` and compared. `decrypt_streaming` rebuilds `PostOrderMemOutboard` and calls `encode_ranges` over the whole ciphertext. It does not implement this profile's one-interval response.

**API Proxy `fetch_pair`** (`crates/blob-transfer/src/fetch.rs`) does not strip a prefix itself. It asks iroh's FSM for the size, rejects a size other than the pinned length, and keeps `BaoContentItem::Leaf` bytes. Leaf bytes are the payload, not the profile body (parents plus payload). `fetch` asks for `ChunkNum(start / 1024)..ChunkNum(end.div_ceil(1024))` in 16,384-byte steps from `r.start`. An aligned group-multiple range therefore selects the same chunks as this profile. `ReadScope::normalize` in `auth.rs` first rounds `start` down and `end` up to 16,384. That is wider than `effective_interval`, which rejects an unaligned start. The test `api_proxy_grant_rounding_is_wider_than_this_profile` transcribes those two assignments. It does not call API Proxy.

The rights holder authorized extraction under MIT OR Apache-2.0 on 2026-12-23.
This fixture suite does not link API Proxy.

## Integration review

For every nonempty positive vector, encoding the same data from a preorder
index and a postorder index yielded identical Bao response bytes. The
difference is in index layout. The network response traverses parents
before children regardless of index layout. Do not reorder the wire body.
The API Proxy FSM already checks the size before consuming leaves. A separate
byte-stream adapter should validate and remove the size prefix exactly once.

The Blob Door test `http_proofs_match_the_full_matrix` also runs the standalone
HTTP source against a real loopback GatewayListener with a synthetic grant.
All vectors round-trip and consume the expected body byte counts. This test
covers the gateway protocol independently of the Iroh FSM.

## Linked consumer runs, 2026-12-23

From the Mjolnir root with the two source checkouts above, run

```sh
HYDRATE_DIR="$HOME/work/WorldTree/hydrate" RECRYPT_DIR="$HOME/work/IdentiKey/recrypt" \
  native/blob_conformance/interop/check.sh
```

All 15 cases passed with bao-tree 0.16.1. The temporary harness imports
Hydrate's hash module and calls hash_path on a real file. Both base58 roots
and raw outboard bytes matched. Recrypt-core ran encrypt_streaming with
default features off and MockBackend for key wrapping. Its ciphertext
root and index matched the independent group tree derived from each actual
ciphertext. Random nonces mean ciphertext differs between runs. This checks
storage compatibility, not the production key backend or range decryption.

For the API Proxy integration on base f01a0bb with the transfer adapter
changes in the shared checkout, export vectors and run on Linux.

```sh
out="$(mktemp -d)/vectors"
cargo run --locked --manifest-path native/blob_conformance/Cargo.toml --example export -- "$out"
MJOLNIR_BLOB_VECTORS="$out" cargo test --locked --manifest-path ../api-proxy/crates/blob-transfer/Cargo.toml -- --include-ignored
```

All 40 tests passed on aarch64 Linux with network access disabled except
loopback. The new adapter pins Mjolnir 8de6a044, checks the prefix and
uses the shared decoder. For all 14 nonempty cases the real Iroh provider
returned exactly the exported proof after the length prefix. Empty content
used the known empty root locally. The 768 KiB paced loopback transfer passed
across renewal. This evidence does not qualify network deployment.

## Recrypt proof-window integration

Recrypt d9e288d adds decrypt_proof_window. The same check.sh now produces
a Bao response from Mjolnir's conformance encoder for each real ciphertext
and passes only the authorized window into Recrypt. Every selected plaintext
slice matched across all 15 vectors. Empty content, unaligned requested
slices inside authorized groups and the final short group were included.
Key wrapping used MockBackend and trusted metadata was carried directly
from encryption. This is a local data-path test. It does not qualify a
remote key grant or the production PRE backend.
