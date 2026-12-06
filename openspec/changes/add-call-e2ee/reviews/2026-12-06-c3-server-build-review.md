# C3 independent server/build/security boundary review

**Verdict: SEND-BACK; no full C3 acceptance.** Reviewed 4604b9ea, 11cab3cb and
f945fe12 against architecture acceptance 38840270 and amendment A2–A5.
User-appointed independent review sub-agent, 2026-12-06. Tracking remains
mjolnir-rurh.9 / mjolnir-rurh.5, both open. Client credentials/media belong to
the other reviewer. No product edits, Framework use, browser, heavy build,
production operations, deployment, subagents or closures.

## Evidence and limits

Read AGENTS, OpenSpec instructions, bd prime, both beads, accepted architecture,
amendment, CallOriginPlug, CallPage, router/runtime config, build/release scripts,
finalizer, manifest, policy, built server, tests, NOTICE and c3-finding.md.

Fresh local checks against the existing ignored artifact 09ef58f85b71cecb17d4:

- `node --test clients/call-crypto/page/build.test.mjs`: **13 passed, no skips**.
  Includes tampered-byte, stale-source, extra-file, symlink, unsafe-policy and
  forbidden-polyfill/WASM controls. No page rebuild was performed.
- `elixir -pa '_build/test/lib/*/ebin' .../2026-12-06-c3-server-build-probe.exs`:
  source-reloaded CallPage/CallOriginPlug, existing local dependency/router BEAMs,
  **13 route tests passed**, including the actual artifact policy/MIME comparison.
  First attempt lacked the Plug application environment; starting Plug/telemetry
  corrected the standalone harness. No controller/application startup or Mix build.
- Companion Python probe uses temporary copies and synthetic raw output only.
  Results below reproduce limitations the passing tests do not cover.
- The author's **254 API tests** are reported evidence in c3-finding.md, not a
  fresh 254-test run by this reviewer. Passing 13+13 and that reported result do
  not establish shipping/packaging or full media acceptance.

## R1 — P1: origin selection is not exact (A2)

`lib/mjolnir/call_page.ex:57–82` and
`lib/mjolnir/api/call_origin_plug.ex:45–47` discard the scheme during comparison
and turn an omitted port into a wildcard. Fresh source probe with
`MJOLNIR_CALL_ORIGIN=https://call.example.test`:

```
http:80     /call -> 200
https:4443  /call -> 200
https:443   /call -> 200
parse_origin("https://call.example.test:99999") -> {"https", host, 99999}
```

The existing route tests construct HTTP/80 conns for the HTTPS configuration,
so they encode rather than detect this mismatch. This broadens the declared
origin boundary; it does not itself grant API access, because matching-host
requests still halt. Resolve the default port to 443 (80 only for explicit
local HTTP), validate port range and canonical host/origin, and enforce the
trusted scheme/authority contract. If TLS terminates upstream, explicitly define
how trusted gateway authority is conveyed; blindly trusting Forwarded or
X-Forwarded-* is not a repair. Test wrong scheme/default and nondefault ports,
malformed ports, forwarded spoofing and the chosen TLS termination arrangement.

## R2 — P1: packaging is optional even when enabled; no reproducible delivery path (A4)

`scripts/build-release.sh:19–27` correctly places its check/build before Mix
compile, but only builds with MJOLNIR_CALL_PAGE_BUILD=1 and otherwise permits a
missing directory. `check-page.py:main` consults REQUIRE_CALL_PAGE, not CALL_ORIGIN.
Runtime config merely sets strings; no startup validation requires assets.
Probe: absent artifact + configured HTTPS call origin exits **0** in the release
checker; a request then returns **404**, with no clear configuration failure.

A present stale artifact fails, as tested. An absent artifact is not a stale
artifact and currently passes. The documented release host lacks a pinned
workspace, priv/call is ignored, and no shipped route is demonstrated. Default-off
is safe as an operational default, but it is not fulfillment of the accepted
"packaging fails on missing manifest" contract. Preserve existing default-off
deploy paths; require the artifact for a call-enabled release, and reject enabled
runtime configuration with missing/invalid assets at startup with a secret-free,
actionable error. A build-time flag alone cannot detect enablement after packaging.

Minimal proposed delivery step (implementation, not host authorization): add a
separate reproducible artifact producer using an isolated checkout of the exact
moq pin, frozen lock and pinned Node/Bun/build tools. Produce a call-page archive
and checksummed provenance (Mjolnir source identity, source hash, lock/tool pins,
manifest/artifact digest). A call-enabled release takes that explicit artifact,
verifies/extracts it into staged priv/call, runs the required checker **before Mix
compile**, then packages the existing OTP release. Validate archive members and
reject links/traversal. Default-off releases need no JS workspace and remain
unchanged. Test clean staging, missing/stale/tampered artifact and the final
release's packaged bytes. Neither committing generated binaries nor installing
JS tooling on the release host is necessary; those are not the only choices.
No production build, provisioning or activation is authorized by this proposal.

## R3 — P1: first-request verification is not equivalent to a compile-bound allowlist (A4)

`lib/mjolnir/call_page.ex:99–201` loads an editable manifest and files at the first
request, then caches bytes by directory in persistent_term. It does not bind the
manifest to the release/compile artifact, validate graph pins/source freshness,
or recompute the build ID. A changed file plus changed manifest hash is accepted
before first load, even though the compiled application is unchanged. The Python
probe changes index.js, recomputes its manifest size/hash, leaves build ID and
source hash unchanged, and **check-page.py exits 0**. Hashes stored alongside
mutable content detect accidental corruption, not substitution of the set.

