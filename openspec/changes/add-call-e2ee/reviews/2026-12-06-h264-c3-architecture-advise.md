# H.264 / C3 fresh architecture advise

> **ADVISE:** send-back
> **READER:** Codex / gpt-6-astra, fresh user-appointed review sub-agent
> **SPAWN:** user-appointed reader session; no further delegation
> **CONTRACT:** a6eb3720, amendment-2026-12-06-h264-c3.md, D3/D4, spec delta, ADR 0017, tasks and c3-ready-brief.md
> **TRACKING:** mjolnir-rurh.9 and mjolnir-rurh.5 remain open

Five finite contract amendments are needed before page/codec implementation. The
user's H.264 decision and parent's AGPL boundary are accepted inputs, not reopened
questions. Recommend the dedicated call origin and WebCodecs-only initial build.
This review grants no DNS, host configuration, deployment or production execution.

## Independent position

1. Require avc1 on every browser call video publisher, including screen/new renditions.
2. Preserve Hang's supported-configuration and realtime probes within that family.
3. Use emitted catalog and actual decode evidence; configuration is not delivery.
4. Absence of video is not a diagnosis of unsupported encoding.
5. Keep working audio independent of video failure, and report partial availability.
6. Isolate protected executable content from terminal and login routes.
7. Scrub the URL synchronously before parsing/import can suspend or fail.
8. Treat trusted origin code as trusted, without claiming non-extractability defeats it.
9. Serve a closed, versioned asset graph with explicit runtime capabilities and headers.
10. Keep C4 removal and C5 freshness contracts unchanged while integrating C3.

Read root/OpenSpec AGENTS, bd prime, .9/.5, accepted-stage C1/C2 records and
current implementation, scoped I2 audit 8a2525bc and C5 correction d19a4cd4 /
da8d895e. The independent concerns above are compared against the reconciled
amendment and parent positions supplied with this review. Source verification used
local git objects at moq 4a6f522483168ace392718d68b58a402533c897d, not a moving
checkout or current upstream documentation. No browser build/run or media test was
performed. Existing evidence is credited within its recorded bounds.

## A1 — Separate missing video from proved codec refusal

The amendment §1.3 and D4 currently turn “capture present, no avc1 resolved within
a bound” into `video_codec_unsupported`. This is an incorrect diagnosis, not a
wording nit. Pinned `js/publish/src/video/encoder.ts:115-126,165-170,204-212,887-989`
distinguishes public error/configuration/activity from private resolution failures;
activity also depends on enablement/demand. Initial `active` is false, not unset.
`#bestCodec` filters RFC 6381 strings with `startsWith(target.required)` and runs
capability/quantizer/realtime probes. No output alone proves none of those probes
completed, much less that all supported H.264 configurations failed.

Amend the contract to reserve `video_codec_unsupported` for explicit capability or
typed probe-exhaustion evidence for the attempted configuration. Missing API,
permission denial, no device/capture, user-muted/disabled, startup timeout and
encoder failure need distinct bounded reasons where observable; otherwise expose
`video_unavailable` with an unknown/startup-timeout reason. Do not scrape console
strings or infer unsupported from a timer. Retain late-success recovery without
reviving a replaced/closed attempt. Set a finite startup deadline in the adapter
contract and specify its reset conditions; it bounds UI waiting, not diagnosis.

Audio and data may continue when their own capture/codec/transport paths work.
Camera denial must not automatically destroy a working microphone or require
combined audio+video capture success. Conversely audio API/permission failure must
be reported, not covered by an unconditional “audio continues” promise. Test slow
startup then success, disabled/no-demand video, capture denial, explicit failed
H.264 probes, and healthy audio with unavailable video. No alternate video codec,
selector, or successful-video claim is permitted. Initial failure advertises no
usable video; post-success disable/failure must not leave stale “live” UI/catalog
state mistaken for current output.

The avc1 prefix is correct at this pin. Baseline avc1.42E01E software evidence in
Firefox 157 demonstrates that recorded configuration/direction, not every device,
profile or native TLS trust. High/Main candidates retained by Hang require actual
emitted-catalog/native decode validation when exercised. The native hop in the
accepted receipt remains insecure. All call publishers use H.264 now; future
selection waits for broader native codecs as Duke decided.

## A2 — Dedicated origin requires an enforced route boundary

