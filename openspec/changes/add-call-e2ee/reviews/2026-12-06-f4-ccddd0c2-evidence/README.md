# Source-only architecture evidence

Reviewed ccddd0c2414e8369a760037f8348a68d1271f0e1. See adjacent review.

- `probe.mjs` / `probe.log`: current-checker fixture controls, retained normalized actual factory extraction/execution, real-site replacements parsed with pinned acorn, isolated Promise callback execution with a recording API stub, and hosted-byte equality. Run from repository root with `node <this-directory>/probe.mjs`. Retained local paths are obtained from the earlier 309f41e5 evidence inputs.json; they must still exist.
- `ten-cases.log`: fresh replay of the committed prototype mutations-probe.mjs against retained scratchpad/norm/raw and scratchpad/f4/raw with MOQ_ROOT from those inputs. Thirty constant versus thirty base-dependent declaration reports. The prototype uses a name/range heuristic, not a complete lexical binding verifier; do not treat its output as finalizer or actual browser proof.
- `source.log`: retained normalized bundle identities/dependencies and source-pin inspection limit. Initial git show failed because the retained workspace is extracted, not a Git repository. No source-pin check execution is claimed.

No finalize, producer, stage, build, install, browser or live service execution. Nothing here implements the proposed transform or checker. Probe driver success is not acceptance of the deliberately wrong targets.
