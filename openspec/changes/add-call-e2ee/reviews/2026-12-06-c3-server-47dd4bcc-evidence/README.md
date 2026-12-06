# Independent checks at 47dd4bcc

Run from repository root. Probes create only private temporary data, except the
explicit output logs; they do not edit product sources or existing artifacts.

- `elixir -pa '_build/test/lib/*/ebin' <this-dir>/focused.exs` → focused.txt, 73 passes.
- Same invocation with bound-symlink.exs → bound-symlink.txt (accepted precompile parent link).
- Same invocation with head-upgrade.exs → head-upgrade.txt (intentional parity failure).
- `python3 <this-dir>/probe.py` → probe.txt (missing-artifact and fabricated provenance controls).
- `MOQ_ROOT=<existing verified workspace> node <this-dir>/closure-probe.mjs` → closure-probe.txt.
- `MOQ_ROOT=<workspace> CALL_PAGE_DIR=<retained R6 page> node --test clients/call-crypto/page/{policy,closure,build}.test.mjs` → node.txt, 51 passes.
- `python3 -m unittest discover -s clients/call-crypto/scripts -p test_header_policy.py` → header-python.txt, 2 passes.
- `ARTIFACT_DIR=<retained R6 prod/a> REPO=$PWD python3 -m unittest discover -s clients/call-crypto/scripts -p test_artifact.py` → artifact.txt, 15 passes.
- `ARTIFACT_DIR=<retained R6 prod/a> ARTIFACT_REV=47dd4bcc python3 -m unittest discover -s scripts -p test_build_release_call_page.py` → release.txt, 5 passes.
- `node clients/call-crypto/scripts/tree-receipt.mjs <workspace>/node_modules <workspace>/bun.lock /tmp/c3-independent-tree.manifest` → dependencies.json.

Inputs found under existing builder scratch:
`/private/tmp/claude-501/-Users-dukejones-work-IdentiKey-mjolnir/dfed2848-5b81-4d06-80f6-b339e527dbd8/scratchpad`:
workspace `moqws/moq`, page `r6/page`, artifact `r6/prod/a`.
These are ephemeral pre-existing inputs, not newly produced by this review.
`retained-artifacts.txt` records independent SHA256 comparison against their
provenance. The Node policy-only run is additionally retained as policy.txt.

The closure probe imports the current positive fixture in memory and replaces
existing call expressions; the current product test file is unchanged. The HEAD
probe extends the wire suite in memory, preserving its source path so its relative
Node-server path resolves normally. No full Mjolnir application boot occurs.