Accept a dedicated call origin served by the existing controller. Do not accept
API-origin `/call` plus COOP/frame-ancestors as equivalent isolation: those headers
do not separate same-origin script/storage authority. Do not expose the whole
controller on the new host. Gateway `main.rs:827-837,1111` routes a local backend
by host and proxies it; `VanityHostPlug.call/2` skips `/api/` and passes unknown
hosts onward. Its pattern is not a call-route allowlist. The special site-path
control-plane refusal at `main.rs:600-650` is not a blanket property of every
local route, and does not by itself implement a `/call` allowlist.

Specify a configured canonical call host and exact GET/HEAD shell/asset routes,
with all other paths/methods on that host denied before Auth, AieRouter, vanity
lookup or normal dispatch. `/api`, `/auth`, `/term`, upgrades, encoded path
variants and traversal must not fall through. Unknown/forged Host or forwarded
host must not select this boundary. Controller enforcement is needed even if
gateway configuration also restricts it. Define `/call` versus `/call/` without
redirecting an invite-bearing navigation to another origin. Serve the page only
on the selected host, with explicit localhost test configuration; no implicit
API-origin fallback. The deployment route remains a future authorized operation.

`Auth.call/2` currently precedes router matching and has no public `/call` rule
(`router.ex:126-136`, `auth.ex:43,56-96`). Adding two router handlers alone therefore
does not make a public page. Include the exact early dispatch/auth exemption in
the planned write-set, scoped by host and method, never a broad auth bypass.
Existing `mj_term` is Secure/HttpOnly, host-only, Path=/, SameSite=Lax
(`router.ex:180-186`). Preserve that cookie; call pages must neither set nor copy
it. A separate hostname isolates origin but is not necessarily a separate site:
do not rely on SameSite alone to protect API mint operations.

## A3 — Complete owner mint and network credential contracts

Adding an API hostname to CSP does not enable cross-origin owner minting.
`router.ex:239-275` requires an authenticated user with relay:join; existing Auth
also accepts the terminal cookie/query JWT. Source search found no CORS handler
that supplies the proposed cross-origin mint contract. Define before code either
an explicit owner bearer-credential handoff and narrowly scoped CORS mint route,
or keep owner mint in the existing owner surface and deliver the resulting
per-guest admission token to C3. Do not silently ship a nonworking owner action.

For in-page mint, specify memory-only owner auth obtained without secret-bearing
redirect/query URLs; `credentials: omit`, explicit Authorization, exact allowed
call Origin/method/headers, preflight handling and rejection of unrelated origins.
Do not add wildcard/credentialed CORS to the controller or reuse terminal cookies.
No content secret, invite text, or content-key handle reaches mint. Guest room
tokens are admission credentials, not owner mint credentials; token refresh is
separate from rekey and does not restart the guest's fixed expiry countdown.

Relay destinations must come from trusted configuration, not arbitrary invite or
query URLs. Enumerate actual HTTPS/WebTransport and, only if enabled, WSS endpoints
in connect-src, with ports. Reject userinfo, arbitrary schemes, URL-template/header
injection and redirects; do not copy fixture `relay`/`hash`/token query knobs.
The WebTransport admission JWT URL is the existing explicit token-only exception
to “no secret-bearing URLs”: permit it only to the selected relay, redact query
credentials at logging/error/report boundaries, and never include content keys.
Browser/static URLs after bootstrap contain neither token nor key. No third-party
analytics, fonts, scripts or credential persistence. Report errors as bounded
codes, not serialized raw Error/URL/invite objects.

## A4 — Pin the WebCodecs-only asset graph and serving policy

Choose WebCodecs-only initially, with no libav WASM and no wasm-unsafe-eval.
Removing `libav()` from fixture Vite config is insufficient: pinned
`js/hang/src/util/libav.ts:11-35` dynamically imports libav when either
AudioEncoder/AudioDecoder is missing; publish/audio/encoder.ts:575,700 and
watch/audio/decoder.ts:688,782 invoke it. Require an explicit no-polyfill build
boundary and capability gates before constructing those paths; inspect emitted
imports to prove no latent libav worker/WASM fetch. Missing audio APIs are an
honest unsupported-audio state. Do not enable WASM merely to make a build pass.

