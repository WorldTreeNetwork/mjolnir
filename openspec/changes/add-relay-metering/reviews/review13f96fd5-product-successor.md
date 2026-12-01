# Product enforcement and small carry successor: 13f96fd5

> **ADVISE:** accept
> **READER:** user-designated fresh Codex review sub-agent

Exact product target: `13f96fd5b5ebe03f1736367e2ec102ff9b4e7442`. Design: `26cc6b3786f30493a1673c12494cf3e9d6056d40`, `carry/setup-account.md`. Prior review: `ecd6e4ab` of `172ad773`.

**Disposition:** accept the setup-account successor and product enforcement stage, including R1 (`mjolnir-rurh.4.1`). No blocking finding. R2 pull-bound repair and accepted `release_tail` remain accepted and unchanged. This is not export/restart acceptance, the full metering gate, deployment, operator enablement, or issue closure. Parent `.4` and children remain open. No delegates or product edits.

## Binding and lifetime

The replacement answers the previous review's temporal identity objection without weakening full-root attribution. `enforce.rs:289–350` admits a canonical owner, opens the book session and root, then claims a bounded context holding that exact `RootOpen`. The account has 13 owner bits, 6 slot bits and 45 epoch bits. Owner accounts 1..4096 fit; slots 0..63 and epochs 1..2^45−1 do not overlap. Epoch zero is a gate value, never a root binding. Exhausted slots retire permanently; a fully retired owner fails closed and unwinds its book session/root lease. No hash or current-name lookup remains.

`charge` (`enforce.rs:386–402`) checks owner existence, slot, epoch and live disposition under the same state mutex used by open/drop. A late reservation after drop or slot reuse goes to that owner plus retained accounting, never to the replacement root. `SessionHold::drop` clears the live context and closes the session and root once. There are at most `max_sessions` allocated contexts per bounded owner, including retired slots. Gate lookups allocate no context; they can admit a bounded owner row as designed. All open error paths after book admission undo their acquired session/root resources.

Existing receipts retain the root generation captured at reserve. Closing a hold does not rewrite their accounting: settlement still credits the old root if remembered, otherwise retained after replacement. This differs intentionally from a *new* reservation using the old account, which always falls back after hold drop. Both same-root reopen cases are covered, with and without book-slot replacement. Issuer identity and notice validation remain intact. These account integers are internal bindings reached through verified grants and startup-installed callbacks, not bearer credentials or a new authenticator; hostile in-process replacement of hooks is not an authorization boundary.

## Runtime and transport wiring

The declared 36-line delta rebuilds stats immediately after `admit_root` and before request acceptance in `connection::start`. With a book and root map installed, `None` from the hold refuses with Unauthorized. No book preserves the admitted session; observer-only legacy installation with no root map preserves it when the hold supplies no account.

The important downstream check is in the actual materialized source, beyond the delta: `moq-net/src/server.rs:249–255` retags **both** origin handles from `server.stats`; the lite start calls it at line 269. Thus origins tagged earlier by `cluster.rs:1658,1672` do not retain the owner-only gate account for payload. The handshake, origins and `SessionGate` use the setup-owned context. `Incoming`/tokio request `with_stats` forwards to that server. Early errors and abandoned setup futures drop the hold; successful supervision owns it through teardown.

One precision point: the auth lease still holds its original stats clone from `cluster.rs:1676`. It is used for auth/registry metadata, not payload reservations. In this observer-only phase `Session::observer_account` has `inner: None`, and registry retagging returns immediately (`stats.rs:2378`). It does not restore the gate account onto active origins. Therefore “no gate account retained” is true for charging paths, not literally for every metadata clone. No product-stage defect follows from that clone.

Iroh (`iroh_sessions.rs:182–249`) now opens the hold first, builds stats from its account, and puts clones on handshake and both scoped origins. Every subsequent rejection/error drops the local hold; success carries it into the admitted session and drops it after run. Baseline/off and `mint_iroh` behavior remain on their existing branches. Global observer installation is a startup-only contract; this review does not authorize live hook replacement.

