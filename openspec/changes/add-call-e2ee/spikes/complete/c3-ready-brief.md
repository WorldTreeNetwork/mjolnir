# C3 readiness brief (plan only, 2026-12-06)

This is a plan. No page code is written here. C3 starts only on parent steer, after the
codec answer and review. It does not choose a codec.

## Accepted constraints C3 must implement

From design D3, the spec requirement "Content delivery and browser persistence limits",
and Duke's answers (97d8a14, 2026-11-24):

1. **One secret per call.** The owner's explicit start-call action creates a fresh 32-byte
   secret. It is never reused for a later call, and there is no standing room link.
2. **Disclosed navigated link, plus paste as a second entry.** Fragment
   `#v=1&p=moq-e2ee-01-wip&kid=<u53>&k=<43 b64url>` with optional `removedLabels`
   (unpadded base64url JSON, at most 4096 characters and 32 unique canonical labels).
   Invalid input or overflow is rejected, never truncated. The security note must say the
   browser has already stored the invite in persistent history before any script runs
   (`logs/b3c-history-{chromium,firefox}.log`). Do not promise erasure.
3. **Hash handoff (order corrected by advise 44788aed A5, PARENT).** Capture
   `location.hash`, then **immediately and synchronously** `history.replaceState` to the
   canonical `/call`, for every load including malformed ones. A scrub failure means no
   connect. Only then parse and validate the bounded canonical fields (duplicates and
   unknown fields rejected), import with
   `importKey("raw", …, "HKDF", false, ["deriveBits"])`, zero the temporary bytes in
   `finally`, and only then dynamically import the application. `replaceState` clears the
   address bar and the current entry only. Full contract: amendment §5.
4. **Page memory only.**
   - Guest handles, parsed invite material and C1 marks live in page memory.
   - The owner's copy of the raw secret or invite lives in a private closure.
   - Nothing goes in localStorage, sessionStorage or IndexedDB.
   - Leave, call end and replacement drop the references, except read-only consuming
     handles under D5.
   - On reload, the owner and the guest both get `invite_needed` and join nothing. An
     owner who has no invite starts a new call.
5. **Secure context and headers.**
   - Served over HTTPS; WebTransport and WebCrypto require a secure context.
   - No third-party scripts.
   - A `Referrer-Policy: no-referrer` header.
   - A CSP with `script-src 'self'` and `connect-src` limited to the relay and admission
     origins.
   - The key never reaches a mint, admit or report request. The token goes only to relay
     admission.
6. **Guest lifetime.** The call ends at the token's `exp`, with a visible countdown.
   Replacement credentials are pasted into the open page, with rejoin as the fallback.
   Same-session UX is promised only after I1.

## The actual client structure today

**`native/mjolnir_room/` (MIT, per NOTICE: "no AGPL import")**
- What it is: the **open**-room page.
  - `page/room.html` and `page/boot.js`.
  - `src/room.js` (1038 lines) is `createRoom(deps)` with dependency injection.
  - `page/config.js` sets a build-time origin.
  - Tests: `node --test` over `test/room.test.js` and `test/regressions.test.js`.
- Media path: WebRTC WHIP/WHEP through the gateway, after `POST /admit` (bearer token,
  `x-mjolnir-root`). The page says "The host can read the media."
- Reusable pure helpers:
  - `classifyRoot` already distinguishes `t/<owner>/<room>` (protected) from
    `t/<owner>/~open/<room>`;
  - `compareAdmission` already refuses a kind mismatch (`protected_refused`);
  - `canonicalBroadcast` / `validBroadcast` and `consumeRoster`.
- `boot.js` reads its own fragment (`t`, `root`, `kind`, `self`, `peer`, `retry`,
  `mintRoot`) and calls `replaceState`. Requests use `redirect: "error"` and
  `referrerPolicy: "no-referrer"`.
- What it lacks:
  - a `<meta name="referrer">` is the only referrer control, and nothing serves a CSP or
    a Referrer-Policy header (`git grep` finds no server for this page);
  - no MoQ or WebTransport path;
  - no content credential.

**`clients/call-crypto/` (no LICENSE file, not listed in NOTICE, so AGPL by default)**
- `bridge.ts`: `EncryptBridge`, `DecryptBridge`, `followConnector` and the `BridgeEvent`
  union.
- `reader-policy.ts`: C1 `InstancePolicy` and `GroupTracker`, with states that already
  include `invite_needed`.
- `manifest.ts`, `owned-reader.ts` and the pinned support.
- `browser/main.ts` is a **fixture**, not product:
  - it already does the fragment read, `replaceState`, the non-extractable import and
    `raw.fill(0)`;
  - but its relay URL, token and roles come from the query string;
  - Vite aliases the pinned moq source (`vite.config.ts`).