Once loaded, immutable in-memory bytes are a real strength: later disk edits do
not affect those bytes. Conversely, a rebuilt directory stays stale until forget
or process restart, and concurrent first loads are not serialized. File.lstat
followed by File.read is not an atomic regular-file read; only the final path
component is checked. A symlinked assets parent is accepted by the JS runtime
loader (18 assets loaded), and the Elixir loader uses the same final-component
pattern. The release checker rejects nested symlinks in a stable tree, but that
does not remove post-check replacement or lstat/read races. These are filesystem
trust/contract gaps, not claims of a remote filesystem-write exploit.

Implement the accepted compile-bound manifest/bytes, or explicitly obtain a
revised contract with a release-bound expected digest and immutable staged
artifact consumed/validated at startup. Reject symlink ancestors and verify the
opened object's type/bytes; keep deployment replacement atomic. Define cache
lifetime/reload behavior. Add post-package mutation, parent-symlink and concurrent
load tests. Retract c3-finding.md's unconditional "strength is the same" claim.

Build-ID scope: finalize hashes sorted placeholder-form emitted files + shell +
generated notices, takes 20 hex digits, then substitutes the base. This avoids a
self-hash cycle and is deterministic for identical inputs. Header policy and
manifest/provenance are outside that ID; final bytes have individual hashes.
Document that scope and verify canonical ID derivation at artifact ingestion.
The ID is neither a signature nor proof of the asserted source/toolchain inputs.

## R4 — P2: dependency provenance checks the lock, not the consumed installation (A4)

`build-page.sh:21–62` verifies bun.lock and compares js sources with git archive,
but then executes the existing MOQ_ROOT/node_modules/.bin/vite and resolves the
existing node_modules tree. It neither performs nor verifies the documented
frozen install. A changed installed Vite/plugin/dependency file with an unchanged
lock is consumed unchecked. The verified archive is not the source consumed by
Vite: a mutable workspace is checked and later read, leaving a source-change
window. Pinning the commit and lock text alone does not establish reproducibility.

Use the isolated verified tree and a fresh frozen, integrity-checked dependency
installation, with explicit tool versions, as the artifact producer in R2.
Record the build-tool graph as well as runtime modules. finalize's packages/notices
come from emitted chunks; Vite and build-only plugins are not thereby verified or
listed. The current generated runtime notices and MIT-helper attribution are
useful and the AGPL page/MIT room boundary is preserved; they do not establish
whole-build provenance. Test a changed installed dependency/tool and a changed
source after verification rather than only a changed manifest source-hash field.

## R5 — P2: the closed-graph assertion misses valid URL forms (A4)

`page/finalize.mjs:72–85` and build.test.mjs scan selected string patterns, not
all imports/workers/worklets/CSS references. The synthetic probe finalized these
successfully (exit 0, output artifact written):

```
import("/unmanifested.js"); new Worker("/missing-worker.js");
/* CSS */ body { background: url("/missing.png") }
```

These URLs are absent from the manifest. The actual current artifact passes its
inspection; this mutant establishes an enforcement gap, not evidence that it
currently contains those references. The server still refuses unmanifested files,
so the immediate failure is broken loading, not arbitrary filesystem exposure.
Use bundler metadata plus explicit hosted worker/worklet metadata and parse final
JS/CSS/HTML references; fail on unsupported/computed external loading forms.
Add absolute URL, CSS url/@import, worker/worklet and unrecognized import mutants.
Both libav import edges and the worklet-blob fallback are explicitly replaced in
the Vite boundary; current bundle tests show no emitted WASM/polyfill/blob worker.
Keep that positive evidence without calling regex scans an exhaustive proof.

## R6 — P2: acceptance server and denial/header validation are not fully equivalent (A2/A4)

`page/serve-built.mjs:38–73` does not check Host at all; --host selects the listen
address, not the request authority. It therefore cannot validate unknown-host
refusal. Its upgrade handler drops the connection instead of returning the
contract's header-bearing 404; the test explicitly permits any closed connection.
It rejects `/call?`, while Plug sees an empty query_string and permits it. Add
explicit authority tests and choose/test one empty-query-marker rule.

Production denies with a loaded page receive shared CSP/cache/referrer policy.
Wrong-host/disabled/missing-page denials call deny(nil), which omits CSP, COOP,
CORP and Permissions-Policy. The enabled/missing probe produced `{404, []}` for
CSP. JS validateHeaders rejects unsafe CSP tokens, whereas Elixir headers/1
accepts any string-map CSP containing the two required keys; neither schema
fully constrains overrides in shell/asset maps. Tighten both to the same policy
schema and safe deny policy, then compare real shell/asset/error/HEAD/upgrade
responses, including MIME and body suppression at the HTTP adapter. Existing
Plug HEAD tests inspect a retained response body, not wire-level HEAD behavior;
Node's actual HEAD suppression passes. No cookie leakage was found in current
responses; policy inputs are trusted files, not request-controlled strings.

## Retained positive boundary and handoff

Router ordering is correct immediately after Plug.Logger and before body parsing,
vanity, AIE, Auth and dispatch. The call host halts all paths; GET/HEAD shell aliases
have no redirect, asset lookup uses exact current build/name, traversal/percent
encoding and methods/upgrades/nonempty queries are denied. Forwarded headers do
not select the call host. Wrong-host canonical call paths are refused early;
there is no broad Auth bypass. No Set-Cookie or terminal-cookie reflection was
found. Relay config uses a bounded explicit HTTPS host:port list, renders an
escaped meta value, and derives connect-src from the same list; invalid relay
configuration becomes no destinations. No owner secret/control API configuration
is injected by these server modules. Request-controlled paths do not become
filesystem reads.

Resolve R1–R6 and re-review their finite tests. Preserve .9/.5 as open; no C4/I1,
full media, browser-client journey, deployment or production acceptance follows
from this server/build review. Other review work and unrelated workspace files
remain untouched.
