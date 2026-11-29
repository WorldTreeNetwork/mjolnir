# Assessed owner is the product setup key

Scratch note only. The moq patch series through canon-scatter `892a88ce` is unchanged. Production pin `3cf09e91171880528a06fd3836a34c7b67bd509c` is unchanged. Nothing was installed into `spawn_web_decider` or the scratch `Slots` map. This is not a full gate.

## What ran

`native/mjolnir_relay/src/assess_tenant.rs`. Each root is an EdDSA token signed with `moq_auth::Key` and accepted by `assess`. The grant's `root` is the string `Admission::decide` uses. Open `t/<id>/~open/room`, protected `t/<id>/room`, wide `t/<id>/extra/room`, and bare `t/<id>` are the same canonical owner. A token whose owner is `not-an-owner` fails `assess`. `owner_of_root` returns `BadRoot` for that string and for a trailing empty segment. With a session cap of 1, the protected, wide, and bare roots of the live owner are `SessionsFull`. A second assessed owner is admitted and stays at 1 when the first guard is dropped. The first owner's session count goes to 0.

`Held` is a test latch of 18 bytes keyed by that owner. Dropping the setup guard does not change it. `Held::release` returns 18 once and then 0. It is not `coding::Writer`, not `Delivery`, and not the moq observer book.

## Not this run

Scratch WebTransport `connection::start` still reserves through the fixed-grant decider and `slots::canonical_owner`. That map still accepts a non-canonical alias and still omits the product verifier. Mixed Iroh and WebTransport on one `Admission` was not executed. A moq terminal that stays pending across a real moq setup-slot drop was not executed.

## Framework

Slot claimed `2026-11-29T21:37:51Z`. The laptop checkout was not left modified. The crate was copied to `/tmp/relay-assess` with `native/vendor/moq-webrtc`. One job, offline, `CARGO_TARGET_DIR=/tmp/moq-hook-target`, rustc from `/tmp/rust-1.98.1-root`.

```bash
cd /tmp/relay-assess/mjolnir_relay
unset RUSTUP_TOOLCHAIN
PATH=/tmp/rust-1.98.1-root/bin:$PATH \
  CARGO_TARGET_DIR=/tmp/moq-hook-target \
  CARGO_BUILD_JOBS=1 \
  cargo test --offline --lib assessed_owner_is_the_setup_key_and_outlives_the_slot -- --test-threads=1 --nocapture
```

A first attempt copied only `lib.rs` onto the laptop checkout and compiled that older tree: `CARGO_STATUS=101`, `E0583` missing modules. That checkout was restored with `git checkout`. The scratch copy then finished in 3m 22s. Binary `/tmp/moq-hook-target/debug/deps/mjolnir_relay-d68059367fa199ce`. `1 passed; 58 filtered out`. `CARGO_STATUS=0`. Log `/tmp/mj132-assess-tenant.log`. `/tmp/relay-assess` removed. Target kept. Slot released `2026-11-29T21:51:07Z`.
