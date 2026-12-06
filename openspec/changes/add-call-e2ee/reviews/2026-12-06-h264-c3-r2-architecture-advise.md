# H.264 / C3 round 2 architecture diff advise

> **ADVISE:** accept
> **READER:** Codex / gpt-6-astra, fresh user-appointed review sub-agent
> **SPAWN:** user-appointed reader session; no further delegation
> **CONTRACT:** 57d45424 against 44788aed; amendment-2026-12-06-h264-c3.md §§1–5, design D3/D4, spec delta, ADR 0017, tasks and c3-ready-brief.md
> **TRACKING:** mjolnir-rurh.9 and mjolnir-rurh.5 remain open

Accept for C3 implementation. A1–A5's finite architecture obligations are resolved;
no further blocking contract amendment is required. This accepts the implementation
contract, not built behavior, browser evidence, deployment or completion of C3.
Parent activation remains separate. H.264 for every browser call video publisher,
no selector, and the AGPL page boundary remain fixed.

## Scope and evidence

Read root/OpenSpec AGENTS and bd prime, the previous A1–A5 review, amendment,
D3/D4, spec delta, ADR, tasks and C3 brief. Compared the actual mint CLI/API,
Auth/router ordering, release script and browser fixture configuration. Inspected
local git objects at moq 4a6f522483168ace392718d68b58a402533c897d for video probing,
libav loading and the worklet plugin. This is a finite diff review, not a new
blind architecture exercise. Manual document consistency checking is sufficient;
no OpenSpec CLI, build, browser or production execution was used.

## A1 — resolved

The explicit capability result is implementable without pretending that the pin
already exposes typed exhaustion. At js/publish/src/video/encoder.ts:887–989,
Hang filters full RFC 6381 strings by the required prefix, tries High/Main/Baseline
with the applicable hardware preferences, and keeps quantizer/realtime probes.
Its final generic Error is not a typed exhaustion result. The adapter can classify
all-candidate supported:false using the same complete attempted configurations;
exceptions, cancellation and inconclusive probes must stay unavailable/error.
The contract now says this, rather than treating missing output as proof.

The 10-second bound has an explicit capture-ready/enabled/demand start, reset and
cancellation rules, same-attempt late recovery and stale-attempt fencing. Permission,
missing API/device, mute and encoder errors are distinct; live state is cleared
after disable/failure. Separate capture and per-kind audio states close the combined
capture failure problem. Native decode/catalog evidence remains due for exercised
profiles; baseline software evidence and insecure native TLS retain their limits.

## A2 — resolved

The dedicated trusted MJOLNIR_CALL_ORIGIN, exact GET/HEAD shell aliases and current
manifest assets, empty query, no upgrade, and terminal denial before body parsing,
vanity/AIE/Auth close the authority boundary. Forwarded headers cannot select it;
no API fallback or call cookie is introduced. Runtime configuration and gateway Host
preservation remain concrete integration work, not authorization to activate a host.

Two implementation details follow from the existing exact-denial rule. The regex
is only a prefilter: its dot character class alone does not reject dot segments;
the exact canonical manifest allowlist and explicit traversal refusal must do so.
Also, passing a wrong-host /call through current Auth can return 401 before the
router's 404 (lib/mjolnir/api/router.ex:126–136 and auth.ex:56 onward). Implement
an early terminal refusal for those call paths to meet the already specified 404;
do not add a broad Auth exemption. Neither observation changes the selected boundary.

## A3 — resolved; actual CLI contract checked

native/mjolnir_client/src/relay.rs posts {} with the CLI's resolved owner bearer.
Although MintResponse deserializes only token, --json writes the original response
bytes, not a token-only reserialization. lib/mjolnir/relay/mint.ex returns token,
expires (epoch seconds), root, publish (a string), subscribe, relay_host and kind.
The signed JWT instead has exp and array-valued publish/subscribe. The page consumes
the outer JSON contract; it must not mistake that for the decoded claims schema.

