# .9.11.2 normalized-target reconciliation — receipts

Contract: amendment 3dd152c3, advise `2026-12-06-call-target-normalization-advise.md` (accept,
d7482373). This is an approved finite amendment, not a claim that the old raw-target reading
passed. No plug code changed: comments, runbook and tests only.

green.log: `MIX_ENV=test mix test test/mjolnir/call_ingress_test.exs
test/mjolnir/api/call_origin_plug_test.exs` → 60 passed, rc 0.

New tests (each case FIRST on a fresh connection, LATER after a served shell on keep-alive,
PIPELINED between two shells in one write): the exact core matrix for public ports 443 and 8443
(both target schemes), every normalization limit of the advise, alias parity for shell + asset,
GET + HEAD (all headers but `date` equal to origin form), raw Host failures, body/upgrade tails.
Observed classes: 200 = identical to origin form; 404 = fixed deny WITHOUT close, tail answered;
400 = Bandit parser error, closes, earlier buffered responses delivered whole.

Raw Host observations pinned from this Bandit 1.14.1: missing Host (HTTP/1.1), duplicate,
whitespace, userinfo and port 65536 are parser 400; empty value, `:0`, trailing dot and `[::1]`
reach the plug and get the fixed deny.

| mutant (plug.ex; exact diff in Nx.diff) | rc | result |
|---|---|---|
| N1 drop adapter port agreement | 2 | 37/40 (both core matrices) |
| N2 drop adapter hostname agreement | 2 | 38/40 (limits: conflicting hostname) |
| N3 drop public-port check on Host | 2 | 36/40 (both core matrices) |
| N4 authority conflict deny closes | 2 | 33/40 (pipelined tails) |
| N5 parser default 443 instead of 80 | 2 | 21/40 |
| N6 body/upgrade deny without close | 2 | 33/40 (tails) |

Still owed for .9.11: Linux distinct-identity custody and real gateway TLS → Bandit integration.
