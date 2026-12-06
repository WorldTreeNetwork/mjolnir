# Independent C3 server/build repair review through 47dd4bcc

**Verdict: SEND-BACK for five finite repairs below.** Credit the compile-bound runtime
and the substantial producer, staging, closure and policy improvements. This is not
whole-C3, ingress deployment, or client/media acceptance. User-appointed independent
reviewer; no delegation. Tracking remains **mjolnir-rurh.9 / mjolnir-rurh.5 open**.

Reviewed root/OpenSpec AGENTS, bd prime, parent notes, architecture acceptance
38840270, original server/build review c2efc43f, and implementation history—not just
47dd4bcc's receipts. R2/R4 producer is **bf2c5c93**; canonical ID verification is
**840604b6**; release staging, embedded page and startup requirement are **decfe476**,
with **174d9af6** receipts. R5 is **595c2ea0/d9eb06ca**. R6 is
**b00ba285/b3fb5b42/47dd4bcc**. Source inspected at clean tracked HEAD 47dd4bcc.
Unrelated untracked files and six existing stashes were preserved.

## Fresh independent evidence

Executable probes and raw results are in
[the adjacent evidence directory](2026-12-06-c3-server-47dd4bcc-evidence/).
All checks used existing local tools/dependencies; no install, full application
startup, Framework, native build, browser, deployment, or source edit occurred.

| Check | Independently observed result |
| --- | --- |
| Current policy + closure + real built-page Node suites | **51/51**, zero skips, using retained R6 working-tree page |
| Python shared header vectors | **2/2**; all 36 shared vectors exercised |
| Current artifact staging suite against retained R6 producer artifact | **15/15**, zero skips |
| Current release-script suite, archive of 47dd4bcc, retained R6 artifact; mise/native helper stubs | **5/5**, zero skips; no actual release compiled |
| Source-reloaded focused Elixir suites using existing dependency BEAMs | **73/73**: header schema, bound page, real Node/Bandit wire parity, origin routes, Unix ingress |
| Dependency tree receipt of the parser/build workspace | **7896 files, 32 links**, no packages absent from lock; digest **2b5a0cf305ca6152eebde70b88a70a37204ac21060bdc4c55f6bb317065fd8d7**, equal to producer pin |
| Retained R5 producer archives A/B | Both SHA256 **0664fe93aa3c5a1e1138cf95d149aa2adef95be7d003728838066bf7725a4e2d**, build **fac33f223f1a29a0e9ba** |
| Retained R6 producer artifact | Archive digest matches provenance, **45d42e584f5c506f015c6209fa418ebfd9047e1556f86b6d6c959deb3cba7aed**, same build ID |

The Elixir runner starts Bandit and dependencies only, compiles the reviewed small
modules in memory, and enables the existing test-only runtime fixture flag. Its
73 passes include the 22-request direct-mode parity matrix; they are not a full
controller boot or production release test. Local executable reports Elixir 1.20.4.
The release test invokes the real shell script but stubs compilation/audit/native
helper execution. Python emits existing unclosed-file ResourceWarnings; assertions
pass. The additional HEAD-upgrade probe deliberately fails one parity test.

Producer P0–P6 (fresh builds, dirty-checkout equality, tampered Bun/Node/cache and
existing-output refusal), real-bundle R5 R0–R8, B1–B3 and W1–W9 mutation results,
and packaged archive/BEAM comparison were **builder-reported receipts inspected**,
not rerun producer builds or independent mutation campaigns. Retained-archive
comparison establishes equality of those files, not fresh reproducibility on a
second machine. R6's archive differs because manifest source provenance changed;
the content-derived build ID excludes that provenance. The convenience working-tree
build's different module ordering is explicitly **not a finding**: the isolated
producer is the required reproducibility path.

## F1 — P1 / original R2: call-enabled missing artifact still reaches compile

`scripts/build-release.sh:26–33` removes priv/call, then treats every unset
MJOLNIR_CALL_ARTIFACT as off. It does not consult CALL_ORIGIN, TLS_INGRESS_SOCKET,
or REQUIRE_CALL_PAGE before `mix compile --force`.

