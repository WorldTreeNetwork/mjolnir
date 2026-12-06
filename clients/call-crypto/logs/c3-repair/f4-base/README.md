# Review 1577fcdf F4 remainder: the hosted factory base must be proven

Scope: F4 only. F1–F3 and F5 were accepted at 0b5bcb53 and are frozen; no file of theirs changed.
Code commit **542f9060**, which touches only `page/closure.mjs` and `page/closure.test.mjs`. Paths in
logs are `<repo>`, `<scratch>`, `<tmp>`, `<home>`. Every log ends in the raw `rc=`.

## What is recognized (finite, explicit forms; no general dataflow)

The real bundle sets the asset base once and reads it through a holder:

```js
hA=class{#e;set(e){let t=new URL(e,document.baseURI);if(…)throw Error(…);this.#e=t}get url(){return this.#e}}
var TA=new hA;function EA(e){TA.set(e)}          var HN=new hA;function UN(e){HN.set(e)}
IL=class{constructor(e,t){let n=new URL(`./`,``+import.meta.url);EA(n),UN(n);…}}
async function iN(){let e=TA.url,t;try{t=aN(new Worker(await $M(e)))}…}
AA(TA.url).then(async e=>(await o.audioWorklet.addModule(e),!0))
BP(HN.url).then(async e=>(await o.audioWorklet.addModule(e),!0))
```

A factory call's base is proven only if it is one of:
- **The initializer binding.** `new URL("./", import.meta.url)`, with `""+` / `+""` allowed, bound
  by an unreassigned `let`/`const`.
- **A holder read, `H.url`.** `H` is a top-level `var H = new K` where:
  - `K` is a holder class: one private field, written once, only in `set(p)`, from `p` or
    `new URL(p, document.baseURI)`, and read by `get url`. `set` may hold `if (…) throw` guards
    and nothing else.
  - `H` is written only by setters `function S(p){H.set(p)}`, and every call to a setter passes a
    proven initializer binding.
  - `H` is otherwise only read as `H.url`. Any other use is refused: `H.set(...)` outside a setter,
    `H` passed as a value, assignment or deletion of `H.url`.
- **An alias.** An unreassigned `let`/`const` `x = H.url`.

Holder, setter and class names must be declared once, unshadowed and never reassigned. A hoisted
`var` alias, a parameter, a destructured binding, or a base declared outside the file is unproven.
This is a recognizer for this one emitted chain; it does not evaluate arbitrary code.

## Receipts

| receipt | what | rc |
|---|---|---|
| suite-red.log | new closure.test.mjs vs HEAD 0b5bcb53 closure.mjs: the 19 base mutants are accepted; the 2 earlier literal/computed-base mutants were already refused with the old "not a reference" message and now assert the new one | 1 (54 pass / 21 fail) |
| suite-green.log | repaired closure.mjs: real-shape positive, the 23 previously accepted replacements, 19 base mutants | 0 (75/75) |
| base-probe-old.log / base-probe-new.log | review `base-probe.mjs`, unmodified, with the fixture it was written for (HEAD's). Old: all four `[]`. New: all four refused, **including its control**, because HEAD's fixture passes `ctx.url`, a plain object member, which is exactly the unproven form. The new fixture uses the real holder shape | 0 / 0 |
| real-base-probe.log | review `real-base-probe.py`, unmodified, on the retained real raw bundle (app sha256 2e3fea62…). Control finalize OK `0cf22836cd2b89820a5e`. Its check-page says STALE only because the probe pins the 6a2c7d0d artifact's source hash and closure.mjs is a hashed source. **wrong-base finalize refused** (`setter EA/UN called with an unproven base`; HEAD built `a733b7ce…`) | finalize 0 / 1 |
| real/B0-control.{log,diff}, B0-control.check-page.log | real raw bundle, unchanged, current sources: finalize + check-page OK, build `0cf22836cd2b89820a5e` | 0, 0 |
| real/B1..B9.{diff,log} | count-preserving real-bundle base replacements (diffs split on `;`), each refused. B1 initializer `./`→`/unmanifested/`; B2 `AA(TA.url)`→`AA(o.url)`; B3 `let e=TA.url`→foreign `({url:"https://same.example/unmanifested/"}).url`; B4 `BP(HN.url)`→`BP(this.#t.url)`; B5 `EA(new URL("https://elsewhere.example/"))`; B6 extra `TA.set("/unmanifested/")`; B7 initializer binding reassigned; B8 alias reassigned; B9 holder shadowed at the alias | 1 each |
| real/B*.HEAD.log | the same mutated dirs through HEAD closure.mjs: B1–B3 and B5–B9 **accepted** (B1 = review's `a733b7ce9fe250049f19`); B4 was already refused at HEAD, because `this.#t` is not an identifier chain | 0 ×8, 1 (B4) |
| real/prev-F1..F8.log | the earlier accepted real-bundle replacements (computed/absolute/extensionless sites, factory base elsewhere, literal call base, swapped factory, extensionless hosted name) through the repaired check | 1 each |
| produce.log, artifact-* | producer at **542f9060**: build `fac33f223f1a29a0e9ba`, provenance sha256 `f0c184c4…`. The producer's bundle has a different module order, so different minified names, and is a second real positive | 0 |
| stage.log | that artifact through the accepted F2 path: `stage --expect-provenance-sha256 f0c184c4… --repo .`, then check-page `--require` OK (sources `a0193bb1c7f8`) | 0, 0 |
| build-policy-test.log | `page/build.test.mjs` + `policy.test.mjs` on the staged page: 18/18, 0 skipped | 0 |

## Limits kept from the accepted units (unchanged, restated)

- **F2:** trust rests on the caller supplying the expected provenance digest separately from the
  artifact directory.
  - rev/tree are shape-checked, not looked up.
  - Ingest is not atomic no-follow: only the immediate parent is checked, and before/after digests
    cannot see a mutation that is restored between the two observations.
  - The builder and the release workspace are trusted custody.
- **F3:**
  - The node pin was measured locally (darwin-aarch64), not authenticated against nodejs.org.
  - Only darwin-aarch64 has full production pins.
  - The shell, git and system utilities are trusted. This is not an OS sandbox.
- **F4:**
  - Not a JavaScript sandbox. Proof covers the forms above inside a single chunk; a base set in
    another chunk is refused, not followed.
  - It shows the base passed to the factories is the module-relative `./` of the served chunk.
    That this lands in the versioned asset directory follows from the chunk being served from it,
    which the existing manifest/shell checks establish.
