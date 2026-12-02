# Fresh C2/I2 prep source review — 6182c3e6

**Verdict: finite SEND-BACK for source readiness.** Three prerequisites below,
tracked by **mjolnir-rurh.9.9**. This is neither C2 nor I2 acceptance. Reviewed
6182c3e6f8d3c0ab9567a716ac470d0ee5686dc4 on local main, including its prep
document/log, certificate helper/wiring, browser helpers/driver/runners,
complete_cross/native reader and dependency manifests/locks. Read AGENTS.md,
openspec instructions and bd prime. No living call-e2ee spec exists yet; the
active change remains the contract. No product edits, browser execution,
Framework access, installation, Nix, Cargo compilation, deployment, delegation
or issue closure. Other CI lane ownership of Framework is untouched.

## R1 — reconcile the exact dependency closure before compilation (P1)

The prep document's possible duplicate/carry-recompile explanation is not the
actual harness graph. Independent **locked, offline, full cargo metadata** from
`openspec/changes/add-edge-keyframes/harness/rust/Cargo.toml` succeeds (631
packages):

- `mjolnir-relay` resolves to the current local library.
- `moq-webrtc` resolves once, to `native/vendor/moq-webrtc` through the harness
  root patch. Its MoQ dependencies resolve to the same git pin below.
- `hang`, `kio`, `kio-macros`, `moq-auth`, `moq-congestion`, `moq-crypto`,
  `moq-e2ee`, `moq-json`, `moq-loc`, `moq-msf`, `moq-mux`, `moq-net`,
  `moq-pattern`, `moq-quic`, `moq-relay`, `moq-sock`, `moq-stats`, `moq-tokio`,
  `moq-uring`, and `qmux` each resolve once to
  `git+https://github.com/moq-dev/moq?rev=4a6f52248#4a6f522483168ace392718d68b58a402533c897d`.
- `moq-ext-access` and `moq-transport-iroh` resolve to
  `747b1bd0567d2f6b019a89633c04e6561ccac460`. **Zero packages use .moq-carry.**

The relay's nested `[patch]` does not become the harness workspace's patch.
That matters even for `--bin harness`: `native/mjolnir_relay/src/lib.rs:13`
unconditionally includes `enforce`. `enforce.rs:36-37` imports
`moq_net::stats::{... Reserve ...}` and `moq_relay::{AdmitFail, AdmitRoot,
SetupHold}`; lines 226 and 243 use `set_account_of` and `observer_account`.
Searches of the metadata-selected upstream source find no `trait Reserve`,
`trait SetupHold`, `set_account_of` or `observer_account`. These are introduced
by `carry/runtime.patch`; `SetupHold::account` comes in the successor
`runtime-setup-account.patch`. Thus the current source is incompatible with
this resolved graph, not merely at risk of duplicates. No compiler failure is
claimed: none was run.