Fresh `probe.py`, running the actual script with mocked mise/native commands in a
private temporary root, observes **rc 0 and compile reached** in all four cases:
off, configured HTTPS origin, configured ingress socket, and REQUIRE_CALL_PAGE=1.
The existing five release tests omit enabled-with-no-artifact cases; their green
result does not settle this requirement.

**Repair:** retain the off case, but refuse a missing artifact before compilation
when any supported call-enablement/requirement signal is set. Add those negative
cases to the release test. Runtime `require_page!` is correctly wired before the
supervision tree and independently tested; preserve it for enablement after packaging.
Startup failure does not substitute for the requested pre-compile failure.

## F2 — P1 / original R2–R4: ingest trusts its own provenance, with no expected digest

`artifact.py stage` takes only an artifact directory and destination. SHA256SUMS,
provenance, archive and manifest all come from that same directory. It verifies
internal consistency, not an independently expected artifact/provenance identity.
It does not validate claimed source revision/tree/hash, moq lock, tools, installation
mode, or dependency receipt. `check-page.py` compares the manifest's *asserted*
source hash with the current sources, not the provenance's source/tool contract.

Fresh `probe.py` uses explicitly synthetic input, not a producer output: copies
existing older page bytes, relabels their manifest source hash to current, and
creates provenance with all-zero revision/tree, incorrect moq/lock/Node fields and
`recorded-unpinned` install. After recomputing local sums, **stage exits 0 and
check-page --require exits 0**. This demonstrates that provenance is not checked;
it does not claim a hostile remote writer or an actual substituted production page.
Re-deriving a public content ID is useful integrity checking, not authentication.

**Repair:** require an explicit expected digest for the handed-off artifact or
provenance, supplied separately by the release caller; validate the provenance
schema and expected source/tool/install pins, including refusing recorded-unpinned
production inputs. Bind compile input to that verified set. No signing service or
new deployment system is required for this finite fix.

Archive member safety itself is good: regular files/directories only, bounded
members/expanded bytes, safe components, duplicate/link/device/traversal refusal,
new destination and cleanup/rename. Fresh negative tests confirm those controls.
The checker rejects stable nested symlinks and changed bytes/stale source claims;
it re-derives the canonical ID over placeholder-form assets plus shell.

Compile-bound R3's **runtime** repair is accepted: manifest-derived policy, build ID,
shell and asset bytes become module literals; subsequent consistent substitution
and parent symlink replacement do not change served bytes. There is no production
runtime-directory override. Its remaining pre-compile filesystem assurance is
narrower: `CallPage.load` still does lstat then read, checks only leaf objects, and
independently accepts a symlinked assets parent **before** binding (fresh
`bound-symlink.exs`, two fixture assets embedded). It does not itself verify source
or canonical ID. The release checker is a separate earlier step. Do not describe
this as atomic no-follow ingestion; keep the verified staging tree private/stable
through compile and enforce ancestor/opened-file checks where that guarantee is
claimed. This is not a post-compile mutation vulnerability.

## F3 — P2 / original R4: exact-source/integrity claim exceeds producer enforcement

`produce-artifact.sh` correctly archives both source trees, checks the lock, uses
fresh frozen install with scripts disabled and isolated install environment, pins
the Bun ZIP digest and Darwin ARM dependency tree, then compares installed-tree
receipts before/after build. Those repairs address the original mutable dependency
installation problem; the workspace receipt was independently confirmed above.

However Node is accepted solely by `node --version == v26.3.0`; `NODE_SHA` is
**recorded**, never compared to an expected digest. The build runs with inherited
PATH/environment, unlike the frozen install, so the executable/environment consumed
by Vite is not hermetically bound to the measured tool. The producer also executes
`$HERE/scripts/tree-receipt.mjs` and `$HERE/scripts/artifact.py` from the live checkout,
rather than the archived MJOLNIR_REV. These are concrete code paths, not evidence
that the installed Node or helpers were actually corrupted. The P4 wrong-version
control does not test same-version altered bytes or Node environment injection.

**Repair:** verify and execute one explicit pinned Node binary, run the build under
a bounded clean environment (including Node options), and execute producer helpers
from the selected source snapshot or separately pinned producer revision. Add
same-version altered-tool and dirty-helper controls. Non-Darwin platforms without
a recorded tree pin remain unsupported for verified production artifacts; the
recording escape hatch must remain distinguishable at ingest (F2).

