# Proposal: normalize the three pinned hosted loaders (F4)

**Status: PROPOSAL for architecture review. Not implemented.** This responds to review 79792576
(F4 send-back through 309f41e5). The prototype under
[`spikes/f4-loader-normalization/`](spikes/f4-loader-normalization/) is a scratch build showing
the emitted form. It is not product acceptance, not a producer artifact, and not the proposed
closure check.

F1–F3 and F5, and every client and ingress acceptance, are untouched by this proposal.

## Problem

Three loads leave the closed graph through a mutable URL:
- the capture worker (`new Worker`);
- the capture worklet (`addModule`);
- the render worklet (`addModule`).

Each hosted factory computes `new URL("<hosted>", base).href` from a runtime `base`. That base is
a `URL` object shared through module-level holders (`TA`, `HN`). Their value can be changed by any
code that reaches the object: `n.pathname=…`, `TA.url.pathname=…`, a guard with a side effect, a
shadowed or generator setter, or a shadowed `URL`.

542f9060 tried to prove that chain syntactically. Each round of review found another way to
mutate it, because the property being proven (an immutable value) is not a syntactic property of
a shared mutable object.

The fix is to remove the dependency instead of proving it. Make the three loaders return constant,
versioned, literal targets, so no runtime base object participates in any of the three loads.

## Where the forms come from (pin 4a6f5224, verified by build-page.sh)

| site (pinned source) | import | call |
|---|---|---|
| `js/publish/src/video/processor.ts:5,178` | `import CaptureWorker from "./capture-worker.ts?worklet"` | `new Worker(await CaptureWorker(base))`, `base = hosted.url` |
| `js/publish/src/audio/capture.ts:16,237` | `import CaptureWorklet from "./capture-worklet.ts?worklet"` | `CaptureWorklet(hosted.url).then(async (url) => { await context.audioWorklet.addModule(url); … })` |
| `js/watch/src/audio/decoder.ts:36,443` | `import RenderWorklet from "./render-worklet.ts?worklet"` | `RenderWorklet(hosted.url).then(async (url) => { await context.audioWorklet.addModule(url); … })` |

All three default exports come from the pinned `js/common/vite-plugin-worklet.ts`. Its `load(id)`
for `<path>.ts?worklet`:
- compiles `<path>.ts` with rolldown into one ES file;
- emits that file as asset `assets/<name>.js`;
- returns this four-line virtual module, verbatim:

```js
export default async (base) => {
	if (base) return new URL("<name>.js", base).href;
	return (await import("<path>.ts?worklet-blob")).default;
};
```

Our `vite.config.ts` already intercepts the `?worklet-blob` edge (`NO_BLOB`, which refuses).
`hosted` is `hang/src/util/assets.ts` `Directory`: `set()` stores `new URL(url, document.baseURI)`,
and `get url` returns that same object. `call-session.ts:96-98` sets it to
`new URL("./", import.meta.url)`. That shared `URL` object is the base every mutation above
reaches.

## Proposed change

### 1. Build hook (one plugin in `page/vite.config.ts`, no change to pinned moq source)

A `transform` hook with `enforce: "post"` runs after the pinned plugin's `load`. It applies only to
these three module ids:

```
<MOQ_PIN_JS>/publish/src/video/capture-worker.ts?worklet   -> capture-worker.js
<MOQ_PIN_JS>/publish/src/audio/capture-worklet.ts?worklet  -> capture-worklet.js
<MOQ_PIN_JS>/watch/src/audio/render-worklet.ts?worklet     -> render-worklet.js
```

The hook replaces the whole four-line virtual module with:

```js
export default async () => "/call/assets/__MJOLNIR_BUILD_ID__/<name>.js";
```

- This rewrites only the plugin's generated loader text, never moq or application code.
- The asset emission (`emitFile`) in the pinned plugin's `load` is unchanged.

**Drift guards, all fatal at build time (fail closed):**
- **Unknown id:** any `?worklet` id outside the three-entry table is an error.
- **Changed template:** the incoming code must equal the pinned template exactly, rebuilt from
  `name` and `path`. The only allowance is one trailing newline, which the pipeline appends after
  `load` (measured in the prototype). Any change to the pinned plugin's output is an error.
- **Missing loader:** every table entry must be seen; `buildEnd` raises an error otherwise (and
  skips its own error when the build already failed, so the real cause stays visible).
- **Pinned plugin source:** `vite-plugin-worklet.ts` is part of `js/`, which build-page.sh already
  checks byte-for-byte against `git archive <pin>`.

### 2. Emitted form (measured in the prototype)

Scratch Vite build, `spikes/f4-loader-normalization/emitted-form.log`:

```js
// current (retained raw app-BD_gS9z9.js)
$M=async e=>e?new URL(`capture-worker.js`,e).href:(await o(async()=>{… import(`./_mjolnir-call_no-worklet-blob-….js`) …})).default
// normalized (prototype app-Wm3FCzLw.js)
$M=async()=>`/call/assets/__MJOLNIR_BUILD_ID__/capture-worker.js`
AA=async()=>`/call/assets/__MJOLNIR_BUILD_ID__/capture-worklet.js`
BP=async()=>`/call/assets/__MJOLNIR_BUILD_ID__/render-worklet.js`
```