The owner paste parser can accept the actual extra metadata fields without applying
the invite fragment's unknown-field rejection to the whole CLI response. Validate
protected kind/root and the expected room/label; subsequent guest mints must match
the active call root. Ignore relay_host as a destination: configured relays are the
only authority. The relay verifies token admission; local shape/claim inspection is
not authentication. These are the stated context and trusted-routing requirements,
not a new login or token format.

One factual wording correction for implementation: {} selects protected and TTL
min(3600, configured ceiling), not always the ceiling (Mint.clamp_ttl/2). The CLI
has no TTL/kind flags. This does not block the journey because it uses returned
expires, rather than calculating life from that prose. One CLI invocation and paste
per label remains the recorded integration gap. Content keys never reach mint;
no owner bearer, in-page mint or CORS is needed. Refresh remains admission-only and
cannot extend the guest's first admitted deadline; rekey remains separate.

## A4 — resolved; enforce the entire dynamic-import boundary

WebCodecs-only, no polyfill/WASM/eval, capability gates before audio construction,
versioned hosted Publish.assets/Watch.assets, whole-graph pins, manifest-only regular
files, build before mix compile, and shared real-response header policy are concrete.
No COEP or SharedArrayBuffer assumption is introduced.

At pinned js/hang/src/util/libav.ts:29–32, Promise.all imports BOTH @moq/libav and
@kixelated/libavjs-webcodecs-polyfill. An alias for only the first package is not a
complete exclusion strategy. Implement the stated no-polyfill boundary at that
utility/import edge (or exclude both imports), preserving native success and a typed
audio_api_missing fallback. Runtime capability gates alone do not remove static
bundle dependencies. This is an implementation constraint under §4's explicit
no-polyfill and closed-graph acceptance, not a further architectural choice.

The worklet plugin emits stable assets/<basename>.js and also has a blob dynamic
import branch when no hosted base is supplied. The build must map those emitted
files into the versioned namespace and account for generated fallback chunks;
setting a base is not itself proof of graph closure. The required manifest and
bundle checks settle this during implementation. No speculative build failure is
being treated as a current contract blocker. Shared policy, MIME types and release
input verification remain acceptance criteria, not evidence already obtained.

## A5 — resolved

The controlling round-2 sequence explicitly supersedes old D3 import-first prose:
capture fragment, synchronously scrub to canonical /call and verify, bounded parse,
non-extractable import, finally-zero temporary bytes, then application import.
Malformed fragments still scrub; scrub failure refuses connection. The secret-free
empty-page/invite_needed journey remains available for owner creation and paste;
invalid credentials never construct a call session. Required canonical fields,
expected protected root/label, relay admission verification, removedLabels bounds,
secret-free errors and memory-only lifecycle give an implementer a concrete unit.
The scrub scenario's placement under the origin requirement is editorial, not an
ambiguous security contract.

History disclosure, trusted-origin limitations, fresh secret per call, guest handle
custody, owner closure and deliberate-leak controls remain intact. C4 owns removal/
retention and I1 still gates same-session replacement promises.

## Implementation handoff and retained gates

The bounded unit is bootstrap/invite/credential/session modules and the protected
page under clients/call-crypto, the early CallOriginPlug and static serving path,
the pinned browser build plus manifest/header source, and the pre-compile release
hook. Use §§1–5's finite adapter/parser/route/build/privacy acceptance cases. None
of those product tests was run or credited by this review. No new architectural
option or owner-login project is needed to start that unit.

Preserve C1/C2 code-stage and scoped I2 acceptance, full C2/media work, C4/I1 and
whole-C5 gates. C5 authenticated maxAge precedence, Watch delay behavior and the
120 ms C1 window are unchanged: no mirror buffer and no zero-maxAge override.
The O7 review and evidence files are untouched and receive no new verdict here.
No production code, host/DNS operations, builds, browser, subagents or issue closures.