## F4 — P2 / original R5: worker/worklet sites are counted, not bound to their URLs

`closure.mjs` now parses JS imports and CSS dependencies, checks bundler graph
membership/reachability, and rejects the original absolute-import/CSS mutants.
`finalize.mjs` requires, consumes and deletes bundle.json and modules.json before
forming the served set. The three hosted files are explicit: capture-worker.js,
capture-worklet.js, render-worklet.js (one worker and two audio worklets).

But Worker and addModule validation records only the containing chunk and total
site counts. `has()` accepts any chunk containing the pinned source module; it
neither checks the call's argument nor ties it to its hosted factory. Hosted new
URL validation also ignores the base argument. A URL edge elsewhere in the chunk
can keep the hosted file reachable even when the actual loading call changed.

Fresh `closure-probe.mjs` uses the existing passing fixture and pinned parsers,
replacing existing sites rather than adding sites. All return **errors: []**:

- `new Worker(ctx.workerUrl)`;
- `new Worker("/unmanifested-worker")`;
- `addModule(ctx.moduleUrl)`;
- `addModule("/unmanifested-worklet")`;
- existing capture-worker URL factory with base `"https://elsewhere.example/"`.

**Repair:** validate the supported loading expression and its hosted base/factory
binding at each actual site; reject unsupported computed/absolute forms, including
extensionless URLs. Add replacement mutants that preserve site counts and chunk
membership. No general JavaScript sandbox is requested. The existing 33-test
closure suite passes but does not cover these replacements. This is an enforcement
gap, not a claim that today's emitted application uses those bad URLs.

## F5 — P2 / original R6: HEAD upgrade denial leaks a body in serve-built

`serve-built.mjs`'s rawDeny handler always writes `not found`, including HEAD.
Fresh `head-upgrade.exs` adds a single HEAD /call request with Connection: Upgrade
and Upgrade: websocket to the existing **real** Node/Bandit parity harness:

```
wire comparison: {"HEAD upgrade", 404, "", 404, "not found"}
```

Headers match after the existing transport exclusions; status is 404 in both.
This is a body-suppression mismatch, not the acknowledged Connection difference.
**Repair:** rawDeny must suppress HEAD response bytes while retaining the correct
representation Content-Length, and the wire suite must cover HEAD upgrades.

The rest of R6 is credited narrowly: all 36 vectors agree in JS/Python/Elixir,
header names/values and CSP directives are constrained, shell/asset cannot override
common policy, every application denial has the fixed safe policy, and Host is
single/canonical with exact configured port/default. Current shell/asset/ordinary
HEAD/error/GET-upgrade responses match in the 22 tested direct-mode cases. No
cookie header was observed.

Parity excludes Date, Connection and Keep-Alive; Node closes upgrades while direct
Bandit may retain the connection. Parser-level 400s are native adapter responses
and are not claimed to have the application denial policy or exact parity. Gzip/
Content-Encoding negotiation is excluded: comparisons omit Accept-Encoding, while
Node mirrors Bandit's Vary. These limits do **not** excuse F5. Node acceptance
serving mirrors direct mode, not the protected Unix listener's separate authority
and body/tail-close contract. No new claim of TLS provenance follows from Node.

## R1 and remaining gates

Retain accepted TLS-only Unix ingress and d7482373 normalized-target amendment;
indistinguishable target aliases are not reopened as original-contract violations.
Reviewed terminal listener authority/body denial code and cc0dc9d6 wire recheck;
fresh ingress tests passed as part of the 73. **.9.11.1/.2/.3 remain closed finite
repairs.** Linux distinct-identity socket custody and real gateway TLS → Bandit
integration remain open; no Rust gateway rebuild or remote check ran here.

The .9.12 video-only acceptance at 8cd7c998 and other client/media decisions are
outside this review and unchanged. C4/I1, full media/browser/native compatibility,
artifact transfer through deploy.sh, production activation and whole C3 remain
separate gates. Resolve F1–F5 and re-review their bounded controls; do not expand
this into a new parser, signing infrastructure, or deployment campaign.