- **Call sites:** unchanged (`new Worker(await $M(e))`,
  `AA(TA.url).then(async e=>(await o.audioWorklet.addModule(e),!0))`, `BP(HN.url).then(…)`). The
  argument still passes, and is ignored.
- **Fallback:** the `no-worklet-blob` chunk and its three dynamic-import edges drop out of the
  graph (current: 1 chunk, 3 references; normalized: 0, 0).
- **Hosted files:** `assets/{capture-worker,capture-worklet,render-worklet}.js` are byte-identical
  to the current build.

### 3. Manifest version substitution (existing mechanism, unchanged)

- The literal carries `BASE_PLACEHOLDER` (`/call/assets/__MJOLNIR_BUILD_ID__/`), the same
  placeholder the shell and every chunk already use.
- `finalize.mjs` computes the canonical build id over the placeholder form, then substitutes
  `/call/assets/<build_id>/` into text files.
- `check-page.py` reverses that substitution and re-derives the id.
- So the served loader returns `/call/assets/<build_id>/<name>.js`, which is exactly the
  manifest's file `assets/<build_id>/<name>.js`.

### 4. Worker type and options

- The call sites are not rewritten, so `new Worker(url)` keeps no options (a classic worker, as
  today) and `audioWorklet.addModule(url)` keeps no options.
- The hosted files are byte-identical.
- The loader returns an origin-absolute path instead of an absolute href. Both `Worker()` and
  `addModule()` resolve a relative URL against the document base. On the served page
  (`/call`, same origin) that gives the URL today's base does: `<origin>/call/assets/<id>/<name>.js`.

### 5. Closure check (replaces 542f9060's holder recognizer)

**Delete** from `closure.mjs`:
- the factory shape `p ? new URL(<hosted>, p).href : <fallback>`;
- `isBaseInit`, `isHolderClass`, `declarationOf`/`declIn`, `provenBinding`/`provenBase`;
- the holder, setter and class reference rules.

**Retain and tighten** the site binding (0654bf5f), as required by review 188d2e33:
- `new Worker(await F(x))`, `X.audioWorklet.addModule(await F(x))`, and
  `F(x).then(async u => … addModule(u) …)`;
- `F` is a top-level, unshadowed, never-reassigned declarator;
- each hosted file is loaded at exactly one site of its own kind;
- the chunk is the one holding the pinned source module.

**Add** a constant-loader rule. For each hosted `H`, `F` must be exactly
`async () => <string literal or expression-free template>` with:
- no parameters;
- an expression body (no block);
- a value equal to `PLACEHOLDER + H`.

The call argument `x` is not inspected, because a parameterless constant function cannot read it.

**Add** two refusals:
- any other occurrence of a hosted name as a string (for example a reintroduced
  `new URL("capture-worker.js", …)`, or a second loader);
- any module id `\0mjolnir-call:no-worklet-blob` or `?worklet-blob` in `bundle.json`.

The promise delivery rule is an exact emitted-form grammar, not a write blacklist. Accept only
an ordinary, non-generator async arrow with one plain identifier parameter and the pinned
expression body: an awaited matching `audioWorklet.addModule(parameter)` followed by the pinned
boolean result. The fulfillment parameter is delivered unchanged exactly once. Reject blocks,
parameter defaults/destructuring, redeclarations, loops, nested callbacks, extra handlers, wrong
callback position, optional/computed calls, extra API options and any unrecognized await/result
shape. Retain lexical factory scope, shadowing and reassignment checks. Constrain the direct-await
path to its exact supported call/API shape and options too. If the real frozen output differs,
stop and amend the finite grammar rather than broadening it implicitly.

Each check is a local AST shape test plus lexical site binding. There is no holder/object analysis
or general dataflow engine. Reject unknown forms rather than trying to prove their behavior.

## Why the current mutations stop mattering

The loader is a parameterless constant function, so its result does not depend on:
- the URL object `n`;
- the holders `TA`/`HN`, or their `set`, guard or getter;
- the setters `EA`/`UN`;
- the identifier `URL`;
- the argument passed at the site.

`spikes/f4-loader-normalization/mutations-probe.mjs` applies all ten of review 79792576's
real-probe replacements (control, initializer, member, setter-shadow, setter-reassign,
binding-reassign, mutable-initializer, mutable-holder-read, guard-side-effect, generator-setter).
For each case it applies them to both the normalized and the current real app chunk, and parses
(pinned acorn) the factory each Worker/addModule site calls:
- **normalized:** 30/30 site-cases resolve to `constant "/call/assets/__MJOLNIR_BUILD_ID__/<hosted>"`;
- **current:** 30/30 are `base-dependent`;
- every anchor applied exactly once (`mutations-probe.log`).

