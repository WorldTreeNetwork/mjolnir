# R6 serve-built / controller parity (C3 server/build review R6) — receipts

Code: b00ba285 (client) and b3fb5b42 (server).

| receipt | what | rc |
|---|---|---|
| green-node.log | `node --test page/policy.test.mjs page/closure.test.mjs page/build.test.mjs` (MOQ_ROOT, CALL_PAGE_DIR = fresh build) | 0 (51/51) |
| green-py.log | `python3 -m unittest scripts/test_header_policy.py` (check-page.py vs shared vectors) | 0 |
| green-ex.log | `mix test` call_page_headers, call_page_wire_parity, call_origin_plug, call_ingress, call_page_bound | 0 (73/73) |
| build-page.log | the fresh working-tree build used above (build 0cf22836…, check-page OK) | 0 |
| produce.log | producer at b3fb5b42: build fac33f223f1a29a0e9ba (= R5's; R6 changes nothing bundled) | 0 |
| test_artifact.log | stage/ingest against that artifact | 0 (15/15, 0 skipped) |
| release.log | `scripts/test_build_release_call_page.py` with ARTIFACT_DIR/ARTIFACT_REV | 0 (5/5, 0 skipped) |
| build-test-stale-artifact.log | build.test against the 595c2ea0 artifact after source edits: the release check refuses it as STALE (expected), everything else passes | 1 |

Mutants (exact diff in Wn.diff, each suite's raw rc in Wn.log), all killed:

| | mutant | killed by |
|---|---|---|
| W1 | serve-built ignores Host | build.test, wire parity |
| W2 | serve-built refuses an empty `?` | build.test, wire parity |
| W3 | serve-built drops upgrades (old behaviour) | build.test, wire parity |
| W4 | JS deny policy drifts (no permissions-policy) | build.test, wire parity |
| W5 | JS CSP check accepts anything | policy.test (vectors) |
| W6 | Elixir CSP check accepts anything | call_page_headers (vectors) |
| W7 | Elixir allows a shell override of common | call_page_headers (vectors) |
| W8 | check-page CSP check accepts anything | test_header_policy (vectors) |
| W9 | serve-built deny uses the page's shell policy (old) | build.test, wire parity |

What is now equal across JS / Python / Elixir: one header schema (36 shared vectors), one fixed
deny policy for every refusal, page loaded or not. Between serve-built and the controller (direct
mode, real Bandit), 22 raw requests are wire-identical: status, body on the wire (HEAD suppression
included) and every header but date/connection/keep-alive.

Stated limits: Content-Encoding (Bandit compresses when asked) is transport level and compared only
without Accept-Encoding; serve-built mirrors `vary: accept-encoding`. Upgrades: serve-built closes
(the socket has left HTTP framing), Bandit's direct mode keeps the connection — compared without
`connection`. Node and Bandit parser-level 400s (e.g. no Host on HTTP/1.1) are each server's own
and are not compared. The ingress listener's two-check authority (P1/.9.11.2) is the controller's;
serve-built mirrors direct mode, which is what an acceptance run exercises.
