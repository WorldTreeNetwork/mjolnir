# F4 hosted-loader normalization: prototype evidence (NOT product)

Supports [proposal-2026-12-06-f4-hosted-loader-normalization.md](../../proposal-2026-12-06-f4-hosted-loader-normalization.md).
Nothing here is wired into the product build. The page's `vite.config.ts` and `closure.mjs` are unchanged.

| file | what |
|---|---|
| vite.proto.config.diff, vite.proto.config.ts.txt | the scratch config: `page/vite.config.ts` plus one `transform` plugin with its drift guards |
| emitted-form.log | the scratch Vite build (rc 0): the three loader declarations before and after; call sites unchanged; the no-worklet-blob chunk gone; hosted worker/worklet bytes identical |
| mutations-probe.mjs, mutations-probe.log | review 79792576's ten real-probe replacements applied to the normalized and the current real app chunk. Pinned acorn parses each site's factory: normalized 30/30 constant, current 30/30 base-dependent, rc 0 |

Not done: finalize, check-page, a producer run, the proposed closure check, browser execution.
While the prototype was being made, the template guard fired correctly on a real difference
(the pipeline appends one trailing newline after `load()`). The guard now allows exactly that.