## Decisions C3 needs from the parent before code

1. **Where the protected page lives, and its licence.** An MIT page in
   `native/mjolnir_room` cannot import `clients/call-crypto` while that is AGPL; doing so
   breaks the MIT cut in NOTICE. The options:
   - (a) relicense `clients/call-crypto` as MIT;
   - (b) put the protected page under `clients/call-crypto`, which stays AGPL, and copy
     only the pure root and admission helpers;
   - (c) make a new MIT package.

   ~~This is not decided here.~~ **Decided by the parent (2026-12-06): option (b).** No
   relicence, and no AGPL import into the MIT page. MIT pure helpers may be copied from
   `native/mjolnir_room` into the protected page with attribution, not the reverse.
2. **Who serves the page and its headers.** **PARENT direction (A2, A4), proposed
   contract in amendment §2 and §4:**
   - a dedicated configured `MJOLNIR_CALL_ORIGIN`, served static-only by the existing
     controller, with no API-origin fallback;
   - an early `CallOriginPlug` (host + method + raw path) before vanity, AIE and Auth;
   - `GET`/`HEAD` `/call` and `/call/` serve the same shell without a redirect, plus
     manifested `/call/assets/<build-id>/…` only;
   - a WebCodecs-only build with no libav or WASM, a closed generated manifest, a release
     hook before `mix compile`, and one header source shared with a built-asset acceptance
     server.

   No DNS or route activation.
3. **Codec setting.** **USER (Duke, 2026-12-06):** always H.264 for all video, no
   selector. **PARENT (A1):**
   - `video_codec_unsupported` only on explicit capability or typed exhaustion evidence;
   - no output means `video_unavailable` (`startup_timeout`/`unknown`) after a fenced 10 s
     UI bound;
   - audio and data are independent, with partial availability reported.

   Amendment §1.
4. **Owner mint and journey (PARENT, A3).**
   - No in-page mint and no CORS bearer flow. The owner pastes `mj relay token … --json`
     output per label, and the page composes guest invites.
   - Admission refresh is separate from rekey and never extends a guest's fixed deadline.
   - Relays come from trusted config only.
   - Integration gap: CLI/API paste only. Amendment §3.

## Proposed integration files (after those decisions)

Superseded in detail by amendment round 2 (§2–§5 file and test lists: `bootstrap.ts`,
`CallOriginPlug`, the build manifest, `serve-built.mjs`). The table below is kept for the
module split; the boot row now follows §5's order.

| File | Purpose | Test |
|---|---|---|
| `invite.ts` | Strict D3 fragment parser: `v`, `p`, `kid` u53, `k` 43 characters (32 bytes), `removedLabels` bounds; returns the bytes only to the importer | table test: malformed, overflow, duplicates, no truncation |
| `credential.ts` | Non-extractable import and zeroing. Owner closure: `startCall()` makes a fresh secret, `issueInvite(label)`, `discard()` on leave, end or replace | handle is not extractable; no raw bytes after discard; a new call never reuses the secret |
| `call-session.ts` | Connection, then `EncryptBridge`/`DecryptBridge`, then `InstancePolicy`. Maps `BridgeEvent` and C1 states to page states. The token is used only for admission | reload-equivalent construction gives `invite_needed` and no connect |
| protected page and boot | Security note, countdown to `exp`, paste entry, state display; `replaceState` before any `await` | leak scan as in `logs/fragment.log`, with deliberate-leak controls; storage is empty after join |
| serving config | CSP, Referrer-Policy, no third-party scripts | header check |

**Product acceptance repeats:**
- the 60 s network scan with a positive control;
- inspection of the persistent Chromium and Firefox profiles, reported as a limit, not as
  a failure;
- reload asks for the invite again, for both the owner and the guest.

## C2 and other dependencies

- **C2 (open as a whole).** C3 consumes the accepted code-stage API: the bridges,
  `followConnector`, `BridgeEvent`, and C1 states and handles.
  - Still open in C2: lite-06 wire, browser and native playback, and the codec policy.
  - ~~New from C5 (`c5-order-finding.md`): the GAP about the forward-only mirror and the
    120 ms window. It does not block C3 parsing or storage work.~~ Withdrawn by review
    d19a4cd4: the late-group behaviour comes from track freshness metadata, and Hang
    declares 30 s. C3 has no mirror dependency.
- **C4** owns what `removedLabels` means (stop rendering, retention). C3 only parses and
  bounds it.
- **I1** (paste or hashchange delivery proof) gates promising same-session replacement.
- **`mjolnir-rurh.5`** owns the page wording; the adapter exposes states only.
