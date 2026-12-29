VERDICT: SEND BACK

Reviewed `89730610` and `7ff5ecd7` together against `bef39ecd`. Both original cases are fixed. One new HTTP-01 cleanup regression remains.

## Findings

1. **An explicitly empty ready token now leaves the HTTP-01 file behind.** `native/vendor/instant-acme/src/lib.rs:159-162`, `native/mjolnir_gateway/src/acme.rs:570-583,595-607`. Take a one-name order with a normal HTTP-01 authorization and no tokenless alternatives. The CLI writes the key authorization. The ready POST returns HTTP 200 with type, URL, processing status and `"token":""`. Let the next order response be invalid. Upstream 0.7.2 accepted an empty JSON string, so `bef39ecd` reached the invalid-order branch and removed the file (parent `acme.rs:538,550-555`). The new check returns an error immediately. The CLI drops the path vector without removing the file, which the daemon can still serve if readable (`native/mjolnir_gateway/src/main.rs:619-625`). An **omitted** ready token already caused early return in the parent. The explicit empty string establishes the regression.

   Keep the strict ready check. Remove all files planted by this invocation before propagating a ready error, or use a cleanup guard. The smallest regression test needs one valid HTTP-01 authorization and a ready reply with an explicitly empty token. Assert the ready error, no order poll and removal of the planted file. A missing-field variant can use the same fixture.

## Re-check

- `native/mjolnir_gateway/src/acme.rs:547-583` checks all non-valid authorizations before writing. The subsequent passes use the same immutable vector and deterministic selector. A missing HTTP-01 token on B leaves A unpublished and sends no ready request.
- `native/vendor/instant-acme/src/lib.rs:68-73,150-179,445-452` and `src/types.rs:265-266,280-293,434-440` cover the parsing paths. Authorization lists now tolerate tokenless alternatives. Direct `Order::challenge` also accepts them and has no gateway caller. Refresh, order creation, finalization and certificate polling use order state with authorization URLs. The ready response must parse and have a nonempty token before any flow polls.
- `native/mjolnir_gateway/src/acme.rs:97-126,407-433,674-687,761-797` selects by exact type and skips valid authorizations. Manual DNS collects all records before confirmation. The daemon requests one identifier and uses only the first non-valid authorization. Neither uses a discarded challenge's token or URL. A ready error becomes `OrderFail`, and `native/mjolnir_gateway/src/issuer.rs:415-428,450-471` handles the retry and attempts TXT deletion.
- The alphabet check accepts the stated Let's Encrypt format and both fake tokens (`native/mjolnir_gateway/tests/live_gateway/fakes.rs:704-711,734-739`). It rejects padding, standard-base64 punctuation and non-ASCII characters. It does no decoding or length check. The tests at `acme.rs:1074-1161` exercise their stated parsing and selection cases. The positive fake cannot establish ready-error cleanup. The absence of a separate two-name negative test is acceptable given the unconditional preflight.
- `native/mjolnir_gateway/Cargo.toml:36`, `native/Cargo.toml:41-42` and `native/Cargo.lock:2927-2931` select the reviewed path at 0.7.2. The dependency and override are unconditional. Deployment includes the sources and runs the locked release build from the gateway directory (`scripts/deploy.sh:78-82,102-104`, `scripts/build-native.sh:67-69`).

## Can follow

- `native/vendor/instant-acme/VENDOR.md:7` and `src/types.rs:261-266` should distinguish omission from an explicit empty string. Upstream rejected only omission. The patched parser maps both to the same value.
- `native/mjolnir_gateway/src/acme.rs:117-126` and `src/main.rs:598-608` still differ on length. A 129-character ASCII token passes selection but the HTTP handler refuses it. This predates the patch.

## What I ran

- Read the first review, compared both Git diffs, traced callers and checked deployment filters. `git diff --check bef39ecd 7ff5ecd7` passed. Cached 0.7.2 archive SHA-256 matched the parent lock. The vendor manifest matched `Cargo.toml.orig`. The Rust source diff showed only the serde default and documentation plus the ready check.
- From `native/mjolnir_gateway`, `cargo tree --frozen -i instant-acme -e features` and `cargo tree --frozen -e normal,build -i instant-acme` resolved the local vendor with the expected default features. The Linux-target tree stopped because `netlink-packet-core 0.8.1` was unavailable offline. Used only `CARGO_TARGET_DIR=/Users/dukejones/work/IdentiKey/mjolnir/native/target`. No server contact, build or test run. The regression is based on control flow.