`known_n_on_webtransport_and_iroh` transfers 32 bytes for each of two owners, then requires the root to show ingress 32 and egress 32, owner settled 64, zero retained, and no outstanding/parked debt. Leaving the WebTransport gate account wired would put payload in retained and fail these assertions. Owner-only conservation would not have been sufficient, but this test checks the root too.

## Carry integrity

Independently materialized the actual helper from the exact target into a temporary repository layout. Fresh and cached runs passed. The accepted base remains byte-identical:

- `runtime.patch`: SHA-256 `0c1ed479325379993540caed18ac1d5ef4a1d93d55b8595fc0fbbf5b73700070`, tree `414417c3c6e3499ff972e57ca99579f5d074ba0a`.
- Successor delta: SHA-256 `2551387c7fc5d42a786b881426a58dc6d1c88287098e5be4f844a951b5ec4e66`, resulting tree `205fc771098e7e2a73aac400d9466a9f7c6adf61`.
- Lock: SHA-256 `449efdac5ac45397673ec036ab21a30cd88d659f93306bcc3af21ecc580803bd`.

Independent tamper probes changed the successor patch, lock, consumed `observe.rs`, and added an untracked source file. All four were refused with exit 1; the helper did not overwrite the changed files. Restoring the probe files gave exit 0. Cached validation checks actual consumed files through the existing mode/symlink-aware verifier, not just the index tree. Fresh application checks the accepted tree before applying the separately hash-pinned successor. NOTICE and Cargo metadata declare both layers. Rollback files, consumer graph, vendor and lock are unchanged; the helper still validates the 19 path packages, Iroh 1.5.0 and pinned iroh-live graph. This review accepts the successor rather than calling it the unchanged accepted artifact.

## Independent evidence and limits

Local Rust **1.95.0** isolated harness: **41 shipped tests passed**, then **42 passed** with one additional integrated probe. Complete target `admission.rs`, `owner_book.rs`, and `enforce.rs` were copied from git. The latter has only the probe appended in the temporary copy. The second run also compiles the exact successor `observe.rs` and `setup_hold.rs`. Permit/receipt/request/issuer/notice definitions were byte-checked against successor `stats.rs`. Transport installation in the first run and the stats Session container in both runs are stand-ins; these results are accounting and helper evidence, not a live transport rerun.

The additional probe checks no-book preservation; observer-only legacy preservation; installed book+map refusal of a missing account; owner-only gate epoch zero; exact setup-account rebinding and issuer preservation; 7 bytes charged to the live root; simulated setup abandonment clearing live contexts and session count; then slot reuse with 3 late bytes charged to retained and zero to the replacement root. Shipped tests cover the prior three temporal probes, both reopen cases, cap/churn/reconnect, epoch exhaustion, concurrent owners/rooms and old receipt generation/conservation.

Reproduction directory: `/var/folders/2n/bmf28cr51l7456rv53ckjv7m0000gn/T/mj-review-13f96fd5-2_9m2q9y`. Run `cargo +1.95.0 test --offline --manifest-path <directory>/Cargo.toml`. Logs: `/tmp/mj-review-13-tests.log`, `/tmp/mj-review-13-probes.log`, `/tmp/mj-review-13-carry.log`, `/tmp/mj-review-13-carry-probes.log`. Exact target source hashes:

- admission: `c8de0e3af04288e8c73a5b613297a4d72e29fe2594c4f579f3409f3351e6b979`
- owner book: `a916a902ffcb26069fc92b03cb889af6f4b46b492ce56f984ff51f5bb61919b8`
- enforcement: `2f226e7dbc4e8ee4863c8d5361d59c07038d5fd3247da31646acbd1d933e22c0`

The Framework manifest `dcdcd8743e618510ce829a4b784bc4be875fae4697ed8e63050e5959c247e5d0`, 95 unit/5 live enforcement passes plus integrations, and full Rust 1.95 all-target check remain **builder-reported** evidence from `carry/product-stage.md`. No heavy remote job or independent full relay build was started. The separate public-n0 session-cap flake `.4.3` remains open. Snapshot export, unique exported restart generation, and full acceptance through exported counters remain the next stage, not implied by this accept.
