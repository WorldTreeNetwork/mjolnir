# Narrow materialization artifact review

> **Verdict:** accept; artifact ready for parent activation.
> **Target:** 7c5e6da2f7781cf3497e0987093517998767ccdc (Verify materialized Git symlinks and executable modes).
> **Prior:** 2bab4b5c / reviewa6bf507e-final-artifact-check.md.
> **Reader:** fresh user-designated review sub-agent, gpt-6-astra.

The remaining R2 materialization repair is addressed. No concrete blocking defect found in this scope. R1, R3, R4, graph/path normalization, writer coverage, and retained WT compile keep their previously accepted scope; they were not reopened. Parent activation is a separate action. Keep mjolnir-rurh.4 open; this review does not start owner_book, change production source/pins, close the node, or deploy.

## Inspection

`carry/source-gate.sh` delegates post-archive verification to `verify-tree.py`. The helper reads `git ls-tree -rz`, splits on NUL records and the first header tab, and preserves filesystem path bytes through Python's filesystem decoding. Regular files must remain regular and match the Git executable/nonexecutable class. Symlinks must remain symlinks, and their raw link text is hashed as a Git blob without dereferencing. Files are hashed without content filters. A no-follow walk includes directory symlinks, checks allowed parent directories, rejects unexpected files/links/directories, and requires every expected entry. Unsupported Git entries fail explicitly. The surrounding source cleanliness and immutable-tree archive gates are unchanged.

The tracked `.agents/skills` is preserved: mode `120000`, text `../.claude/skills`, blob `454b8427cd757f30dc7fdb9a325d19c399770417`. There is no workaround that removes the link from the declared tree.

## Independent local evidence

- All six shipped verifier tests passed: valid regular/executable/tracked and dangling links; stripped executable bit; extra symlink; changed link text; regular file replaced by symlink; changed source bytes.
- Existing `source-gate-checks.sh` passed, including `SOURCE_GATE_CHECKS=0` and `GRAPH_PATH_CHECKS=0`.
- Additional disposable fixtures accepted binary content and filenames containing spaces, tabs, newlines, and non-ASCII text. NUL is the record delimiter, not a legal Git/filesystem filename character.
- Additional negatives rejected an extra regular file, extra empty directory, extra symlink to a directory, a nonexecutable file made executable, a missing file, a symlink replaced by regular link-text bytes, a regular file replaced by FIFO, and a Git mode `160000` commit entry. No FIFO read or link traversal was needed.
- Invoked the actual Bash `materialize_tree` under `set -euo pipefail` into fresh temporary destinations, using immutable objects already present in the prior local review repositories. Public base `4a6f522483168ace392718d68b58a402533c897d`, repair tree `c107fb07d1067171991b71d53f2314f30e8e168c`, and held-report test tree `521dc9d8a04ad5d71f848c66769f23b06fdfc9a9` all passed. Independently inspected the archived `.agents/skills` text and the corresponding Git entry in each. This reran archive/materialization verification; it did not rerun patch reconstruction or Cargo.

Only this review document and an additive bead comment are changed. No source/pin edits, Cargo, remote execution, metadata resolution, deployment, or subagents. Unrelated files and stashes are preserved. The remaining handoff is the parent's activation decision, not another materialization repair.
