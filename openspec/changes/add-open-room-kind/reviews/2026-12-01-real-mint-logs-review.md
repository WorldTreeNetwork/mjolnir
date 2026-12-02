# Independent review: real-mint transport logs (2026-12-01)

Read-only. Claude Opus 5.5 reviewer. No relay, media, Framework or browser run. No log, product, or `tasks.md` edit.

Inputs: `spikes/logs/path-mint-sustained.log` + `spikes/path/mint-sustained.sh` (`be329b84`), `spikes/logs/path-mint-confine.log` + `spikes/path/mint-confine.sh` (`0e8475ca`), `spikes/rust/src/pair.rs`, `spikes/path/moq-sub.ts`. Context: accepted path contract `82078ec7` / `07788842`, `tasks.md` reconciliation `ad86b42b` (the "Real-mint transport box" note asks for this review).

## Verdict: narrow accept

The two logs are acceptable builder evidence for the claims listed under "Shown", with the limits under "Not shown". Nothing is missing that blocks accepting them for what they claim. This does not satisfy production validation, the full browser gate, or the controller deployment box.

## Shown

1. **Real `Mint.issue`.** Both scripts call `Mjolnir.Relay.Mint.issue/5` with a disposable key and env file. Mint log lines show `kind=open` and `kind=protected`, `publish=alice/**` / `bob/**`, and roots `t/<owner>/~open/standup` and `t/<owner>/standup`. Roots in the log are taken from the token's `root` claim, not typed in.
2. **Own-root reads, both roots, both transports, with live publishers.** Iroh before/after reads on open-alice, open-bob, protected-alice each receive 10–11 frames of `mjolnir-relay-frame`. WT before/after reads receive 11 frames on each own path. Publisher liveness is recorded alive before and after the negative windows (`publishers-after-iroh-negatives`, `publishers-after-wt-negatives`). The Iroh publisher totals (642 frames at ~5/s ≈ 130 s hold) agree.
3. **Cross-root, WebTransport:** open token on the protected URL gives `Error: unauthorized`, exit 1. An explicit refusal.
4. **Cross-root, Iroh:** both directions give `subscribe-timeout call=Node::subscribe ... bound_s=6`, exit 124, while the target publisher is alive and the same path reads with the own token before and after. This is bounded non-delivery beside positive controls. It is not a refusal string and not proof the path is unroutable.
5. **Scoped announce, Iroh:** `listen` on the open-alice token reports `announcements=2`, both under the open root (`alice/marker`, `bob/marker`). The live protected-root publisher was absent.
6. **Same-root sibling read is allowed** (Iroh alice token reads `bob/marker`; WT alice/bob read each other). This matches the grant, as the log notes.
7. **Participant publish confinement, as non-observation (confine log):**
   - Iroh, unique path: while Alice's `bob/alice-stamp` publisher was alive (`iroh-during ... alice-stamp=alive`) and printed `announcing`, Bob's read of that path timed out at 4 s (exit 124). The 4 s window falls inside Alice's 8 s hold.
   - Iroh, same path: during the 3 s read of `bob/marker` with Alice's `ALICE-ATTEMPT` publisher alive, the reader got 16 frames / 128 bytes. `pair.rs` sums `frame.payload.len()`, so every frame was 8 bytes (`BOB-LIVE`). No 13-byte `ALICE-ATTEMPT` frame reached that reader.
   - WT, unique path: with Alice's WT publisher alive (`wt-during ... wt-alice=alive`), Bob's read of `bob/alice-stamp` returned `frames=0 bytes=0 no-announcement`, and Bob's WT `announce` listed only `bob/marker`.
   - Bob's own path kept delivering before, during and after on both transports.
8. **Browser literal path:** Chromium kept `/…/~open/standup` in `URL.pathname`, logged `moq-connected`, and received 21 frames / 399 bytes of `mjolnir-relay-frame` with the WT publisher alive.
9. **Encoded browser paths:** `%7Eopen` and `%257Eopen` stayed encoded in `pathname` and logged neither `moq-connected` nor `moq-error` within the script's bounded wait (70 × 0.25 s, then the browser is killed). Bounded non-connection, not a finished error.

## Not shown (limits; none required for this narrow accept)

- **No explicit publish refusal on either transport.** Alice's local publishers print `published ... bytes=` and exit 0 (sustained `wt alice publish on bob path`: 285 bytes; confine: Iroh 40 frames each, WT 760 bytes). Local printed bytes are not relay delivery and not relay refusal. Confinement here rests only on Bob-side non-observation.
- **Same-path Iroh non-contamination does not separate refusal from route preference.** Bob's publisher was announced first; a relay that accepted Alice's duplicate announce and kept routing Bob's would show the same 8-byte frames. The unique stamp path is the cleaner evidence.
- **The Iroh `during listen bob token` window probably ran after Alice's 8 s publishers ended** (0.6 s + ~3.5 s read + ~4 s timeout before it starts; next line records `alice-same=dead alice-stamp=dead`). Its `announcements=1` is not evidence about Alice's announce. The stamp read and the WT announce are the in-window evidence.
- **WT same-path contamination is not testable with these logs.** `wt-session` writes a fixed `mjolnir-relay-frame` payload for every publisher. The confine script does not try WT same-path; sustained's attempt has no distinct payload and no reader in its window.
- **No matched positive control for a newly started second path.** The stamp non-observation relies on Bob's own path routing in 0–5 ms and Alice's publisher reaching `announcing`.
- **Encoded browser pathnames:** no rejection observed, only no connection in the wait. `chromium-publisher-after` was not recorded. Encoded/double may have run near or after the 130 s hold ended; that does not affect a connect claim.
- **Provenance of the sustained log tail.** After the `## chromium double` block the log does not match `mint-sustained.sh` output. The script would print `chromium-publisher-after=`, `publishers-final`, and `--- iroh publisher tails ---` (Iroh only, `tail -5`). The log instead has a hand-written `chromium-publisher-after=not recorded...` line, `--- iroh publisher totals ---` including WT sections, and the `reading notes` and `suite failures and toolchain` sections. `chromium-publisher-before=alive` is printed twice. These are builder annotations. The numbers in them are internally consistent, but they are not raw script output. The confine log matches its script line for line, and its `suite:` lines are hard-coded `say` strings, not captured output.
- **Not production.** The relay is the local `open-room-kind-spike` binary. Tokens come from a test key. This is not a deployed controller mint, and it is not a native-Safari or full browser gate. The `.13` Chromium product runs and `.15.1` (physical Safari) are separate.

## Effect on records

The `tasks.md` real-mint transport box stays as the record owner left it. This review supplies the independent assessment that box's note names as the remaining minimal action. Whoever owns `tasks.md` may tick it, quoting the limits above. The controller deployment box and `.13.2` are unaffected.
