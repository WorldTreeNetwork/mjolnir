# Fresh F4 architecture review of ccddd0c2

> **ADVISE:** send-back
> **READER:** gpt-6-astra, fresh user-assigned review session (not the proposal author)
> **SCOPE:** architecture only; one finite P2 contract repair, no implementation or closure

**Keep the three-loader normalization direction. Amend the promise-callback site contract before implementation.** The proposal's instruction to retain the accepted site binding unchanged inherits a demonstrated gap: a recognized constant factory does not establish the actual `addModule` argument when its `.then` parameter can be overwritten. This does not call for returning to holder analysis, a JS sandbox, or general rewriting.

Reviewed proposal `proposal-2026-12-06-f4-hosted-loader-normalization.md`, its complete prototype, prior reports at 0b5bcb53 and 79792576, current closure/build/finalizer/policy sources, retained pinned plugin and callers, root/OpenSpec AGENTS and bd prime, and .9/.5 history. [Fresh evidence](2026-12-06-f4-ccddd0c2-evidence/) records local source probes only. No product files, installs, Framework/heavy builds, browser, subagents, deployments or issue closures.

## Independent position

The invariant is that each actual supported loading site receives its own manifested versioned target. Pin the generator and its three identities, replace only its exact emitted template, retain its asset emission and the calling APIs, and validate the resulting bundle. A constant primitive removes the mutable URL proof entirely. The residual proof is lexical factory identity plus delivery of its resolved value to the loading API. Keep async return semantics and API options fixed. Treat root-relative resolution as dependent on the served shell/CSP base contract. Refuse unknown loading edges. Require artifact and browser evidence later. The tradeoff is a fixed mount and intentional hosted loading without a base, instead of the disabled blob branch.

## One blocking repair: constrain the `.then` delivery shape

Proposal §5 says to keep the accepted site binding and claims edits to the site are refused. In `clients/call-crypto/page/closure.mjs:340` and `:422`, the callback write check sees AssignmentExpression/UpdateExpression, but not a `var` initializer or a `for…of` assignment target. It does not require a non-generator async arrow callback either.

The fresh probe uses today's positive fixture unchanged except for its one render callback. Control and all three replacements produce `errors: []`:

```js
// accepted control
async e => (await o.audioWorklet.addModule(e), !0)
// accepted, but overwrites the same parameter binding
async e => { var e = "/unmanifested/extensionless";
             await o.audioWorklet.addModule(e) }
// accepted, but overwrites the same parameter binding
async e => { for (e of ["/unmanifested/extensionless"]) {
             await o.audioWorklet.addModule(e) } }
// accepted shape, but calling it does not execute the body
async function* (e) { await o.audioWorklet.addModule(e) }
```

Independently, the probe replaces the exact capture-worklet callback in retained normalized `app-Wm3FCzLw.js`, asserts the anchor occurs once, and parses each complete mutated chunk. Executing each extracted callback via a real Promise supplied with the constant hosted target and a recording `addModule` stub records respectively the correct target, `/unmanifested/extensionless`, `/unmanifested/extensionless`, and no load. These edits leave the normalized factory and site counts intact. No hosted-name string or blob edge is introduced, so the proposal's new refusals do not address them.

This distinguishes evidence carefully: the false greens are from the **current** checker and its existing fixture; the normalized real-chunk replacements were parsed and their callbacks executed in isolation. There is no implemented new checker to run, no normalized finalize result, and no real browser execution. The finding refutes retaining this site recognizer unchanged, not a claim that an unbuilt implementation already failed.

**Finite amendment:** specify a bounded emitted `.then` shape that delivers the unchanged fulfillment parameter exactly once to the matching audioWorklet call. Prefer matching the pinned ordinary async-arrow callback form (including its await/result shape) and rejecting unsupported bodies, over widening a write-analysis engine. Preserve factory scope/shadow/reassignment checks; cover parameter redeclaration/initialization and loop writes, nested/shadowed callbacks, generator callbacks, wrong callback position, and extra handlers/optional/computed forms outside the explicitly accepted shape. Keep the existing direct-await path equally constrained. A changed grammar must fail closed. This is one local contract correction, not an additional source transform.

Carry this repair in existing mjolnir-rurh.9/.5. No new implementation lane, holder repair or broader scope is requested. No task file or disposition banner was modified; tracking is appended to beads as instructed.

## Sound parts of the proposed architecture

**Pin and plugin order.** The retained `common/vite-plugin-worklet.ts` uses `enforce: pre`, resolves the underlying path before appending exactly `?worklet`, emits `assets/<basename>.js` from `load`, then returns the documented four-line module. A post transform sees that result after load and can replace it before its blob import becomes a dependency. The retained prototype demonstrates the three absolute IDs and disappearance of the blob chunk. Source guard inspection confirms build-page.sh compares the full JS path/hash set against a Git archive of 4a6f522483168ace392718d68b58a402533c897d and rejects symlinks. The extracted workspace has no Git repository; fresh git-object comparison was unavailable at the local paths probed. I did not rerun the source guard or a build.