Keep the pinned worklet plugin and specify hosted same-origin assets via both
Publish.assets and Watch.assets. `js/common/vite-plugin-worklet.ts` emits
`assets/<basename>.js`, not hashed names, for audio capture/render worklets and
video capture worker. With no hosted base it instead dynamically imports blob
code. Therefore the proposed “all hashed assets, immutable” contract is false.
Use a versioned asset directory containing these stable filenames, or revalidate
unversioned worklets; immutable applies only to content/version-addressed URLs.
Use base `/call/`, an explicit `/call/assets/.../` base for the helpers, correct
JS MIME types and a generated manifest covering entry chunks, dynamic imports,
CSS, workers/worklets and headers. Serve only manifested regular files; never
general filesystem paths, source trees or an SPA fallback for missing assets.

The build must pin the complete browser dependency graph and license notices,
including publish/watch/hang/common and bundler dependencies: current
`scripts/pinned-deps.sh:27-28` covers the C2 test subset, not that graph. Record
the release build hook before `mix release` (`scripts/build-release.sh:30-33`),
ensure assets and the header manifest are available before any compile-time
allowlist is generated, and fail release packaging on missing/stale outputs.
Do not assume the current developer HOME alias in fixture vite.config.ts is a
reproducible release input.

One validated header manifest should drive production and the local acceptance
server. Prefer serving built assets locally for parity: Vite development HMR and
CSS injection can require websocket/style permissions absent from the proposed
CSP. Any development-only differences must be explicit, never production
unsafe-inline/unsafe-eval exceptions. With hosted worklets prefer self-only
script/worker sources, retain blob media only where used, and reduce img/connect
sources to observed needs. Secure context, AudioWorklet, worker capture,
VideoEncoder/Decoder, AudioEncoder/Decoder, getUserMedia and user-gesture audio
playback need distinct capability/error handling. COOP alone is not
crossOriginIsolated; no SharedArrayBuffer/COEP requirement is established for
this selected path. Add it only for a demonstrated dependency, not by assumption.
Acceptance must verify the shipped asset graph and real response headers,
worker/worklet loading and audio/video under that policy; this review did not
run that build or claim those browser checks passed.

## A5 — Make bootstrap order and privacy acceptance unambiguous

The file table promises scrubbing before await, but c3-ready-brief §3 and D3 still
describe import then replaceState. Adopt one sequence everywhere: synchronously
capture the fragment, immediately replace the current URL with a canonical
secret-free path, then parse/validate/import. Do this even for malformed invites;
if scrubbing fails, do not connect. Bootstrap must run before application imports
with side effects or error/report hooks, not merely before main.ts's first await.
No redirect/login bounce may carry the initial fragment. The shell itself is
secret-free and uses external scripts/styles under the chosen CSP.

Bound total input and reject duplicate/unknown fields, noncanonical key encoding,
invalid u53 kid, unsupported version/profile, malformed/oversized removedLabels
and context/label mismatches; do not truncate. Admission metadata supplies routing
context, not authentication by locally decoding a JWT. Validate expected canonical
root/kind/label and let the relay enforce admission. Never emit parsed secret
material in an exception. Zero temporary key byte buffers in finally, including
failed imports; retain guest handles only, owner raw material only in its private
page-memory closure. Clear paste controls and obsolete references on leave/end/
replacement; JS strings cannot be guaranteed wiped. No credential/mark storage,
service-worker credential cache, window diagnostics or query-string fixture state.

Preserve one fresh secret per call, non-extractable HKDF import, reload-needs-invite,
the navigated-history disclosure and deliberate-leak positive controls. A
non-extractable handle does not protect against malicious trusted-origin code.
Test rejected and successful bootstrap plus leave/reload, sanitization, persistent
storage inspection, and the product 60-second scan with a deliberate leak control.
C3 parses/bounds removedLabels only; C4 owns removal/retention, and I1 still gates
same-session replacement promises. Do not expand this review into C4.

## Disposition and retained acceptance

Reconcile A1–A5 into the amendment, D3/D4, spec, ADR and C3 brief before code,
then return the finite contract delta for fresh advise. Track those obligations
on .9/.5; do not close either or mark C3 complete. Earlier C1/C2 code-stage
acceptances and the scoped I2 receipt remain valid. C3 parser/lifecycle work can
consume the accepted adapter surface after this gate; full C2/media acceptance
is still separately tracked, not silently credited by page implementation.

C5's corrected freshness interpretation stands: authenticated maxAge metadata
(Hang media 30 s) and Watch delay.max affect delivery. Add no mirror buffer or
new delivery API, do not change the 120 ms C1 window, and never replace an
authenticated zero maxAge. No source/product edits, issue closure, heavy build,
host access, DNS or deployment were performed. This is contract review, not
implementation acceptance.
