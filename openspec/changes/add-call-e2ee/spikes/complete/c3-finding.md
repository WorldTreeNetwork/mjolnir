# C3 implementation finding (2026-12-06)

This implements the C3 contract accepted by review 38840270 (amendment 57d45424, §1–§5) under
`clients/call-crypto/` (AGPL). The MIT `native/mjolnir_room` is not changed and imports nothing
from it; `call/b58.ts` adapts its MIT `b58decode` with attribution.

Nothing here is shipped or deployed. There is no DNS, gateway route or host activation. C3 is
**not closed**: whole C2, C4, I1 and the gates listed below remain separate.

## Phases

| Commit | Phase | Contents |
|---|---|---|
| f42a6ecb | 1 parser and lifecycle | `call/`: invite, owner mint paste, credential custody, admission, relay config, media states, codec policy, bootstrap |
| 4604b9ea | 2a serving | `CallOriginPlug`, `Mjolnir.CallPage` (closed manifest, verified bytes in memory), `MJOLNIR_CALL_ORIGIN`/`MJOLNIR_CALL_RELAYS` |
| (this unit) | 2b build | `page/vite.config.ts` boundary, `finalize.mjs`, `policy.mjs`, `serve-built.mjs`, `security-headers.json`, `scripts/build-page.sh`, `scripts/check-page.py`, release hook |
| (this unit) | 3 UI | `page/{index.html,boot.ts,app.ts,call-session.ts,copy.ts,style.css}`, browser acceptance |

## Evidence

**Unit and adapter**, `logs/c3-fullrun/`, 17:31Z, Mac load about 4: the maintained runner is
ALL OK.

| Suite | Result |
|---|---|
| node | 202 (126 existing + 76 C3) |
| bun | 287 (211 + 76) |
| page-build | 13 |
| vectors | 7 |
| events, lifecycle | pass |
| tsc 6.0.3 strict | rc 0, over `./*.ts` and `./call/*.ts` |

**Mutants**

| Log | Result |
|---|---|
| `logs/c3-phase1-mutants.log` | 9/9 killed: scrub order, finally-zero, duplicate field, throw counted as unsupported, timeout reported as unsupported, guest deadline extended, stale attempt accepted, relay_host trusted, malformed invite not scrubbed |
| `logs/c3-phase2-elixir-mutants.log` | 5/5 killed: plug after Auth, forwarded host trusted, unknown path falls through, decoded path matched, query allowed |

Every mutant was restored byte-exact, checked by sha256.

**Controller.** `test/mjolnir/api/call_origin_plug_test.exs` has 13 tests, one of which is parity
over the real build; `test/mjolnir/api` has 254 pass.

**Build** `09ef58f85b71cecb17d4` (on the Framework, the single granted slot, now released)

- **Inputs.** The pinned moq js equals `git archive 4a6f522 js` (1028 files), and bun.lock hashes to
  `57106f14…c131`.
- **Bundle.** 18 manifested assets and 17 pinned packages, with NOTICES. There is no libav,
  polyfill, `.wasm`, `WebAssembly` or blob worker.
  - Both import edges in `hang/src/util/libav.ts` resolve to the typed `audio_api_missing` stub.
  - The worklet plugin's `?worklet-blob` branch resolves to a refusing stub.
- **Entry.** `index.js` has no static import, and exactly one dynamic import, of the app chunk.
- **Positive controls.** An extra file, a tampered byte, a symlink, stale sources, an unsafe CSP,
  and a libav, polyfill, wasm or WebAssembly member each make the check fail.

**Browser**, `logs/c3-accept-chromium.json`: **29/29 PASS**.

- **Setup.** Chromium 158.0.8127.107, the disposable harness relay (moq 4a6f522 plus the Mjolnir
  decider), and `serve-built.mjs` serving the built page with the shared policy.
- **Media** is synthetic (Chromium fake devices).
- **Trust is a BYPASS, not certificate validation:** `--webtransport-developer-mode` plus the SPKI
  flag for the disposable relay key only, the same arrangement as C2.
- **Owner paste** is a fixture: harness-signed tokens wrapped in the actual outer shape of
  `mj relay token --json`, with a hostile `relay_host`.

What it covers:

- **Owner journey:** owner starts with `invite_needed`, start-call shows the CLI handoff, a bad
  paste gives `mint_paste_invalid` with the field cleared, and the guest invite is composed in the
  page.
- **Guest URL:** the guest URL is scrubbed to exactly `/call`.
- **Media:** E2EE H.264 (`avc1.640028`) decodes in both directions through the relay. Screen share
  is H.264 live.
- **Privacy:**
  - storage is empty (localStorage, sessionStorage, IndexedDB, Cache Storage and service
    workers);
  - no page request carries a key or token, and no WebSocket is opened;
  - CSP blocks a same-origin fetch leak, and an image leak positive control is detected.
- **Lifecycle:** leave gives `left`, and reload gives `invite_needed`. Malformed and unknown-field
  invites are scrubbed to `invite_invalid` and never joined.
- **Codec and media states, from synthetic capability stubs:**

| Stub | State reported | Rest of the call |
|---|---|---|
| Every avc1 candidate `supported:false` | `video_codec_unsupported` | audio live, no codec |
| Capability probe never answers | `video_unavailable` after 10.1 s, with the 10-second text | never `codec_unsupported` |
| No `AudioEncoder` | `audio_api_missing` | H.264 video live |
| Camera `NotAllowedError` | `video_permission_denied` | audio live |

## Remaining gates (not claimed)

- **Browsers and networks:**
  - Firefox has not run this page; Chromium only.
  - There is no physical camera, phone or network-path evidence.
  - Real certificate trust (a deployed relay, or pinned hashes) is untested.
- **Acceptance scans:**
  - The 60-second product scan has not been repeated at length; this run was the short in-run
    scan.
  - Persistent-profile inspection was not repeated; it is a reported limit.
- **Separate work:** C4 (removal and retention), I1 (same-session replacement), whole C2,
  native/browser through-relay interop (C5), and mjolnir-rurh.5's final wording (`page/copy.ts`
  holds every string).
- **Not wired in the page:**
  - Publisher self-label `superseded_by_another_instance` (D2).
  - Make-before-break reconnect: reconnect is a manual button.

## Contract gaps and refinements, for parent review

1. **Production packaging of the page.** `priv/call` is gitignored, and the release host has no
   pinned JS workspace. As implemented:
   - the release hook builds only with `MJOLNIR_CALL_PAGE_BUILD=1`;
   - it always runs `check-page.py`, so a present page that is stale, unclosed or wrongly pinned
     refuses the release;
   - an absent page ships no call route, unless `MJOLNIR_REQUIRE_CALL_PAGE=1`.

   This keeps current deploys unbroken. **Decision needed:** commit the built page, or provision
   the pinned workspace on the release host. This is a deploy-time choice, not taken here.
2. **The query token appears in the browser's own console.** On a WebTransport failure, Chromium
   prints the full URL, `?jwt=` included, to DevTools. The page cannot suppress this. It stays on
   the device and off the network, and it follows from §3's single query-token exception. It
   should go into the security note or design limits.
3. **Runtime allowlist instead of compile-time.** `Mjolnir.CallPage` builds its allowlist from the
   verified manifest at first request, holding the bytes in memory, rather than at compile time.
   ~~The strength is the same, and it is testable without a build.~~ **Retracted (server review
   R3):** a first-request load of an editable manifest is not equivalent to a compile-bound
   allowlist, because a file substituted together with its manifest entry before first load was
   accepted. Replaced: `Mjolnir.CallPage.Bound`/`Embedded` verify `priv/call` at compile time
   and embed the bytes in the release, so nothing is read at runtime. `check-page.py`
   re-derives the canonical build id at ingestion. Only test builds keep a runtime fixture
   loader (`:call_page_runtime_dir_allowed`). The release hook still runs before
   `mix compile`.
4. **Guest refresh "same key".** This is decided by comparing a domain-separated HKDF derivation
   (`mjolnir-call/v1/same-key-probe`, zero salt) from each non-extractable handle, locally only.
   Please review; the alternative is kid-only equality.
5. **No data kind in the page.** Availability is reported per kind for video, screen and audio.
6. **`page/*.ts` is not under strict tsc.** The pinned Hang types need the full workspace. The
   build compiles it, and the browser run exercises it. `call/*.ts` is under strict tsc.