The three-entry absolute-ID table, byte-exact template with only the observed optional single trailing newline, and all-three-seen condition are appropriate. Use per-build seen state, build-only application, and test hook ordering against the pinned pipeline. Unknown worklet query variants must not acquire permission by suffix accident; normal resolution failure or the final unknown-edge refusal is acceptable. Do not silently canonicalize unfamiliar IDs into the table. Failed builds must retain their original error. Later transforms are covered by validation of final output, not merely the transform's successful return.

**Kind, options and async behavior.** Source and emitted sites agree: one classic `new Worker(await F(x))` with no options, and two `audioWorklet.addModule` calls with no options, through async fulfillment callbacks. The proposed parameterless async arrow still returns a Promise of a primitive string; normal success remains asynchronous. Fresh extraction of all three retained normalized factories returns the exact constant for undefined and a wrong-base object. Hosted file bytes independently compare equal to the old raw build (full hashes in probe.log). Do not infer browser execution or classic-worker compatibility solely from the plugin's ES output mode; those bytes and their runtime behavior still need the media gate.

An ignored argument is still evaluated: a getter may throw or have side effects before the function is called. Thus the justified claim is **target independence when the unchanged loading path executes**, not arbitrary mutated-program behavioral equivalence. No analysis of mutable holders is needed to establish that restricted claim. Ambient Promise/API tampering is outside this trusted-build finite-form proof; lexical bindings within supported forms are not.

**Path, artifact and policy.** `/call/assets/<build_id>/<hosted>.js` is root-relative, not intrinsically origin-pinned under an arbitrary document base. Here the allowlisted shell excludes a base element, CSP requires `base-uri 'none'`, and script/worker policies permit self. Together with the served /call context, these paths resolve to the intended same-origin versioned asset directory. They require neither blob nor a broader CSP. Existing finalizer placeholder substitution and check-page reversal support the new string literals without redesign. Fixed /call mounting is explicit; a new app hash/build ID/archive/provenance receipt is required. CSP self alone never proves manifest membership.

**No-base change.** Explicitly accepted as the intended direction: missing base now resolves a hosted target instead of reaching the throwing blob module. This is observable in missing-base cases, even though the normal page initializes assets. Preserve async errors from the actual worker/worklet load, cache behavior and callsite options. Do not describe all mutant programs as behaviorally unchanged. Keep assets() calls and the refusing polyfill path within their existing boundary.

**Graph completeness.** Replacing a module body must not merely add strings to a manifest. Record each of the three constant-factory-to-actual-site edges, verify its hosted kind and corresponding pinned caller module in that chunk, and require exactly one load per hosted asset. Preserve exact emitted-file inventory, shell reachability, static/dynamic import checks and all unknown-edge refusals. Validate hosted JS too: the nested plugin compile must not hide external imports or secondary workers in an opaque asset. Reject duplicate/unbound hosted literals, missing assets, extra hosted scripts and blob module identities in graph metadata. The current general checks provide this foundation; removing the holder recognizer must not remove it.

## Narrow acceptance criteria for the next implementation

1. Unit guards for all three exact identities/templates, changed bytes, extra newlines, unknown IDs, missing loaders, per-build reset and original-error preservation. Inspect the real frozen pipeline's resolved IDs and post-transform emitted forms; no moq source patch.
2. Exact async zero-parameter expression-bodied constant factories, correct placeholder/name mapping, unique unshadowed/unmodified binding and actual matching site delivery. Retain earlier site negatives, add the three controls above and direct factory write/shadow controls, reject wrong kind/options, swapped names, duplicate factories/sites, expression templates, parameters, blocks and non-async alternatives. The scope is supported emitted forms, not general JS interpretation.
3. A real normalized bundle positive through finalize, check-page --require, build/policy and closure suites. Real count-preserving site negatives must fail for the intended reason. Independent target receipts must inspect the actual site-bound factory and callback, not just find a similarly named top-level constant. The prototype's name/range heuristic is useful diagnostic evidence but not the closure proof.
4. The ten prior cases may pass only with independent constant actual-target evidence. Fresh replay reports 30 normalized constant declarations versus 30 old base-dependent declarations; the three normalized functions execute to the expected literals. Their base/holder mutations are no longer required to fail. Retain old mutants that still alter the loading site/target; do not preserve irrelevant base-shape failures as acceptance conditions.
5. Fresh producer P0–P8/S and stage receipts at the implementation revision, independently expected provenance digest, final build ID substitution and all-three manifest targets, hosted-byte comparison, and unchanged policy. The prototype has run **none** of finalize, producer or stage; this review does not fill those gates.
6. Eventual real browser execution under served policy: successful classic capture-worker startup/support handshake and capture/render audio-worklet registration/execution, with network targets matching the finalized manifest and no blob fallback. This remains the separate media/browser gate, not a prerequisite to accepting a corrected architecture contract or a claim made by the present source probes.

F1–F3/F5 and all prior client/ingress acceptances remain frozen, including their documented trust/custody limits. Whole C3, distinct-identity Linux custody, actual gateway integration, C4/I1, media/native compatibility and artifact activation/deployment remain open.