The spike root's `cargo metadata --locked --offline --format-version 1
--features native-media` **fails with exit 101: lock file needs updating**.
Its root has no carry patch table either. Do not silently remove `--locked`
or infer that a successful harness metadata check proves the native fixture.

The proposed archive also names an untracked generated tree:
`git archive 6182c3e6 native/.moq-carry` exits 128, pathspec not found.
The tree is absent locally and cannot be supplied by that archive recipe.
`check-harness-patch.sh` is **not a lightweight preflight**: it ends by running
`cargo build --locked --offline --bins`. Its current metadata assertion expects
git-pin MoQ, so it would not validate a deliberately carried closure unchanged.

**Finite repair/gate:** choose and document one coherent fixture source closure
without altering accepted product bridge/C1. Either explicitly materialize the
verified carry tree and apply appropriate patches at each fixture root, or use
a separately identified compatible fixture source revision. Do not guess which
revision produced `/tmp/kf-after` or any `/tmp/mj13-*` binary. Record source
commit, source/lock hashes, carry base/patch/tree hashes if applicable, features
and selected package IDs. Resolve the spike lock explicitly as prep work.

Before broad compilation, run **only** full locked/offline metadata at each
fixture root (native fixture with `--features native-media`), fail on resolution
errors, and inspect resolve edges for exactly one intended identity per shared
MoQ crate, including kio-macros/qmux and the vendored WebRTC crate. Check the
resolved source exposes the carry API actually imported by the local library.
After parent authorization, the smallest compiler gate is a bounded
`cargo check --locked --offline --manifest-path <fixture>/Cargo.toml
-p mjolnir-relay --lib` under that fixture's graph. Only after that gate and
parent release of the heavy slot should harness/native-media compilation run.
Record build command/toolchain and resulting binary digest for the future run.
Metadata alone does not prove buildability or old binary provenance.

## R2 — preserve and await the decrypted codec result (P1)

`complete/native.rs:197-199` appends `codec:<string>` entries to Playback's
manifest. **Lines 203-205 then replace that manifest with track names alone.**
Consequently the newly added `drive.mjs:89-91` codec predicate cannot pass on
the intended fresh fixture, even if its native decoder succeeds. The claim
that this source gap is closed is premature.

Keep the codec entries in the returned result, and give the separate catalog
task a bounded completion/error contract before constructing the result. At
present it is detached, errors silently return, and the snapshot can race its
completion; retain/cancel its task when playback ends. A focused result-level
regression must prove that returned/serialized playback contains both semantic
track names and a nonempty codec read from authenticated catalog plaintext.
This can be prepared before the parent-approved native-media build.

The intended media path itself is appropriate: Firefox is selected for the
publisher; `i2native` branches before any browser receiver is opened. Native
`RemoteBroadcast` yields video frames, calls `to_i420`, and counts decoded
frames; the driver requires at least 10 plus catalog codec evidence. A codec
request such as `CODEC=h264` is not evidence of the emitted codec. The second
catalog subscription decrypts with the same credential/epoch as playback.

## R3 — bind evidence to the current publisher/run and owned processes (P1)

The driver trusts any existing `native-read-browser.json` with a passing count
and codec prefix. It does not compare `native.path` to `window.info.path`, and
there is no run ID. Independent `2026-12-02-c2-prep-result-probe.py` executes
the real driver with a **mock Playwright boundary, no browser**: a pre-existing
result for `not-alice/not-this-opaque/not-this-epoch` exits 0 with `ok:true`.
This tests the acceptance predicate, not media execution.

`i2-cross.sh:12` does remove the old JSON/admission/stop files, which prevents
the simple sequential stale-file case. It does not establish exclusive run
ownership: default P is reused, relay.pem is retained, startup/removal errors
are not fatal under `set -u`, and an older live writer can refill the pathname.
`common.rs` also ignores failure copying the current relay cert. The native
task writes JSON non-atomically; checking only existence can read partial JSON
and spuriously fail. The wrapper never waits for/checks CROSS exit status and
does not fail immediately if Vite dies or readiness times out; an unrelated
server on the fixed page port can satisfy curl. `run.sh` has analogous Vite
readiness and non-fatal setup problems. Cleanup kills saved PIDs without
waiting for owned children, so successful evidence has no clean-exit proof.

Use a fresh private directory/run nonce, strict setup failures, owned child
liveness/readiness and clean-exit checks, and atomic result publication. Bind
the result to the current run and exact publisher path/epoch before testing
decode count and nonempty codec value. Missing/malformed/error/foreign/stale
results and a failed fixture/server must produce nonzero exits. Preserve
bounded timeouts and clean up only owned processes. Test these negatives
without a browser before the expensive run. Existing malformed JSON and
ordinary pre-success driver exceptions already exit nonzero; the probe's
throwing publisher evaluation confirms the latter. Do not report all error
handling as broken.

## Narrow checks that are sound, with limits

The rolling helper computes yesterday 00:00 UTC through day +12 00:00 UTC,
exactly 13 days. `harness.rs:23-37` assigns **both** rcgen not_before and
not_after before signing, and retains DNS localhost plus IP 127.0.0.1 SANs.
The three existing standalone tests pass. Two reviewer tests additionally
pass leap/century calendar checks (2000/2024 leap dates and nonleap 2100) and
the fail-closed pre-Unix-clock panic. This was a tiny pure-std rustc test,
not a Cargo/harness build. It does not inspect a freshly built relay cert.

Node helper tests pass 4/4; extra probes refuse invalid validFrom/validTo,
reversed intervals and NaN clock. `drive.mjs` supplies actual X509 validity,
SAN and SHA-256 certificate fingerprint; the real P-256 cert created by the
mock probe selects normal pinning. `main.ts` forwards the hash to
serverCertificateHashes. `TRUST=normal` throws rather than choosing either
Chromium bypass flag. Future execution must record the generated cert's
actual fields/hash and browser launch settings. The SAN helper is a fixture
sanity check, not a general hostname validator. Firefox still sets
`ignoreHTTPSErrors:true` on its context: remove that permissive HTTPS setting
for an unambiguous normal-browser-trust run; this review does not infer that
it bypasses Firefox WebTransport hash verification. The native fixture's
`client()` still uses `tls.insecure=true`, so the browser label must not be
expanded into a claim that every native hop validates certificates.

Reconnect reads C1's own per-track `resubs.length` via inspect(), checks zero
delta and zero new `track_failed`, exactly two acceptances of one epoch, and
newly sampled playback. These are rolling-window counts, not lifetime totals;
zero track_failed is a useful independent guard against masked retry charges.
The accepted fresh retire offset/current-epoch predicate remains intact. No
new browser recovery/retire evidence was produced here.

Credential/context wiring agrees: cross tokens root at `t/<base58([9;32])>/r1`,
publisher alice; browser derives owner/room from that token, native uses the
same owner/r1/alice context, secret `[17;32]`, kid 1 and path("call"). Native
reader dave has room subscription authority. The browser C2 harness's `room`
token is a separate internally consistent fixture, not mixed into i2-cross.

`bridge.ts`, `reader-policy.ts`, `owned-reader.ts`, and `manifest.ts` are
byte-identical between c1361949 and 6182c3e6. No accepted product repair is
reopened. Node syntax and both shell syntax checks pass. Original prep logs
were read, not relabelled as new runtime evidence.

Preserve the corrected history: the 868a4650 Firefox attempt omitted the
certificate hash; that is a harness defect, not an established Firefox
limitation. Prior b5-cross-firefox evidence used hash pinning. Original
Chromium lite-06 evidence retains its developer-mode/SPKI trust bypass,
unsupported lite-07/aggregate-exit limit, scoped leak scan and synthetic
media limits. Neither that result nor this source review accepts Firefox-to-
native I2, normal-trust C2, real devices, impairment, H1/H2, C3/C4 or full C5.

Parent handoff: repair R1-R3 in source, obtain a fresh narrow review, then
request/consume the parent's explicit bounded build grant. No broad job was
started here. Existing unrelated untracked artifacts and stashes are preserved.