The remaining ways to change a load target are edits to the loader declarator or to the site
itself. The constant-loader rule and tightened exact delivery grammar must refuse those.

**The holder after normalization:** `call-session.ts` still calls `Publish.assets(base)` /
`Watch.assets(base)`, and `TA.url` is still read by `CA(TA.url)`, the libav WebCodecs polyfill.
That path imports only the refusing `_mjolnir-call_no-polyfill` module (accepted A4), so its base
never reaches a fetch. The holder then influences no load. We propose keeping the `assets()` calls
so moq's hosted-mode code paths (support caching keyed on base, hosted-file error reporting) behave
as today; removing them is optional follow-up.

## Behavioral changes

1. **No-base path.** Previously a missing base fell to `?worklet-blob`, which our build already
   made a throwing module (`worklet_blob_refused`). Now a missing base still loads the hosted file.
   The call page always sets the base, so nothing observable changes on it; the refusing module
   leaves the graph.
2. **Fixed mount.** The loader target is fixed to `/call/assets/<id>/`. The shell, chunks and
   preload helper already hard-code that base, so mounting elsewhere already requires a rebuild.
3. **New build id and artifact.** The app chunk text changes, so the content-derived build id, the
   archive and the provenance digest change. The producer path (F3) and stage (F2) do not change;
   a fresh artifact and receipts are needed.
4. **Hosted bytes:** unchanged.

## Regression controls (on implementation)

- **Real positive:**
  - real frozen build, then finalize, check-page `--require`, and `build.test.mjs` +
    `policy.test.mjs`;
  - a producer acceptance rerun (`artifact.test.sh` P0–P8, S) at the implementing commit, plus
    stage with its expected digest and the release suite.
- **Build guards** (unit tests over the exported plugin hooks):
  - template drift (one changed character) throws;
  - an unlisted `?worklet` id throws;
  - a missing table entry throws in `buildEnd`;
  - the exact template plus one trailing newline is accepted.
- **Closure, constant-loader negatives** (fixture plus real raw chunk, count-preserving):
  - literal `/unmanifested/capture-worker.js`;
  - wrong placeholder file `…/ghost.js`;
  - swapped hosted names;
  - a template with an expression (`` `${b}capture-worker.js` ``);
  - a loader with a parameter or using its argument (`async e=>e+"capture-worker.js"`);
  - a block body;
  - a non-async or non-arrow function with side effects;
  - loader reassigned or shadowed at the site;
  - a second loader for the same hosted file;
  - a reintroduced `new URL("capture-worker.js", x)`;
  - a `no-worklet-blob` edge present.
- **Retained:**
  - the 23 accepted site-replacement mutants (computed/absolute/extensionless arguments, wrong
    factory kind, duplicate site, shadowing, `.then` forms, not on audioWorklet);
  - real F1–F8 replacements.
- **Review mutations:** the ten real-probe cases will finalize *green* under the new check, and
  that is the intended result: none of them changes any load target. The receipt must show this
  with the parsed constant targets (as the prototype does), not merely an `rc=0`.
- **Callback delivery controls:** the review's parameter `var` initializer, `for...of` parameter
  write and async generator callback must fail. Also reject nested/shadowed callback parameters,
  wrong callback position, extra handlers, optional/computed calls and unsupported direct-await
  forms. Execute the actual extracted site-bound callback with a recording API for the positive
  and negative controls; finding a similarly named constant declaration is insufficient.
- **Build lifecycle controls:** reset the seen set per build; preserve an earlier build error;
  reject unknown query variants rather than canonicalizing them into the three-ID table.
- **Target-independence qualification:** ignored call arguments still evaluate and can throw or
  have side effects. Claim constant targets when the unchanged loading path executes, not
  arbitrary-mutant behavioral equivalence. Root-relative targets rely on the shell excluding a
  base element and the enforced `base-uri 'none'` policy. Validate hosted JS dependencies and
  retain final inventory, reachability and unknown-edge checks.
- **Not covered here:** browser execution of the worker and worklets. That stays in the separate
  media/browser compatibility gate.

## Alternative considered: `new URL("<name>.js", import.meta.url).href`

This also removes the shared object: `import.meta.url` is per-module and read-only, and the asset
sits beside the chunk. We don't recommend it:
- Vite's own `new URL(…, import.meta.url)` asset transform would try to resolve `<name>.js` at build
  time relative to the pinned `.ts` source, adding an interaction to guard against.
- The closure would need to accept a constructor call rather than a literal.

The literal reuses the placeholder mechanism the manifest already proves.

## Scope and non-goals

- No moq source patch, no general JS rewriting, no dataflow analysis, no sandbox.
- No change to F1–F3 (artifact custody and trust limits as accepted), F5, ingress, or client
  acceptances.
- Implementation waits for architecture review of this proposal.

## Amendment after 188d2e33 (orchestrator)

The fixed-loader direction is retained. The inherited callback recognizer is not accepted
unchanged: the exact ordinary async-arrow delivery grammar above replaces its incomplete write
analysis. This amendment is documentation only and awaits a fresh narrow architecture recheck.
