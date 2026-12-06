# Fresh bounded checks at 1577fcdf

Run at repository root. `inputs.json` records existing local scratch inputs; their lifetime is not guaranteed. None was built by this review.

- `MOQ_ROOT=<inputs.json value> node <this-dir>/base-probe.mjs`: synthetic count-preserving base substitutions.
- `python3 <this-dir>/real-base-probe.py`: private copies of retained f4/raw, current finalizer/checker, no build. Exact original SHA and single replacement are printed.
- `ARTIFACT_DIR=<value> REPO=$PWD python3 -m unittest discover -s clients/call-crypto/scripts -p test_artifact.py`: artifact.txt, 23/23.
- `ARTIFACT_DIR=<value> ARTIFACT_REV=1577fcdf python3 -m unittest discover -s scripts -p test_build_release_call_page.py`: release.txt, 13/13, compilation mocked.
- Stage the retained f3/art with current artifact.py and its recorded expected provenance SHA `9255bb427906bea652f3932ced07e406be9c94d777653784b07f574908f397fe` into a new private temporary destination. `MOQ_ROOT=<value> CALL_PAGE_DIR=<destination> node --test clients/call-crypto/page/{closure,policy,build}.test.mjs`: node-current.txt, 74/74. Initial node.txt used the old R6 input from inputs.json and correctly failed stale-source (73/74).
- `elixir -pa '_build/test/lib/*/ebin' openspec/changes/add-call-e2ee/reviews/2026-12-06-c3-server-47dd4bcc-evidence/focused.exs`: focused.txt, 73/73; existing BEAM dependencies, source-reloaded modules.
- `python3 clients/call-crypto/logs/c3-repair/f1-f2/probe-report.py`: original-probe.txt, old failure probes adapted to report repaired outcomes.
- `node clients/call-crypto/scripts/tree-receipt.mjs <MOQ_ROOT>/node_modules <MOQ_ROOT>/bun.lock /tmp/c3-1577-tree.manifest`: tree.txt.
- producer-negative.txt: current producer with MJOLNIR_REV=1577fcdf, existing moqws Bun ZIP, disposable cache/output paths and NODE_BIN pointing to a temporary executable shell wrapper (echo marker; echo v26.3.0). Refused before wrapper execution or any install. Local real Node independently hashed with hashlib.

Logs retain expected negative diagnostics, existing Python ResourceWarnings and Bandit malformed-request errors. Only the stale R6 suite is an unsuccessful overall test command; it was resolved by choosing the already existing current artifact, not changing source.
